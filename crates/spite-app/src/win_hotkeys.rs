//! System-wide Windows global hotkeys via `RegisterHotKey` / `UnregisterHotKey`.

#[cfg(windows)]
mod imp {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use parking_lot::Mutex;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey,
    };
    use windows::Win32::UI::WindowsAndMessaging::WM_HOTKEY;

    use crate::keybindings::ShortcutChord;
    use crate::single_instance::is_qa_env;

    static HOTKEY_HWND: AtomicUsize = AtomicUsize::new(0);
    static REGISTERED: Mutex<Vec<(i32, String)>> = Mutex::new(Vec::new());
    static ACTIONS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static EGUI_CTX: Mutex<Option<egui::Context>> = Mutex::new(None);

    pub fn set_egui_ctx(ctx: &egui::Context) {
        *EGUI_CTX.lock() = Some(ctx.clone());
    }

    pub fn init(raw_hwnd: *mut std::ffi::c_void) {
        if is_qa_env() || raw_hwnd.is_null() {
            return;
        }
        HOTKEY_HWND.store(raw_hwnd as usize, Ordering::Relaxed);
    }

    /// Must run on the thread that created the window; Windows rejects it from any other.
    pub fn sync_hotkeys(bindings: &BTreeMap<String, String>) {
        if is_qa_env() {
            return;
        }
        let raw = HOTKEY_HWND.load(Ordering::Relaxed);
        if raw == 0 {
            return;
        }
        let hwnd = HWND(raw as *mut _);
        let mut reg = REGISTERED.lock();
        for (id, _) in reg.drain(..) {
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), id);
            }
        }
        let mut next_id = 9100i32;
        for (action, chord_str) in bindings {
            let trimmed = chord_str.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(chord) = ShortcutChord::parse(trimmed)
                && let Some((mods, vk)) = chord.to_win32_vk()
            {
                let res =
                    unsafe { RegisterHotKey(Some(hwnd), next_id, HOT_KEY_MODIFIERS(mods), vk) };
                if res.is_ok() {
                    reg.push((next_id, action.clone()));
                    next_id += 1;
                } else {
                    log::warn!(
                        "global hotkey {trimmed} for {action} is already taken by another app"
                    );
                }
            }
        }
    }

    pub fn handle_window_message(
        _hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        if msg != WM_HOTKEY {
            return None;
        }
        let id = wparam.0 as i32;
        let action = REGISTERED
            .lock()
            .iter()
            .find(|(reg_id, _)| *reg_id == id)
            .map(|(_, act)| act.clone());
        if let Some(act) = action {
            ACTIONS.lock().push(act);
            if let Some(ctx) = EGUI_CTX.lock().as_ref() {
                ctx.request_repaint();
            }
            return Some(LRESULT(0));
        }
        None
    }

    pub fn drain_actions() -> Vec<String> {
        std::mem::take(&mut *ACTIONS.lock())
    }

    pub fn unregister_all() {
        let raw = HOTKEY_HWND.swap(0, Ordering::Relaxed);
        if raw == 0 {
            return;
        }
        let hwnd = HWND(raw as *mut _);
        for (id, _) in REGISTERED.lock().drain(..) {
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), id);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::collections::BTreeMap;
    pub fn set_egui_ctx(_ctx: &egui::Context) {}
    pub fn init(_raw_hwnd: *mut std::ffi::c_void) {}
    pub fn sync_hotkeys(_bindings: &BTreeMap<String, String>) {}
    pub fn drain_actions() -> Vec<String> {
        Vec::new()
    }
    pub fn unregister_all() {}
}

#[cfg(windows)]
pub use imp::handle_window_message;
pub use imp::{drain_actions, init, set_egui_ctx, sync_hotkeys, unregister_all};
