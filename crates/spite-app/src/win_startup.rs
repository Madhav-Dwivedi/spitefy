//! Windows Startup Registry integration (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).

use std::path::Path;

/// Formats the Windows Run registry command line for a given startup mode.
/// Returns `None` for `"off"` (which removes the registry entry).
pub fn format_run_command(exe_path: &Path, mode: &str) -> Option<String> {
    let exe = exe_path.display();
    match mode.trim().to_ascii_lowercase().as_str() {
        "open" => Some(format!("\"{exe}\"")),
        "minimized" => Some(format!("\"{exe}\" --minimized")),
        _ => None,
    }
}

#[cfg(windows)]
pub fn apply_startup_mode(mode: &str) -> Result<(), String> {
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW,
        RegOpenKeyExW, RegSetValueExW,
    };
    use windows::core::PCWSTR;

    let exe = std::env::current_exe()
        .map_err(|e| format!("could not resolve current executable path: {e}"))?;
    let cmd = format_run_command(&exe, mode);

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let value_name: Vec<u16> = "spitefy\0".encode_utf16().collect();

    unsafe {
        let mut hkey = HKEY::default();
        let open_err = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        );
        if open_err.is_err() {
            return Err(format!("could not open Windows Run registry key: {open_err:?}"));
        }

        let result = match cmd {
            Some(command) => {
                let wide: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes = std::slice::from_raw_parts(
                    wide.as_ptr() as *const u8,
                    wide.len() * std::mem::size_of::<u16>(),
                );
                let set_err = RegSetValueExW(
                    hkey,
                    PCWSTR(value_name.as_ptr()),
                    Some(0),
                    REG_SZ,
                    Some(bytes),
                );
                if set_err.is_err() {
                    Err(format!("failed to write Windows startup entry: {set_err:?}"))
                } else {
                    Ok(())
                }
            }
            None => {
                let del_err = RegDeleteValueW(hkey, PCWSTR(value_name.as_ptr()));
                if del_err.is_err() && del_err != ERROR_FILE_NOT_FOUND {
                    Err(format!("failed to remove Windows startup entry: {del_err:?}"))
                } else {
                    Ok(())
                }
            }
        };

        let _ = RegCloseKey(hkey);
        result
    }
}

#[cfg(not(windows))]
pub fn apply_startup_mode(_mode: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_run_command_for_all_modes() {
        let exe = Path::new(r"C:\Apps\spitefy.exe");
        assert_eq!(format_run_command(exe, "off"), None);
        assert_eq!(
            format_run_command(exe, "open").as_deref(),
            Some("\"C:\\Apps\\spitefy.exe\"")
        );
        assert_eq!(
            format_run_command(exe, "minimized").as_deref(),
            Some("\"C:\\Apps\\spitefy.exe\" --minimized")
        );
    }
}
