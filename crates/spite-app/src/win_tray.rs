//! Windows system tray icon (`Shell_NotifyIconW`), native popup context menu,
//! dynamic now-playing tooltip, and close-to-tray hide/restore helpers.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    Show,
    ToggleShow,
    PlayPause,
    Next,
    Prev,
    Quit,
}

pub const WM_TRAYICON: u32 = 0x8000 + 42; // WM_APP + 42

#[cfg(windows)]
mod imp {
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use parking_lot::Mutex;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NIN_SELECT, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIcon, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, HICON,
        IsIconic, IsWindowVisible, MF_SEPARATOR, MF_STRING, PostMessageW, SW_HIDE, SW_RESTORE,
        SW_SHOW, SetForegroundWindow, ShowWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY,
        TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_COMMAND, WM_CONTEXTMENU,
        WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
    };
    use windows::core::PCWSTR;

    use super::{TrayAction, WM_TRAYICON};
    use crate::single_instance::is_qa_env;

    const TRAY_ICON_ID: u32 = 1;
    const CMD_SHOW_HIDE: usize = 41001;
    const CMD_PLAY_PAUSE: usize = 41002;
    const CMD_NEXT: usize = 41003;
    const CMD_PREV: usize = 41004;
    const CMD_QUIT: usize = 41005;

    static TRAY_ACTIVE: AtomicBool = AtomicBool::new(false);
    static TRAY_HWND: AtomicUsize = AtomicUsize::new(0);
    static TRAY_HICON: AtomicUsize = AtomicUsize::new(0);
    static TRAY_ACTIONS: Mutex<Vec<TrayAction>> = Mutex::new(Vec::new());
    static LAST_TIP: Mutex<String> = Mutex::new(String::new());
    static EGUI_CTX: Mutex<Option<egui::Context>> = Mutex::new(None);

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn fill_tip(buf: &mut [u16; 128], tip: &str) {
        buf.fill(0);
        for (dst, ch) in buf.iter_mut().take(127).zip(tip.encode_utf16()) {
            *dst = ch;
        }
    }

    fn push_action(action: TrayAction) {
        TRAY_ACTIONS.lock().push(action);
        if let Some(ctx) = EGUI_CTX.lock().as_ref() {
            ctx.request_repaint();
        }
    }

    /// Generates a crisp 32x32 32-bpp ARGB brand icon (`#1DB954` disk + sound waves).
    fn create_brand_icon() -> Option<HICON> {
        const W: usize = 32;
        const H: usize = 32;
        let mut xor_bgra = vec![0u8; W * H * 4];
        // AND mask: 1 bit per pixel (0 = opaque / use alpha channel).
        let and_mask = [0u8; (W / 8) * H];

        let cx = 15.5f32;
        let cy = 15.5f32;
        let r_outer = 14.5f32;

        for y in 0..H {
            for x in 0..W {
                let dx = x as f32 - cx;
                let dy = y as f32 - cy;
                let dist = (dx * dx + dy * dy).sqrt();
                let idx = (y * W + x) * 4;

                if dist > r_outer {
                    continue;
                }

                // Soft anti-aliased edge
                let edge_alpha = ((r_outer - dist).clamp(0.0, 1.0) * 255.0) as u8;

                // Three subtle sound wave bars inside the circle
                let mut is_wave = false;
                let y_norm = (y as f32 - 10.5) / 2.2;
                let bar1 = (y_norm - (dx * 0.08 + 0.0)).abs() < 0.75 && dx.abs() < 8.5;
                let bar2 = (y_norm - (dx * 0.08 + 2.0)).abs() < 0.65 && dx.abs() < 7.0;
                let bar3 = (y_norm - (dx * 0.08 + 4.0)).abs() < 0.55 && dx.abs() < 5.5;
                if bar1 || bar2 || bar3 {
                    is_wave = true;
                }

                let (r, g, b) = if is_wave {
                    (16u8, 22u8, 18u8)
                } else {
                    // Subtle radial highlight across Spotify green
                    let shade = 1.0 - (dist / r_outer) * 0.14;
                    (
                        (29.0 * shade) as u8,
                        (185.0 * shade) as u8,
                        (84.0 * shade) as u8,
                    )
                };

                xor_bgra[idx] = b;
                xor_bgra[idx + 1] = g;
                xor_bgra[idx + 2] = r;
                xor_bgra[idx + 3] = edge_alpha;
            }
        }

        let icon = unsafe { CreateIcon(None, W as i32, H as i32, 1, 32, and_mask.as_ptr(), xor_bgra.as_ptr()) };
        icon.ok().filter(|h| !h.is_invalid())
    }

    pub fn set_egui_ctx(ctx: &egui::Context) {
        *EGUI_CTX.lock() = Some(ctx.clone());
    }

    pub fn init(raw_hwnd: *mut std::ffi::c_void) -> bool {
        if raw_hwnd.is_null() || is_qa_env() {
            return false;
        }
        if TRAY_ACTIVE.load(Ordering::Acquire) {
            return true;
        }

        let Some(icon) = create_brand_icon() else {
            log::warn!("win_tray: CreateIcon failed");
            return false;
        };

        let hwnd = HWND(raw_hwnd);
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAYICON,
            hIcon: icon,
            ..Default::default()
        };
        let initial_tip = "spitefy";
        fill_tip(&mut nid.szTip, initial_tip);

        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool();
        if !added {
            unsafe {
                let _ = DestroyIcon(icon);
            }
            log::warn!("win_tray: Shell_NotifyIconW(NIM_ADD) failed");
            return false;
        }

        TRAY_HWND.store(raw_hwnd as usize, Ordering::Release);
        TRAY_HICON.store(icon.0 as usize, Ordering::Release);
        *LAST_TIP.lock() = initial_tip.to_owned();
        TRAY_ACTIVE.store(true, Ordering::Release);
        true
    }

    pub fn is_active() -> bool {
        TRAY_ACTIVE.load(Ordering::Acquire)
    }

    pub fn update_tooltip(tip: &str) {
        if !is_active() {
            return;
        }
        let raw_hwnd = TRAY_HWND.load(Ordering::Acquire) as *mut std::ffi::c_void;
        if raw_hwnd.is_null() {
            return;
        }
        {
            let mut last = LAST_TIP.lock();
            if *last == tip {
                return;
            }
            *last = tip.to_owned();
        }

        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(raw_hwnd),
            uID: TRAY_ICON_ID,
            uFlags: NIF_TIP,
            ..Default::default()
        };
        fill_tip(&mut nid.szTip, tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn show_window() {
        let raw_hwnd = TRAY_HWND.load(Ordering::Acquire) as *mut std::ffi::c_void;
        if raw_hwnd.is_null() {
            return;
        }
        let hwnd = HWND(raw_hwnd);
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        if let Some(ctx) = EGUI_CTX.lock().as_ref() {
            ctx.request_repaint();
        }
    }

    pub fn hide_window() {
        let raw_hwnd = TRAY_HWND.load(Ordering::Acquire) as *mut std::ffi::c_void;
        if raw_hwnd.is_null() {
            return;
        }
        unsafe {
            let _ = ShowWindow(HWND(raw_hwnd), SW_HIDE);
        }
    }

    pub fn toggle_window_visibility() {
        let raw_hwnd = TRAY_HWND.load(Ordering::Acquire) as *mut std::ffi::c_void;
        if raw_hwnd.is_null() {
            return;
        }
        let hwnd = HWND(raw_hwnd);
        let visible = unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };
        if visible {
            hide_window();
        } else {
            show_window();
        }
    }

    pub fn drain_actions() -> Vec<TrayAction> {
        let mut q = TRAY_ACTIONS.lock();
        std::mem::take(&mut *q)
    }

    pub fn remove() {
        if !TRAY_ACTIVE.swap(false, Ordering::AcqRel) {
            return;
        }
        let raw_hwnd = TRAY_HWND.swap(0, Ordering::AcqRel) as *mut std::ffi::c_void;
        if !raw_hwnd.is_null() {
            let nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: HWND(raw_hwnd),
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
        let raw_icon = TRAY_HICON.swap(0, Ordering::AcqRel) as *mut std::ffi::c_void;
        if !raw_icon.is_null() {
            unsafe {
                let _ = DestroyIcon(HICON(raw_icon));
            }
        }
    }

    fn dispatch_command(cmd_id: usize) -> bool {
        match cmd_id {
            CMD_SHOW_HIDE => {
                push_action(TrayAction::ToggleShow);
                true
            }
            CMD_PLAY_PAUSE => {
                push_action(TrayAction::PlayPause);
                true
            }
            CMD_NEXT => {
                push_action(TrayAction::Next);
                true
            }
            CMD_PREV => {
                push_action(TrayAction::Prev);
                true
            }
            CMD_QUIT => {
                push_action(TrayAction::Quit);
                true
            }
            _ => false,
        }
    }

    unsafe fn show_context_menu(hwnd: HWND) {
        let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };

        let show_label = to_wide("Show / Hide");
        let play_label = to_wide("Play / Pause");
        let next_label = to_wide("Next Track");
        let prev_label = to_wide("Previous Track");
        let quit_label = to_wide("Quit spitefy");

        unsafe {
            let _ = AppendMenuW(menu, MF_STRING, CMD_SHOW_HIDE, PCWSTR(show_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_PLAY_PAUSE, PCWSTR(play_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, CMD_NEXT, PCWSTR(next_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, CMD_PREV, PCWSTR(prev_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, PCWSTR(quit_label.as_ptr()));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                Some(0),
                hwnd,
                None,
            );
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);

            if cmd.0 > 0 {
                dispatch_command(cmd.0 as usize);
            }
        }
    }

    pub fn show_balloon(title: &str, body: &str) {
        if is_qa_env() || !TRAY_ACTIVE.load(Ordering::Acquire) {
            return;
        }
        let raw = TRAY_HWND.load(Ordering::Relaxed);
        if raw == 0 {
            return;
        }
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(raw as *mut _),
            uID: TRAY_ICON_ID,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_INFO,
            ..Default::default()
        };
        for (dst, ch) in nid.szInfoTitle.iter_mut().take(63).zip(title.encode_utf16()) {
            *dst = ch;
        }
        for (dst, ch) in nid.szInfo.iter_mut().take(255).zip(body.encode_utf16()) {
            *dst = ch;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn is_window_hidden() -> bool {
        let raw = TRAY_HWND.load(Ordering::Relaxed);
        if raw == 0 {
            return false;
        }
        unsafe { !IsWindowVisible(HWND(raw as *mut _)).as_bool() }
    }

    /// Called from the window subclass proc on `WM_TRAYICON` or tray `WM_COMMAND`.
    pub fn handle_window_message(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        if msg == WM_TRAYICON {
            let event = (lparam.0 as u32) & 0xFFFF;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK | NIN_SELECT => {
                    push_action(TrayAction::Show);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => unsafe {
                    show_context_menu(hwnd);
                },
                _ => {}
            }
            return Some(LRESULT(0));
        }

        if msg == WM_COMMAND {
            let cmd_id = wparam.0 & 0xFFFF;
            if dispatch_command(cmd_id) {
                return Some(LRESULT(0));
            }
        }

        None
    }
}

#[cfg(not(windows))]
mod imp {
    use super::TrayAction;

    pub fn set_egui_ctx(_ctx: &egui::Context) {}
    pub fn init(_raw_hwnd: *mut std::ffi::c_void) -> bool {
        false
    }
    pub fn is_active() -> bool {
        false
    }
    pub fn show_balloon(title: &str, body: &str) {
        if is_qa_env() || !TRAY_ACTIVE.load(Ordering::Acquire) {
            return;
        }
        let raw = TRAY_HWND.load(Ordering::Relaxed);
        if raw == 0 {
            return;
        }
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(raw as *mut _),
            uID: TRAY_ICON_ID,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_INFO,
            ..Default::default()
        };
        for (dst, ch) in nid.szInfoTitle.iter_mut().take(63).zip(title.encode_utf16()) {
            *dst = ch;
        }
        for (dst, ch) in nid.szInfo.iter_mut().take(255).zip(body.encode_utf16()) {
            *dst = ch;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn is_window_hidden() -> bool {
        false
    }
    pub fn update_tooltip(_tip: &str) {}
    pub fn show_balloon(_title: &str, _body: &str) {}
    pub fn show_window() {}
    pub fn hide_window() {}
    pub fn toggle_window_visibility() {}
    pub fn drain_actions() -> Vec<TrayAction> {
        Vec::new()
    }
    pub fn remove() {}
}

pub use imp::{
    drain_actions, hide_window, init, is_active, is_window_hidden, remove, set_egui_ctx,
    show_balloon, show_window, toggle_window_visibility, update_tooltip,
};

#[cfg(windows)]
pub use imp::handle_window_message;
