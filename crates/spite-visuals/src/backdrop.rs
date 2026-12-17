//! Windows 11 DWM system backdrop (Mica, Mica Alt, Acrylic) and dark-mode subclassing.

use std::sync::atomic::{AtomicPtr, AtomicU8, Ordering};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// Windows 11 window backdrop material.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackdropMode {
    None,
    #[default]
    Mica,
    MicaAlt,
    Acrylic,
}

impl BackdropMode {
    pub const ALL: [Self; 4] = [Self::None, Self::Mica, Self::MicaAlt, Self::Acrylic];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None (Solid)",
            Self::Mica => "Mica",
            Self::MicaAlt => "Mica Alt",
            Self::Acrylic => "Acrylic",
        }
    }

    pub fn is_translucent(self) -> bool {
        self != Self::None
    }
}

static ACTIVE_MODE: OnceLock<BackdropMode> = OnceLock::new();
#[cfg(windows)]
static WINDOW_HWND: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
/// Bit 0 = show backdrop, Bit 1 = light mode. `u8::MAX` = uninitialized.
#[cfg(windows)]
static LAST_STATE: AtomicU8 = AtomicU8::new(u8::MAX);
#[cfg(windows)]
static RUNTIME_MODE: AtomicU8 = AtomicU8::new(1);

/// Locks in whether this process started with a transparent viewport for backdrop compositing.
pub fn init(requested: BackdropMode, theme_supports_mica: bool) -> bool {
    let resolved = if is_supported() && theme_supports_mica {
        requested
    } else {
        BackdropMode::None
    };
    let _ = ACTIVE_MODE.set(resolved);
    #[cfg(windows)]
    RUNTIME_MODE.store(mode_to_u8(resolved), Ordering::Relaxed);
    resolved.is_translucent()
}

pub fn active_at_startup() -> BackdropMode {
    *ACTIVE_MODE.get_or_init(|| BackdropMode::None)
}

pub fn is_translucent_active() -> bool {
    active_at_startup().is_translucent()
}

#[cfg(windows)]
fn mode_to_u8(mode: BackdropMode) -> u8 {
    match mode {
        BackdropMode::None => 0,
        BackdropMode::Mica => 1,
        BackdropMode::MicaAlt => 2,
        BackdropMode::Acrylic => 3,
    }
}

#[cfg(windows)]
fn u8_to_mode(raw: u8) -> BackdropMode {
    match raw {
        1 => BackdropMode::Mica,
        2 => BackdropMode::MicaAlt,
        3 => BackdropMode::Acrylic,
        _ => BackdropMode::None,
    }
}

/// Returns true on Windows 11 22H2+ (build 22621+), where `DWMWA_SYSTEMBACKDROP_TYPE` exists.
#[cfg(windows)]
pub fn is_supported() -> bool {
    windows_build_number().is_some_and(|build| build >= 22621)
}

#[cfg(not(windows))]
pub fn is_supported() -> bool {
    false
}

#[cfg(windows)]
pub fn windows_build_number() -> Option<u32> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;

    let mut buf = [0u16; 16];
    let mut size = std::mem::size_of_val(&buf) as u32;
    // SAFETY: `buf` is stack-allocated and its exact byte length is passed in `size`.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return None;
    }
    let len = buf.iter().position(|&ch| ch == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).trim().parse().ok()
}

/// Attaches the Win32 DWM subclass hook so `WM_SETTINGCHANGE` from winit/OS cannot clobber dark mode.
#[cfg(windows)]
pub fn attach(hwnd: *mut std::ffi::c_void, dark: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
    use windows::Win32::UI::Controls::MARGINS;
    use windows::Win32::UI::Shell::SetWindowSubclass;

    if hwnd.is_null() {
        return;
    }
    WINDOW_HWND.store(hwnd, Ordering::Relaxed);
    if is_translucent_active() {
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        // SAFETY: `hwnd` is our main window; full-client margins enable Win11 DWM backdrop on frameless windows.
        if let Err(err) = unsafe { DwmExtendFrameIntoClientArea(HWND(hwnd), &margins) } {
            log::warn!("spite-visuals: DwmExtendFrameIntoClientArea failed: {err}");
        }
        // SAFETY: `hwnd` is the main app window on the UI thread; subclass lives for window lifetime.
        let ok = unsafe { SetWindowSubclass(HWND(hwnd), Some(subclass_proc), 1, 0) };
        if !ok.as_bool() {
            log::warn!("spite-visuals: failed to subclass window for DWM backdrop persistence");
        }
    }
    sync(true, !dark);
}

