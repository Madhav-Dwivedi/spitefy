//! Single-instance lock and deep-link IPC (`spotify:` URIs) over a Win32 Mutex & Named Pipe.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstanceMessage {
    Show,
    OpenUri(String),
}

pub enum AcquireResult {
    Primary(InstanceGuard),
    SecondaryForwarded,
    Bypassed,
}

static INCOMING: parking_lot::Mutex<Vec<InstanceMessage>> = parking_lot::Mutex::new(Vec::new());
static EGUI_CTX: parking_lot::Mutex<Option<egui::Context>> = parking_lot::Mutex::new(None);

pub fn set_egui_ctx(ctx: &egui::Context) {
    *EGUI_CTX.lock() = Some(ctx.clone());
}

pub fn drain_messages() -> Vec<InstanceMessage> {
    let mut q = INCOMING.lock();
    std::mem::take(&mut *q)
}

pub fn parse_instance_message(raw: &str) -> Option<InstanceMessage> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("SHOW") {
        return Some(InstanceMessage::Show);
    }
    if let Some(uri) = trimmed.strip_prefix("URI:") {
        let uri = uri.trim();
        if !uri.is_empty() {
            return Some(InstanceMessage::OpenUri(uri.to_owned()));
        }
    }
    None
}

pub fn is_qa_env() -> bool {
    std::env::var_os("SPITE_QA_CMD_FILE").is_some() || std::env::var_os("SPITE_QA_CMDS").is_some()
}

pub fn extract_spotify_uri_arg() -> Option<String> {
    std::env::args()
        .skip(1)
        .find(|arg| arg.starts_with("spotify:"))
}

