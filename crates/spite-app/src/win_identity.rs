//! Windows looks up the SMTC source name via the app's Start menu shortcut.
//! Keep the process and both Inno Setup shortcuts on the same stable ID.
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use windows::Win32::{
    Storage::EnhancedStorage::PKEY_AppUserModel_ID,
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize, IPersistFile, STGM_READ, StructuredStorage::PROPVARIANT,
    },
    UI::Shell::{
        FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, PropertiesSystem::IPropertyStore,
        SHGetKnownFolderPath, SetCurrentProcessExplicitAppUserModelID, ShellLink,
    },
};
use windows::core::{HSTRING, Interface};

const APP_ID: &str = "Spitefy.Desktop";

pub fn identify_process() {
    // SAFETY: the ID is valid for the duration of the call, before creating windows.
    if let Err(err) = unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(APP_ID)) } {
        log::warn!("Could not set Windows app identity: {err}");
    }
}

/// Portable builds have no installer. Only register a link on explicit request.
pub fn register_shortcut() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|err| err.to_string())?;
    with_com(|| {
        // SAFETY: the shell returns a CoTaskMem-allocated null-terminated path.
        let programs = unsafe { SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None) }
            .map_err(|err| err.to_string())?;
        let path = std::ffi::OsString::from_wide(unsafe { programs.as_wide() });
        unsafe { CoTaskMemFree(Some(programs.0.cast())) };
        let link = Path::new(&path).join("spitefy.lnk");
        write_shortcut(&link, &exe)
    })
}

fn with_com(f: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    // SAFETY: balance every successful initialization on this same thread.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|e| e.to_string())?;
    let result = f();
    unsafe { CoUninitialize() };
    result
}

fn shell_link() -> windows::core::Result<IShellLinkW> {
    unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
}

fn write_shortcut(path: &Path, exe: &Path) -> Result<(), String> {
    let dest = HSTRING::from(path);
    let link = shell_link().map_err(|e| e.to_string())?;
    let file: IPersistFile = link.cast().map_err(|e| e.to_string())?;
    // SAFETY: the calling thread has initialized COM. All strings, property
    // values and the path buffer outlive the calls borrowing them.
    unsafe {
        if path.try_exists().map_err(|e| e.to_string())? {
            file.Load(&dest, STGM_READ).map_err(|e| e.to_string())?;
            let mut buf = [0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0)
                .map_err(|e| e.to_string())?;
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let target = std::ffi::OsString::from_wide(&buf[..len]);
            if Path::new(&target) != exe {
                return Err("The spitefy Start menu shortcut points to another copy. It was left unchanged.".into());
            }
        } else {
            link.SetPath(&HSTRING::from(exe))
                .map_err(|e| e.to_string())?;
            if let Some(dir) = exe.parent() {
                link.SetWorkingDirectory(&HSTRING::from(dir))
                    .map_err(|e| e.to_string())?;
            }
        }
        let props: IPropertyStore = link.cast().map_err(|e| e.to_string())?;
        props
            .SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(APP_ID))
            .map_err(|e| e.to_string())?;
        props.Commit().map_err(|e| e.to_string())?;
        file.Save(&dest, true).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_and_portable_links_use_the_process_identity() {
        let installer = include_str!("../../../packaging/windows/spitefy.iss");
        assert_eq!(
            installer
                .matches(&format!("AppUserModelID: {APP_ID}"))
                .count(),
            2
        );
        let path = std::env::temp_dir().join(format!("spitefy-smtc-{}.lnk", std::process::id()));
        assert!(!path.exists());
        with_com(|| {
            let exe = std::env::current_exe().unwrap();
            write_shortcut(&path, &exe)?;
            assert!(write_shortcut(&path, &exe.with_file_name("other.exe")).is_err());
            let link = shell_link().unwrap();
            let file: IPersistFile = link.cast().unwrap();
            unsafe {
                file.Load(&HSTRING::from(path.as_path()), STGM_READ)
                    .unwrap();
                let props: IPropertyStore = link.cast().unwrap();
                let value = props.GetValue(&PKEY_AppUserModel_ID).unwrap();
                assert_eq!(value.to_string(), APP_ID);
            }
            Ok(())
        })
        .unwrap();
        std::fs::remove_file(path).unwrap();
    }
}
