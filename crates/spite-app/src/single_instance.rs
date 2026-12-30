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
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use std::thread::JoinHandle;

    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_PIPE_CONNECTED, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING,
        PIPE_ACCESS_INBOUND, ReadFile, WriteFile,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
        WaitNamedPipeW,
    };
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::PCWSTR;

    use super::{
        AcquireResult, EGUI_CTX, INCOMING, extract_spotify_uri_arg, is_qa_env,
        parse_instance_message,
    };

    const MUTEX_NAME: &str = "Local\\spitefy_v2_single_instance_mutex";
    const PIPE_NAME: &str = "\\\\.\\pipe\\spitefy_v2_ipc";

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub struct InstanceGuard {
        mutex: HANDLE,
        stop: Arc<AtomicBool>,
        server: Option<JoinHandle<()>>,
    }

    // Win32 HANDLE is safe to send across threads when owned exclusively by InstanceGuard.
    unsafe impl Send for InstanceGuard {}

    impl Drop for InstanceGuard {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // Poke the blocking ConnectNamedPipe server once so the thread exits promptly.
            let _ = send_pipe_message("NOOP");
            if let Some(handle) = self.server.take() {
                let _ = handle.join();
            }
            if !self.mutex.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.mutex);
                }
            }
        }
    }

    pub fn acquire_or_forward() -> AcquireResult {
        if is_qa_env() {
            return AcquireResult::Bypassed;
        }

        let wide_mutex = to_wide(MUTEX_NAME);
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

        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let server = std::thread::Builder::new()
            .name("spitefy-ipc-pipe".to_owned())
            .spawn(move || run_pipe_server(stop_srv))
            .ok();

        AcquireResult::Primary(InstanceGuard {
            mutex: handle,
            stop,
            server,
        })
    }

    fn send_pipe_message(msg: &str) -> bool {
        let wide_pipe = to_wide(PIPE_NAME);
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

    fn run_pipe_server(stop: Arc<AtomicBool>) {
        let wide_pipe = to_wide(PIPE_NAME);
        while !stop.load(Ordering::SeqCst) {
            let pipe = unsafe {
                CreateNamedPipeW(
                    PCWSTR(wide_pipe.as_ptr()),
                    PIPE_ACCESS_INBOUND,
                    PIPE_TYPE_MESSAGE
                        | PIPE_READMODE_MESSAGE
                        | PIPE_WAIT
                        | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    0,
                    2048,
                    0,
                    None,
                )
            };
            if pipe == INVALID_HANDLE_VALUE || pipe.is_invalid() {
                std::thread::sleep(std::time::Duration::from_millis(200));
                continue;
            }

            let connected = match unsafe { ConnectNamedPipe(pipe, None) } {
                Ok(()) => true,
                Err(err) => err.code() == ERROR_PIPE_CONNECTED.into(),
            };

            if stop.load(Ordering::SeqCst) {
                unsafe {
                    let _ = DisconnectNamedPipe(pipe);
                    let _ = CloseHandle(pipe);
                }
                break;
            }

            if connected {
                let mut buf = [0u8; 2048];
                let mut read = 0u32;
                if unsafe { ReadFile(pipe, Some(&mut buf), Some(&mut read), None) }.is_ok()
                    && read > 0
                {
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
                let _ = CloseHandle(pipe);
            }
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
