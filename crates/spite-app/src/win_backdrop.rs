//! Windows 11 DWM backdrop material behind the window (Mica, Mica Alt, or Acrylic).
//! Only composited cleanly on OpenGL (`wgpu` swapchains are not composited with DWM backdrop).

use std::sync::OnceLock;

use crate::renderer::Renderer;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowBackdrop {
    #[default]
    None,
    Mica,
    MicaAlt,
    Acrylic,
}

impl WindowBackdrop {
    pub const ALL: [Self; 4] = [Self::None, Self::Mica, Self::MicaAlt, Self::Acrylic];

    pub fn from_key(key: &str) -> Self {
        match key.trim().to_ascii_lowercase().as_str() {
            "mica" => Self::Mica,
            "mica_alt" | "mica-alt" => Self::MicaAlt,
            "acrylic" => Self::Acrylic,
            _ => Self::None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Mica => "mica",
            Self::MicaAlt => "mica_alt",
            Self::Acrylic => "acrylic",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Mica => "Mica",
            Self::MicaAlt => "Mica Alt",
            Self::Acrylic => "Acrylic",
        }
    }
}

static ACTIVE: OnceLock<WindowBackdrop> = OnceLock::new();

pub fn init(saved_setting: &str, renderer: Renderer) -> bool {
    let b = if supported() && renderer == Renderer::OpenGl {
        WindowBackdrop::from_key(saved_setting)
    } else {
        WindowBackdrop::None
    };
    log::info!("window_backdrop: {b:?}");
    let _ = ACTIVE.set(b);
    b != WindowBackdrop::None
}

pub fn active() -> WindowBackdrop {
    *ACTIVE.get_or_init(WindowBackdrop::default)
}

pub fn shows() -> bool {
    active() != WindowBackdrop::None
}

#[cfg(windows)]
pub fn supported() -> bool {
    windows_build().is_some_and(|build| build >= 22621)
}

#[cfg(windows)]
pub fn windows_build() -> Option<u32> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;
    let mut buf = [0u16; 16];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if read.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).parse().ok()
}

#[cfg(not(windows))]
pub fn supported() -> bool {
    false
}

#[cfg(windows)]
static WINDOW: std::sync::atomic::AtomicPtr<std::ffi::c_void> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

#[cfg(windows)]
static LAST: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);

#[cfg(windows)]
pub fn prepare(hwnd: *mut std::ffi::c_void) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
    use windows::Win32::UI::Controls::MARGINS;
    use windows::Win32::UI::Shell::SetWindowSubclass;

    if active() != WindowBackdrop::None && !hwnd.is_null() {
        WINDOW.store(hwnd, std::sync::atomic::Ordering::Relaxed);
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        unsafe {
            let _ = DwmExtendFrameIntoClientArea(HWND(hwnd), &margins);
            if !SetWindowSubclass(HWND(hwnd), Some(settings_changed), 0, 0).as_bool() {
                log::warn!("win_backdrop: could not subclass window");
            }
        }
    }
}

#[cfg(not(windows))]
pub fn prepare(_hwnd: *mut std::ffi::c_void) {}

#[cfg(windows)]
pub fn follow(show: bool, light: bool) {
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmGetWindowAttribute};

    let hwnd = HWND(WINDOW.load(Ordering::Relaxed));
    if hwnd.0.is_null() {
        return;
    }
    let mut now = windows::core::BOOL::default();
    let read = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &mut now as *mut _ as *mut _,
            std::mem::size_of_val(&now) as u32,
        )
    };
    let kept = read.is_err() || now.as_bool() != light;
    let state = (show as u8) | ((light as u8) << 1);
    if LAST.swap(state, Ordering::Relaxed) != state || !kept {
        apply(hwnd, state);
    }
}

#[cfg(not(windows))]
pub fn follow(_show: bool, _light: bool) {}

#[cfg(windows)]
unsafe extern "system" fn settings_changed(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _: usize,
    _: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{WM_NCDESTROY, WM_SETTINGCHANGE};
    if msg == WM_NCDESTROY {
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(settings_changed), 0) };
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    let last = LAST.load(std::sync::atomic::Ordering::Relaxed);
    if msg == WM_SETTINGCHANGE && last != u8::MAX {
        apply(hwnd, last);
    }
    result
}

#[cfg(windows)]
fn apply(hwnd: windows::Win32::Foundation::HWND, state: u8) {
    use windows::Win32::Graphics::Dwm::{
        DWM_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW,
        DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DwmSetWindowAttribute,
    };

    let (show, light) = (state & 1 != 0, state & 2 != 0);
    let kind: DWM_SYSTEMBACKDROP_TYPE = match active() {
        _ if !show => DWMSBT_NONE,
        WindowBackdrop::None => return,
        WindowBackdrop::Mica => DWMSBT_MAINWINDOW,
        WindowBackdrop::MicaAlt => DWMSBT_TABBEDWINDOW,
        WindowBackdrop::Acrylic => DWMSBT_TRANSIENTWINDOW,
    };
    let dark = windows::core::BOOL::from(!light);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            std::mem::size_of_val(&dark) as u32,
        );
        if let Err(e) = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &kind as *const _ as *const _,
            std::mem::size_of_val(&kind) as u32,
        ) {
            log::warn!("win_backdrop: {e}");
        }
    }
}