#[cfg(windows)]
mod imp {
    use std::thread::JoinHandle;

    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GetLastError,
        HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
        FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_INBOUND, ReadFile,
        WriteFile,
    };
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_WAIT, WaitNamedPipeW,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects,
    };
    use windows::core::PCWSTR;

    use super::{
        AcquireResult, EGUI_CTX, INCOMING, extract_spotify_uri_arg, is_qa_env,
        parse_instance_message,
    };

    fn scoped_suffix() -> String {
        let mut key = String::new();
        for var in ["SESSIONNAME", "USERDOMAIN", "USERNAME"] {
            key.push_str(&std::env::var(var).unwrap_or_default());
            key.push('|');
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in key.to_ascii_lowercase().bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{hash:016x}")
    }

    fn mutex_name() -> String {
        format!("Local\\spitefy_v2_single_instance_{}", scoped_suffix())
    }

    fn pipe_name() -> String {
        format!(r"\\.\pipe\spitefy_v2_ipc_{}", scoped_suffix())
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub struct InstanceGuard {
        mutex: HANDLE,
        stop_event: HANDLE,
        server: Option<JoinHandle<()>>,
    }

    // Win32 HANDLE is safe to send across threads when owned exclusively by InstanceGuard.
    unsafe impl Send for InstanceGuard {}

    impl Drop for InstanceGuard {
        fn drop(&mut self) {
            if !self.stop_event.is_invalid() {
                unsafe {
                    let _ = SetEvent(self.stop_event);
                }
            }
            if let Some(handle) = self.server.take() {
                let _ = handle.join();
            }
            if !self.stop_event.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.stop_event);
                }
            }
            if !self.mutex.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.mutex);
                }
            }
        }
    }

    #[derive(Clone, Copy)]
    struct SendHandle(HANDLE);
    unsafe impl Send for SendHandle {}

    pub fn acquire_or_forward() -> AcquireResult {
        if is_qa_env() {
            return AcquireResult::Bypassed;
        }

        let wide_mutex = to_wide(&mutex_name());
        let handle = match unsafe { CreateMutexW(None, false, PCWSTR(wide_mutex.as_ptr())) } {
            Ok(h) => h,
            Err(err) => {
                log::warn!("CreateMutexW failed ({err}); continuing without single-instance lock");
                return AcquireResult::Bypassed;
            }
        };

        let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already_running {
            let msg = if let Some(uri) = extract_spotify_uri_arg() {
                format!("URI:{uri}")
            } else {
                "SHOW".to_owned()
            };
            if send_pipe_message(&msg) {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return AcquireResult::SecondaryForwarded;
            }
            log::warn!("Secondary instance detected, but IPC pipe forward failed; starting anyway");
            unsafe {
                let _ = CloseHandle(handle);
            }
            return AcquireResult::Bypassed;
        }

        let Ok(stop_event) = (unsafe { CreateEventW(None, true, false, None) }) else {
            log::warn!("CreateEventW failed; continuing without single-instance IPC server");
            return AcquireResult::Primary(InstanceGuard {
                mutex: handle,
                stop_event: HANDLE::default(),
                server: None,
            });
        };

        let stop_copy = SendHandle(stop_event);
        let name = pipe_name();
        let server = std::thread::Builder::new()
            .name("spitefy-ipc-pipe".to_owned())
            .spawn(move || {
                let stop_ev = stop_copy;
                run_pipe_server(name, stop_ev.0);
            })
            .ok();

        AcquireResult::Primary(InstanceGuard {
            mutex: handle,
            stop_event,
            server,
        })
    }

    fn send_pipe_message(msg: &str) -> bool {
        let wide_pipe = to_wide(&pipe_name());
        let _ = unsafe { WaitNamedPipeW(PCWSTR(wide_pipe.as_ptr()), 1200) };
        let Ok(pipe) = (unsafe {
            CreateFileW(
                PCWSTR(wide_pipe.as_ptr()),
                FILE_GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }) else {
            return false;
        };

        let mut written = 0u32;
        let ok = unsafe { WriteFile(pipe, Some(msg.as_bytes()), Some(&mut written), None) }.is_ok();
        unsafe {
            let _ = CloseHandle(pipe);
        }
        ok && written > 0
    }

    fn run_pipe_server(name: String, stop_event: HANDLE) {
        let wide_pipe = to_wide(&name);
        let pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide_pipe.as_ptr()),
                PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_MESSAGE
                    | PIPE_READMODE_MESSAGE
                    | PIPE_WAIT
                    | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                2048,
                0,
                None,
            )
        };
        if pipe == INVALID_HANDLE_VALUE || pipe.is_invalid() {
            log::warn!("CreateNamedPipeW failed; disabling single-instance IPC pipe");
            return;
        }
        let Ok(io_event) = (unsafe { CreateEventW(None, true, false, None) }) else {
            unsafe {
                let _ = CloseHandle(pipe);
            }
            return;
        };

        loop {
            unsafe {
                let _ = ResetEvent(io_event);
            }
            let mut ov = OVERLAPPED {
                hEvent: io_event,
                ..Default::default()
            };
            let connected = match unsafe { ConnectNamedPipe(pipe, Some(&mut ov)) } {
                Ok(()) => true,
                Err(err) => {
                    let code = err.code();
                    if code == ERROR_PIPE_CONNECTED.into() {
                        true
                    } else if code == ERROR_IO_PENDING.into() {
                        let handles = [stop_event, io_event];
                        let wait = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                        if wait == WAIT_OBJECT_0 {
                            unsafe {
                                let _ = CancelIoEx(pipe, Some(&ov));
                            }
                            break;
                        }
                        let mut transferred = 0u32;
                        wait.0 == WAIT_OBJECT_0.0 + 1
                            && unsafe { GetOverlappedResult(pipe, &ov, &mut transferred, false) }
                                .is_ok()
                    } else {
                        false
                    }
                }
            };

            if connected {
                unsafe {
                    let _ = ResetEvent(io_event);
                }
                let mut read_ov = OVERLAPPED {
                    hEvent: io_event,
                    ..Default::default()
                };
                let mut buf = [0u8; 2048];
                let mut read = 0u32;
                let ok = match unsafe {
                    ReadFile(pipe, Some(&mut buf), Some(&mut read), Some(&mut read_ov))
                } {
                    Ok(()) => true,
                    Err(err) if err.code() == ERROR_IO_PENDING.into() => {
                        let handles = [stop_event, io_event];
                        let wait = unsafe { WaitForMultipleObjects(&handles, false, 1500) };
                        if wait == WAIT_OBJECT_0 {
                            unsafe {
                                let _ = CancelIoEx(pipe, Some(&read_ov));
                            }
                            unsafe {
                                let _ = DisconnectNamedPipe(pipe);
                            }
                            break;
                        }
                        wait.0 == WAIT_OBJECT_0.0 + 1
                            && unsafe { GetOverlappedResult(pipe, &read_ov, &mut read, false) }
                                .is_ok()
                    }
                    Err(_) => false,
                };
                if ok && read > 0 {
                    let raw = String::from_utf8_lossy(&buf[..read as usize]);
                    if let Some(parsed) = parse_instance_message(&raw) {
                        INCOMING.lock().push(parsed);
                        if let Some(ctx) = EGUI_CTX.lock().as_ref() {
                            ctx.request_repaint();
                        }
                    }
                }
            }

            unsafe {
                let _ = DisconnectNamedPipe(pipe);
            }
        }

        unsafe {
            let _ = CloseHandle(io_event);
            let _ = CloseHandle(pipe);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::AcquireResult;

    pub struct InstanceGuard;

    pub fn acquire_or_forward() -> AcquireResult {
        AcquireResult::Bypassed
    }
}

pub use imp::{InstanceGuard, acquire_or_forward};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_show_and_uri_ipc_messages() {
        assert_eq!(parse_instance_message("SHOW"), Some(InstanceMessage::Show));
        assert_eq!(
            parse_instance_message(" show \n"),
            Some(InstanceMessage::Show)
        );
        assert_eq!(
            parse_instance_message("URI:spotify:track:12345"),
            Some(InstanceMessage::OpenUri("spotify:track:12345".to_owned()))
        );
        assert_eq!(parse_instance_message("URI:   "), None);
        assert_eq!(parse_instance_message("NOOP"), None);
        assert_eq!(parse_instance_message(""), None);
    }
}
