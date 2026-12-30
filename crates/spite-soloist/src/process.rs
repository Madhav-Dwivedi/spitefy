use std::path::{Path, PathBuf};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

pub(crate) fn configure_hidden(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

pub(crate) fn send_graceful_stop(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        use windows::Win32::System::Console::{
            AttachConsole, CTRL_BREAK_EVENT, FreeConsole, GenerateConsoleCtrlEvent,
            GetConsoleWindow, SetConsoleCtrlHandler,
        };
        use windows::core::BOOL;

        unsafe extern "system" fn ignore_ctrl(ctrl_type: u32) -> BOOL {
            BOOL::from(ctrl_type == CTRL_BREAK_EVENT)
        }

        unsafe {
            // If running as a console-less GUI process, temporarily attach to
            // Soloist's hidden console so CTRL_BREAK_EVENT reaches its process
            // group; if already attached to a developer terminal, don't detach.
            let has_console = !GetConsoleWindow().is_invalid();
            let attached_child = !has_console && AttachConsole(pid).is_ok();
            let handler_installed = SetConsoleCtrlHandler(Some(ignore_ctrl), true).is_ok();
            let sent = GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid).is_ok();
            if sent {
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
            if handler_installed {
                let _ = SetConsoleCtrlHandler(Some(ignore_ctrl), false);
            }
            if attached_child {
                let _ = FreeConsole();
            }
            sent
        }
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}

pub(crate) fn configure_hidden_std(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

pub(crate) fn normalize_path_for_match(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .unwrap_or_else(|| raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_owned());
    let mut normalized = stripped.replace('\\', "/");
    while normalized.len() > 1 && normalized.ends_with('/') {
        normalized.pop();
    }
    #[cfg(windows)]
    {
        normalized.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        normalized
    }
}

pub(crate) fn paths_match_for_stale_cleanup(proc_path: &Path, expected_binary: &Path) -> bool {
    let a = normalize_path_for_match(proc_path);
    let b = normalize_path_for_match(expected_binary);
    !a.is_empty() && !b.is_empty() && a == b
}

pub(crate) fn stderr_has_lock_conflict(lines: &[String]) -> bool {
    lines.iter().any(|line| {
        line.to_ascii_lowercase()
            .contains("another session is running")
    })
}

pub(crate) fn stderr_has_api_key_error(lines: &[String]) -> bool {
    lines.iter().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.contains("cannot read stored api key")
            || lower.contains("api key not configured")
            || lower.contains("no api key")
    })
}

pub(crate) fn summarize_stderr(lines: &[String]) -> String {
    if let Some(err_line) = lines
        .iter()
        .find(|line| line.trim_start().starts_with("Error:"))
    {
        return err_line.trim().to_owned();
    }
    lines
        .iter()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

/// Owns a Windows Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
/// so `soloist.exe` and any child crashpad process terminate immediately if the
/// parent process exits or crashes.
#[cfg(windows)]
pub(crate) struct SoloistJob {
    handle: windows::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for SoloistJob {}

#[cfg(windows)]
unsafe impl Sync for SoloistJob {}

#[cfg(windows)]
impl SoloistJob {
    pub(crate) fn new() -> Option<Self> {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };

        unsafe {
            let handle = match CreateJobObjectW(None, None) {
                Ok(h) => h,
                Err(e) => {
                    log::warn!("could not create Soloist Windows Job Object: {e}");
                    return None;
                }
            };
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if let Err(e) = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                std::ptr::addr_of!(info).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) {
                log::warn!("could not configure Soloist Job Object kill-on-close: {e}");
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self { handle })
        }
    }

    pub(crate) fn assign_child(&self, child: &tokio::process::Child) {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::AssignProcessToJobObject;

        let Some(raw) = child.raw_handle() else {
            log::warn!("Soloist child process handle unavailable for Job Object assignment");
            return;
        };
        unsafe {
            if let Err(e) = AssignProcessToJobObject(self.handle, HANDLE(raw)) {
                log::warn!("could not assign Soloist process to Job Object: {e}");
            }
        }
    }

    pub(crate) fn terminate(&self) {
        use windows::Win32::System::JobObjects::TerminateJobObject;

        unsafe {
            let _ = TerminateJobObject(self.handle, 1);
        }
    }
}

#[cfg(windows)]
impl Drop for SoloistJob {
    fn drop(&mut self) {
        use windows::Win32::Foundation::CloseHandle;

        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

#[cfg(not(windows))]
pub(crate) struct SoloistJob;

#[cfg(not(windows))]
impl SoloistJob {
    pub(crate) fn new() -> Option<Self> {
        None
    }

    pub(crate) fn assign_child(&self, _child: &tokio::process::Child) {}

    pub(crate) fn terminate(&self) {}
}

/// Checks `<data_dir>/soloist.pid`, verifies the running process image path
/// matches `binary`, and terminates any leftover Soloist process from a
/// prior crashed session.
pub(crate) fn cleanup_stale_soloist_sync(binary: &Path, data_dir: &Path) -> bool {
    let pid_file = data_dir.join("soloist.pid");
    let Ok(raw_pid) = std::fs::read_to_string(&pid_file) else {
        return false;
    };
    let Ok(pid) = raw_pid.trim().parse::<u32>() else {
        let _ = std::fs::remove_file(&pid_file);
        return false;
    };
    if pid == 0 {
        let _ = std::fs::remove_file(&pid_file);
        return false;
    }

    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
            WaitForSingleObject,
        };
        use windows::core::PWSTR;

        let handle = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
        };
        let Ok(handle) = handle else {
            let _ = std::fs::remove_file(&pid_file);
            return false;
        };

        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let query_ok = unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok()
        };
        if !query_ok || len == 0 {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return false;
        }

        let proc_os = OsString::from_wide(&buf[..len as usize]);
        let proc_path = PathBuf::from(proc_os);
        if !paths_match_for_stale_cleanup(&proc_path, binary) {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return false;
        }

        log::warn!(
            "terminating stale Soloist process {} ({})",
            pid,
            proc_path.display()
        );
        unsafe {
            let _ = TerminateProcess(handle, 1);
            let _ = WaitForSingleObject(handle, 2000);
            let _ = CloseHandle(handle);
        }
        let _ = std::fs::remove_file(data_dir.join("ws.addr"));
        let _ = std::fs::remove_file(data_dir.join("ws.port"));
        let _ = std::fs::remove_file(&pid_file);
        true
    }

    #[cfg(not(windows))]
    {
        let _ = (binary, pid);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_extended_and_forward_slash_paths() {
        let a = Path::new(r"\\?\C:\Users\user\AppData\Local\spitefy\soloist\bin\soloist.exe");
        let b = Path::new(r"c:/users/user/appdata/local/spitefy/soloist/bin/soloist.exe");
        assert!(paths_match_for_stale_cleanup(a, b));
        assert!(!paths_match_for_stale_cleanup(
            a,
            Path::new(r"C:\Windows\System32\notepad.exe")
        ));
    }

    #[test]
    fn detects_lock_and_api_key_stderr_messages() {
        assert!(stderr_has_lock_conflict(&[
            "Error: another session is running for data directory".into(),
            "Stop the running session before starting soloist again.".into(),
        ]));
        assert!(stderr_has_api_key_error(&[
            "Error: cannot read stored API key: invalid argument".into(),
        ]));
        assert!(!stderr_has_lock_conflict(&["starting ws server".into()]));
    }
}