#[cfg(not(windows))]
pub fn attach(_hwnd: *mut std::ffi::c_void, _dark: bool) {}

/// Updates live backdrop mode when switching between translucent variants (Mica <-> MicaAlt <-> Acrylic).
#[cfg(windows)]
pub fn set_live_mode(mode: BackdropMode, dark: bool) {
    if !is_translucent_active() {
        return;
    }
    RUNTIME_MODE.store(mode_to_u8(mode), Ordering::Relaxed);
    LAST_STATE.store(u8::MAX, Ordering::Relaxed);
    sync(mode != BackdropMode::None, !dark);
}

#[cfg(not(windows))]
pub fn set_live_mode(_mode: BackdropMode, _dark: bool) {}

/// Synchronizes DWM backdrop & immersive dark mode if changed or overwritten by winit.
#[cfg(windows)]
pub fn sync(show: bool, light: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmGetWindowAttribute};

    if !is_translucent_active() {
        return;
    }
    let hwnd = HWND(WINDOW_HWND.load(Ordering::Relaxed));
    if hwnd.0.is_null() {
        return;
    }
    let mut current_dark = windows::core::BOOL::default();
    // SAFETY: `hwnd` is valid; `current_dark` matches `BOOL` size for `DWMWA_USE_IMMERSIVE_DARK_MODE`.
    let read = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&mut current_dark as *mut windows::core::BOOL).cast(),
            std::mem::size_of_val(&current_dark) as u32,
        )
    };
    let expected_dark = !light;
    let drifted = read.is_ok() && current_dark.as_bool() != expected_dark;
    let state = (show as u8) | ((light as u8) << 1);
    if LAST_STATE.swap(state, Ordering::Relaxed) != state || drifted {
        apply_dwm(hwnd, state);
    }
}

#[cfg(not(windows))]
pub fn sync(_show: bool, _light: bool) {}

#[cfg(windows)]
unsafe extern "system" fn subclass_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _uid: usize,
    _ref_data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Shell::DefSubclassProc;
    use windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE;

    // SAFETY: forwards message to default window proc on the UI thread.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if msg == WM_SETTINGCHANGE {
        let state = LAST_STATE.load(Ordering::Relaxed);
        if state != u8::MAX {
            apply_dwm(hwnd, state);
        }
    }
    result
}

#[cfg(windows)]
fn apply_dwm(hwnd: windows::Win32::Foundation::HWND, state: u8) {
    use windows::Win32::Graphics::Dwm::{
        DWM_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW,
        DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DwmSetWindowAttribute,
    };

    let show = (state & 1) != 0;
    let light = (state & 2) != 0;
    let mode = u8_to_mode(RUNTIME_MODE.load(Ordering::Relaxed));
    let backdrop_type: DWM_SYSTEMBACKDROP_TYPE = if !show {
        DWMSBT_NONE
    } else {
        match mode {
            BackdropMode::None => DWMSBT_NONE,
            BackdropMode::Mica => DWMSBT_MAINWINDOW,
            BackdropMode::MicaAlt => DWMSBT_TABBEDWINDOW,
            BackdropMode::Acrylic => DWMSBT_TRANSIENTWINDOW,
        }
    };
    let dark = windows::core::BOOL::from(!light);
    // SAFETY: `hwnd` is our app window and sizes match Win32 DWM attribute contracts.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const windows::core::BOOL).cast(),
            std::mem::size_of_val(&dark) as u32,
        );
        if let Err(err) = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&backdrop_type as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
            std::mem::size_of_val(&backdrop_type) as u32,
        ) {
            log::warn!("spite-visuals: DwmSetWindowAttribute(SYSTEMBACKDROP_TYPE) failed: {err}");
        }
    }
}
