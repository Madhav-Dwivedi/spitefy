//! Windows desktop integration: brand HICON, system tray + context menu,
//! minimize-to-tray, Taskbar `ITaskbarList3` thumbnail buttons, and global media hotkeys (MIT).

use std::ffi::c_void;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::Sender;
use image::ImageEncoder;
use image::codecs::png::PngEncoder;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopCommand {
    ShowWindow,
    TogglePlayPause,
    Next,
    Previous,
    ToggleMiniPlayer,
    Quit,
}

#[derive(Clone, Copy)]
enum GlyphKind {
    Previous,
    Play,
    Pause,
    Next,
}

fn fill_pixel(rgba: &mut [u8], size: u32, x: i32, y: i32, col: [u8; 4]) {
    if x < 0 || y < 0 || x >= size as i32 || y >= size as i32 {
        return;
    }
    let idx = ((y as u32 * size + x as u32) * 4) as usize;
    rgba[idx..idx + 4].copy_from_slice(&col);
}

fn blend_pixel(rgba: &mut [u8], size: u32, x: i32, y: i32, col: [u8; 4], coverage: f32) {
    if coverage <= 0.0 || x < 0 || y < 0 || x >= size as i32 || y >= size as i32 {
        return;
    }
    let a = (f32::from(col[3]) * coverage.clamp(0.0, 1.0)).round() as u8;
    fill_pixel(rgba, size, x, y, [col[0], col[1], col[2], a]);
}

/// Renders the flat geometric 3-bar coral soundwave icon on a dark rounded square as RGBA PNG bytes.
pub fn render_brand_icon_png(size: u32) -> Vec<u8> {
    let mut rgba = vec![0_u8; (size * size * 4) as usize];
    let s = size as f32;
    let radius = (s * 0.22).max(2.0);
    let half = s * 0.5;
    let max_half = half - 1.0 - radius;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5 - half;
            let fy = y as f32 + 0.5 - half;
            let qx = fx.abs() - max_half;
            let qy = fy.abs() - max_half;
            let dist = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - radius;
            if dist <= 0.5 {
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                blend_pixel(&mut rgba, size, x as i32, y as i32, [24, 24, 27, 255], cov);
            }
        }
    }

    // 3 coral (#FA2D48) bars
    let bar_col = [250_u8, 45, 72, 255];
    let bar_w = (s * 0.13).max(2.0);
    let bars = [
        (0.28 * s, 0.34 * s, 0.66 * s),
        (0.50 * s, 0.20 * s, 0.80 * s),
        (0.72 * s, 0.30 * s, 0.70 * s),
    ];
    for (cx, y0, y1) in bars {
        let x0 = (cx - bar_w * 0.5).floor() as i32;
        let x1 = (cx + bar_w * 0.5).ceil() as i32;
        for py in (y0.floor() as i32)..=(y1.ceil() as i32) {
            for px in x0..=x1 {
                fill_pixel(&mut rgba, size, px, py, bar_col);
            }
        }
    }

    encode_png_rgba(&rgba, size)
}

fn render_glyph_png(size: u32, kind: GlyphKind) -> Vec<u8> {
    let mut rgba = vec![0_u8; (size * size * 4) as usize];
    let s = size as f32;
    let white = [245_u8, 245, 247, 255];

    let fill_rect = |rgba: &mut [u8], x0: f32, y0: f32, x1: f32, y1: f32| {
        for py in (y0.floor() as i32)..=(y1.ceil() as i32) {
            for px in (x0.floor() as i32)..=(x1.ceil() as i32) {
                fill_pixel(rgba, size, px, py, white);
            }
        }
    };

    match kind {
        GlyphKind::Play => {
            for py in 0..size as i32 {
                let fy = py as f32 + 0.5;
                if fy < 0.22 * s || fy > 0.78 * s {
                    continue;
                }
                let t = ((fy - 0.5 * s).abs() / (0.28 * s)).clamp(0.0, 1.0);
                let x_start = 0.28 * s;
                let x_end = x_start + (1.0 - t) * (0.48 * s);
                for px in (x_start.floor() as i32)..=(x_end.ceil() as i32) {
                    fill_pixel(&mut rgba, size, px, py, white);
                }
            }
        }
        GlyphKind::Pause => {
            fill_rect(&mut rgba, 0.25 * s, 0.22 * s, 0.42 * s, 0.78 * s);
            fill_rect(&mut rgba, 0.58 * s, 0.22 * s, 0.75 * s, 0.78 * s);
        }
        GlyphKind::Previous => {
            fill_rect(&mut rgba, 0.22 * s, 0.24 * s, 0.31 * s, 0.76 * s);
            for py in 0..size as i32 {
                let fy = py as f32 + 0.5;
                if fy < 0.24 * s || fy > 0.76 * s {
                    continue;
                }
                let t = ((fy - 0.5 * s).abs() / (0.26 * s)).clamp(0.0, 1.0);
                let x_end = 0.76 * s;
                let x_start = x_end - (1.0 - t) * (0.38 * s);
                for px in (x_start.floor() as i32)..=(x_end.ceil() as i32) {
                    fill_pixel(&mut rgba, size, px, py, white);
                }
            }
        }
        GlyphKind::Next => {
            for py in 0..size as i32 {
                let fy = py as f32 + 0.5;
                if fy < 0.24 * s || fy > 0.76 * s {
                    continue;
                }
                let t = ((fy - 0.5 * s).abs() / (0.26 * s)).clamp(0.0, 1.0);
                let x_start = 0.24 * s;
                let x_end = x_start + (1.0 - t) * (0.38 * s);
                for px in (x_start.floor() as i32)..=(x_end.ceil() as i32) {
                    fill_pixel(&mut rgba, size, px, py, white);
                }
            }
            fill_rect(&mut rgba, 0.69 * s, 0.24 * s, 0.78 * s, 0.76 * s);
        }
    }

    encode_png_rgba(&rgba, size)
}

fn encode_png_rgba(rgba: &[u8], size: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let encoder = PngEncoder::new(Cursor::new(&mut out));
    let _ = encoder.write_image(rgba, size, size, image::ExtendedColorType::Rgba8);
    out
}

#[cfg(windows)]
mod imp {
    use super::*;

    use std::thread::JoinHandle;

    use parking_lot::Mutex;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
        VK_LEFT, VK_M, VK_RIGHT, VK_SPACE,
    };
    use windows::Win32::UI::Shell::{
        DefSubclassProc, ITaskbarList3, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
        NIM_MODIFY, NOTIFYICONDATAW, RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
        THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_ENABLED, THBN_CLICKED, THUMBBUTTON, TaskbarList,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyIcon, DestroyMenu,
        GetCursorPos, GetMessageW, HICON, ICON_BIG, ICON_SMALL, IMAGE_FLAGS, IsIconic,
        IsWindowVisible, MF_SEPARATOR, MF_STRING, MSG, PostThreadMessageW, PostMessageW,
        RegisterWindowMessageW, SC_MINIMIZE, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow,
        ShowWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_APP,
        WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
        WM_RBUTTONUP, WM_SETICON, WM_SYSCOMMAND,
    };
    use windows::core::{PCWSTR, w};

    const SUBCLASS_ID: usize = 0x5350_4954;
    const WM_TRAY_ICON: u32 = WM_APP + 101;
    const WM_HOTKEYS_SET: u32 = WM_APP + 102;
    const TRAY_UID: u32 = 1;

    const THB_ID_PREV: u32 = 1001;
    const THB_ID_PLAY_PAUSE: u32 = 1002;
    const THB_ID_NEXT: u32 = 1003;

    const IDM_SHOW_HIDE: u32 = 2001;
    const IDM_PLAY_PAUSE: u32 = 2002;
    const IDM_NEXT: u32 = 2003;
    const IDM_PREV: u32 = 2004;
    const IDM_QUIT: u32 = 2005;

    const HK_TOGGLE: i32 = 1;
    const HK_NEXT: i32 = 2;
    const HK_PREV: i32 = 3;
    const HK_MINI: i32 = 4;

    struct SubclassCtx {
        hwnd_raw: isize,
        cmd_tx: Sender<DesktopCommand>,
        repaint_ctx: egui::Context,
        minimize_to_tray: Arc<AtomicBool>,
        allow_quit: Arc<AtomicBool>,
        taskbar_created_msg: u32,
        playing: bool,
    }

    static SUBCLASS_CTX: Mutex<Option<SubclassCtx>> = Mutex::new(None);

    pub struct DesktopController {
        hwnd: Option<HWND>,
        tray_added: bool,
        taskbar: Option<ITaskbarList3>,
        thumb_added: bool,
        brand_icon_sm: Option<HICON>,
        brand_icon_lg: Option<HICON>,
        icon_prev: Option<HICON>,
        icon_play: Option<HICON>,
        icon_pause: Option<HICON>,
        icon_next: Option<HICON>,
        minimize_to_tray: Arc<AtomicBool>,
        hotkey_thread: Option<JoinHandle<()>>,
        hotkey_thread_id: Arc<Mutex<Option<u32>>>,
        last_playing: Option<bool>,
        last_label: Option<String>,
    }

    impl DesktopController {
        pub fn start(
            hwnd_ptr: Option<*mut c_void>,
            cmd_tx: Sender<DesktopCommand>,
            repaint_ctx: egui::Context,
            minimize_to_tray_init: bool,
            global_hotkeys_init: bool,
            allow_quit: Arc<AtomicBool>,
        ) -> Self {
            let hwnd = hwnd_ptr.map(|p| HWND(p));
            let minimize_to_tray = Arc::new(AtomicBool::new(minimize_to_tray_init));

            let brand_icon_sm = load_hicon(&render_brand_icon_png(16), 16);
            let brand_icon_lg = load_hicon(&render_brand_icon_png(32), 32);
            let icon_prev = load_hicon(&render_glyph_png(24, GlyphKind::Previous), 24);
            let icon_play = load_hicon(&render_glyph_png(24, GlyphKind::Play), 24);
            let icon_pause = load_hicon(&render_glyph_png(24, GlyphKind::Pause), 24);
            let icon_next = load_hicon(&render_glyph_png(24, GlyphKind::Next), 24);

            let mut tray_added = false;
            let mut taskbar = None;
            let mut thumb_added = false;

            if let Some(h) = hwnd {
                unsafe {
                    if let Some(ic) = brand_icon_sm {
                        let _ = PostMessageW(Some(h), WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(ic.0 as isize));
                    }
                    if let Some(ic) = brand_icon_lg {
                        let _ = PostMessageW(Some(h), WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(ic.0 as isize));
                    }
                }

                let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) };
                *SUBCLASS_CTX.lock() = Some(SubclassCtx {
                    hwnd_raw: h.0 as isize,
                    cmd_tx: cmd_tx.clone(),
                    repaint_ctx: repaint_ctx.clone(),
                    minimize_to_tray: Arc::clone(&minimize_to_tray),
                    allow_quit,
                    taskbar_created_msg,
                    playing: false,
                });

                unsafe {
                    let _ = SetWindowSubclass(h, Some(subclass_proc), SUBCLASS_ID, 0);
                }

                if let Some(tray_icon) = brand_icon_sm.or(brand_icon_lg) {
                    let mut nid = build_nid(h, Some(tray_icon), Some("spite-fy"));
                    nid.uFlags |= NIF_MESSAGE;
                    nid.uCallbackMessage = WM_TRAY_ICON;
                    tray_added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
                }

                if let Ok(tb) = unsafe { CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) } {
                    if unsafe { tb.HrInit() }.is_ok() {
                        if let (Some(ip), Some(ipp), Some(inext)) = (icon_prev, icon_play, icon_next) {
                            let btns = [
                                make_thumb_btn(THB_ID_PREV, ip, "Previous"),
                                make_thumb_btn(THB_ID_PLAY_PAUSE, ipp, "Play"),
                                make_thumb_btn(THB_ID_NEXT, inext, "Next"),
                            ];
                            thumb_added = unsafe { tb.ThumbBarAddButtons(h, &btns) }.is_ok();
                        }
                        taskbar = Some(tb);
                    }
                }
            }

            let hotkey_thread_id = Arc::new(Mutex::new(None));
            let tid_slot = Arc::clone(&hotkey_thread_id);
            let hk_tx = cmd_tx;
            let hk_ctx = repaint_ctx;
            let hotkey_thread = std::thread::Builder::new()
                .name("spite-hotkeys".to_owned())
                .spawn(move || hotkey_loop(tid_slot, global_hotkeys_init, hk_tx, hk_ctx))
                .ok();

            Self {
                hwnd,
                tray_added,
                taskbar,
                thumb_added,
                brand_icon_sm,
                brand_icon_lg,
                icon_prev,
                icon_play,
                icon_pause,
                icon_next,
                minimize_to_tray,
                hotkey_thread,
                hotkey_thread_id,
                last_playing: None,
                last_label: None,
            }
        }

        pub fn sync_playback(&mut self, playing: bool, track_label: Option<&str>) {
            let label_owned = track_label.unwrap_or("").to_owned();
            if self.last_playing == Some(playing)
                && self.last_label.as_deref() == Some(label_owned.as_str())
            {
                return;
            }
            self.last_playing = Some(playing);
            self.last_label = Some(label_owned.clone());

            if let Some(ctx) = SUBCLASS_CTX.lock().as_mut() {
                ctx.playing = playing;
            }

            let Some(hwnd) = self.hwnd else {
                return;
            };

            let tip = if label_owned.is_empty() {
                "spite-fy".to_owned()
            } else {
                format!("spite-fy — {label_owned}")
            };

            if self.tray_added {
                let nid = build_nid(hwnd, None, Some(&tip));
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
                }
            }

            if let Some(tb) = &self.taskbar {
                let wide = to_wide_null(&tip);
                unsafe {
                    let _ = tb.SetThumbnailTooltip(hwnd, PCWSTR::from_raw(wide.as_ptr()));
                }
                let btn_icon = if playing { self.icon_pause } else { self.icon_play };
                if let Some(ic) = btn_icon {
                    let play_btn = make_thumb_btn(
                        THB_ID_PLAY_PAUSE,
                        ic,
                        if playing { "Pause" } else { "Play" },
                    );
                    unsafe {
                        if self.thumb_added {
                            let _ = tb.ThumbBarUpdateButtons(hwnd, &[play_btn]);
                        } else if let (Some(ip), Some(inext)) = (self.icon_prev, self.icon_next) {
                            let btns = [
                                make_thumb_btn(THB_ID_PREV, ip, "Previous"),
                                play_btn,
                                make_thumb_btn(THB_ID_NEXT, inext, "Next"),
                            ];
                            self.thumb_added = tb.ThumbBarAddButtons(hwnd, &btns).is_ok();
                        }
                    }
                }
            }
        }

        pub fn set_minimize_to_tray(&self, enabled: bool) {
            self.minimize_to_tray.store(enabled, Ordering::Relaxed);
        }

        pub fn set_global_hotkeys(&self, enabled: bool) {
            if let Some(tid) = *self.hotkey_thread_id.lock() {
                unsafe {
                    let _ = PostThreadMessageW(
                        tid,
                        WM_HOTKEYS_SET,
                        WPARAM(usize::from(enabled)),
                        LPARAM(0),
                    );
                }
            }
        }

        pub fn hide_to_tray(&self) {
            if let Some(hwnd) = self.hwnd {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
        }

        pub fn show_window(&self) {
            if let Some(hwnd) = self.hwnd {
                restore_hwnd(hwnd);
            }
        }

        pub fn shutdown(&mut self) {
            if let Some(tid) = self.hotkey_thread_id.lock().take() {
                unsafe {
                    let _ = PostThreadMessageW(tid, windows::Win32::UI::WindowsAndMessaging::WM_QUIT, WPARAM(0), LPARAM(0));
                }
            }
            if let Some(h) = self.hotkey_thread.take() {
                let _ = h.join();
            }

            if let Some(hwnd) = self.hwnd.take() {
                if self.tray_added {
                    let mut nid = NOTIFYICONDATAW::default();
                    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                    nid.hWnd = hwnd;
                    nid.uID = TRAY_UID;
                    unsafe {
                        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                    }
                    self.tray_added = false;
                }
                unsafe {
                    let _ = RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
                }
            }
            *SUBCLASS_CTX.lock() = None;
            self.taskbar = None;

            for slot in [
                &mut self.brand_icon_sm,
                &mut self.brand_icon_lg,
                &mut self.icon_prev,
                &mut self.icon_play,
                &mut self.icon_pause,
                &mut self.icon_next,
            ] {
                if let Some(ic) = slot.take() {
                    unsafe {
                        let _ = DestroyIcon(ic);
                    }
                }
            }
        }
    }

    impl Drop for DesktopController {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    fn restore_hwnd(hwnd: HWND) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }

    fn load_hicon(png_bytes: &[u8], size: i32) -> Option<HICON> {
        if png_bytes.is_empty() {
            return None;
        }
        unsafe {
            CreateIconFromResourceEx(
                png_bytes,
                true,
                0x0003_0000,
                size,
                size,
                IMAGE_FLAGS(0),
            )
            .ok()
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn copy_wide(dst: &mut [u16], text: &str) {
        dst.fill(0);
        if dst.is_empty() {
            return;
        }
        let max = dst.len() - 1;
        for (slot, ch) in dst[..max].iter_mut().zip(text.encode_utf16()) {
            *slot = ch;
        }
    }

    fn build_nid(hwnd: HWND, icon: Option<HICON>, tip: Option<&str>) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_UID;
        if let Some(ic) = icon {
            nid.uFlags |= NIF_ICON;
            nid.hIcon = ic;
        }
        if let Some(t) = tip {
            nid.uFlags |= NIF_TIP;
            copy_wide(&mut nid.szTip, t);
        }
        nid
    }

    fn make_thumb_btn(id: u32, icon: HICON, tip: &str) -> THUMBBUTTON {
        let mut btn = THUMBBUTTON::default();
        btn.dwMask = THB_ICON | THB_TOOLTIP | THB_FLAGS;
        btn.iId = id;
        btn.hIcon = icon;
        btn.dwFlags = THBF_ENABLED;
        copy_wide(&mut btn.szTip, tip);
        btn
    }

    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _uid_subclass: usize,
        _dw_ref_data: usize,
    ) -> LRESULT {
        if msg == WM_TRAY_ICON {
            let ev = (lparam.0 & 0xFFFF) as u32;
            match ev {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    restore_hwnd(hwnd);
                    if let Some(ctx) = SUBCLASS_CTX.lock().as_ref() {
                        let _ = ctx.cmd_tx.send(DesktopCommand::ShowWindow);
                        ctx.repaint_ctx.request_repaint();
                    }
                    return LRESULT(0);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let is_playing = SUBCLASS_CTX.lock().as_ref().is_some_and(|c| c.playing);
                    show_tray_menu(hwnd, is_playing);
                    return LRESULT(0);
                }
                _ => {}
            }
        } else if msg == WM_COMMAND {
            let hi = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let lo = (wparam.0 & 0xFFFF) as u32;
            if hi == THBN_CLICKED {
                let cmd = match lo {
                    THB_ID_PREV => Some(DesktopCommand::Previous),
                    THB_ID_PLAY_PAUSE => Some(DesktopCommand::TogglePlayPause),
                    THB_ID_NEXT => Some(DesktopCommand::Next),
                    _ => None,
                };
                if let Some(c) = cmd {
                    if let Some(ctx) = SUBCLASS_CTX.lock().as_ref() {
                        let _ = ctx.cmd_tx.send(c);
                        ctx.repaint_ctx.request_repaint();
                    }
                    return LRESULT(0);
                }
            } else if hi == 0 {
                match lo {
                    IDM_SHOW_HIDE => {
                        let visible = unsafe { IsWindowVisible(hwnd).as_bool() }
                            && !unsafe { IsIconic(hwnd).as_bool() };
                        if visible {
                            unsafe {
                                let _ = ShowWindow(hwnd, SW_HIDE);
                            }
                        } else {
                            restore_hwnd(hwnd);
                            if let Some(ctx) = SUBCLASS_CTX.lock().as_ref() {
                                let _ = ctx.cmd_tx.send(DesktopCommand::ShowWindow);
                                ctx.repaint_ctx.request_repaint();
                            }
                        }
                        return LRESULT(0);
                    }
                    IDM_PLAY_PAUSE | IDM_NEXT | IDM_PREV => {
                        let cmd = match lo {
                            IDM_PLAY_PAUSE => DesktopCommand::TogglePlayPause,
                            IDM_NEXT => DesktopCommand::Next,
                            _ => DesktopCommand::Previous,
                        };
                        if let Some(ctx) = SUBCLASS_CTX.lock().as_ref() {
                            let _ = ctx.cmd_tx.send(cmd);
                            ctx.repaint_ctx.request_repaint();
                        }
                        return LRESULT(0);
                    }
                    IDM_QUIT => {
                        if let Some(ctx) = SUBCLASS_CTX.lock().as_ref() {
                            ctx.allow_quit.store(true, Ordering::Release);
                            let _ = ctx.cmd_tx.send(DesktopCommand::Quit);
                            ctx.repaint_ctx.request_repaint();
                        }
                        unsafe {
                            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                        return LRESULT(0);
                    }
                    _ => {}
                }
            }
        } else if msg == WM_SYSCOMMAND && (wparam.0 & 0xFFF0) == SC_MINIMIZE as usize {
            let hide = SUBCLASS_CTX
                .lock()
                .as_ref()
                .is_some_and(|c| c.hwnd_raw == hwnd.0 as isize && c.minimize_to_tray.load(Ordering::Relaxed));
            if hide {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                return LRESULT(0);
            }
        } else {
            let recreated = SUBCLASS_CTX
                .lock()
                .as_ref()
                .is_some_and(|c| c.taskbar_created_msg != 0 && msg == c.taskbar_created_msg);
            if recreated {
                if let Some(ctx) = SUBCLASS_CTX.lock().as_ref() {
                    ctx.repaint_ctx.request_repaint();
                }
            }
        }

        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    fn show_tray_menu(hwnd: HWND, playing: bool) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let visible = IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool();
            let toggle_label = to_wide_null(if visible { "Hide spite-fy" } else { "Show spite-fy" });
            let play_label = to_wide_null(if playing { "Pause" } else { "Play" });
            let _ = AppendMenuW(menu, MF_STRING, IDM_SHOW_HIDE as usize, PCWSTR::from_raw(toggle_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, IDM_PLAY_PAUSE as usize, PCWSTR::from_raw(play_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, IDM_NEXT as usize, w!("Next track"));
            let _ = AppendMenuW(menu, MF_STRING, IDM_PREV as usize, w!("Previous track"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, IDM_QUIT as usize, w!("Quit spite-fy"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(hwnd);
            let _ = TrackPopupMenuEx(
                menu,
                TPM_LEFTALIGN.0 | TPM_BOTTOMALIGN.0 | TPM_RIGHTBUTTON.0,
                pt.x,
                pt.y,
                hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }

    fn register_hotkeys(active: &mut bool, enable: bool) {
        if enable == *active {
            return;
        }
        unsafe {
            if enable {
                let mods: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
                let _ = RegisterHotKey(None, HK_TOGGLE, mods, u32::from(VK_SPACE.0));
                let _ = RegisterHotKey(None, HK_NEXT, mods, u32::from(VK_RIGHT.0));
                let _ = RegisterHotKey(None, HK_PREV, mods, u32::from(VK_LEFT.0));
                let _ = RegisterHotKey(None, HK_MINI, mods, u32::from(VK_M.0));
                *active = true;
            } else {
                for id in [HK_TOGGLE, HK_NEXT, HK_PREV, HK_MINI] {
                    let _ = UnregisterHotKey(None, id);
                }
                *active = false;
            }
        }
    }

    fn hotkey_loop(
        tid_slot: Arc<Mutex<Option<u32>>>,
        initial_enabled: bool,
        cmd_tx: Sender<DesktopCommand>,
        repaint_ctx: egui::Context,
    ) {
        let tid = unsafe { GetCurrentThreadId() };
        *tid_slot.lock() = Some(tid);

        let mut registered = false;
        register_hotkeys(&mut registered, initial_enabled);

        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            if msg.message == WM_HOTKEY {
                let cmd = match msg.wParam.0 as i32 {
                    HK_TOGGLE => Some(DesktopCommand::TogglePlayPause),
                    HK_NEXT => Some(DesktopCommand::Next),
                    HK_PREV => Some(DesktopCommand::Previous),
                    HK_MINI => Some(DesktopCommand::ToggleMiniPlayer),
                    _ => None,
                };
                if let Some(c) = cmd {
                    let _ = cmd_tx.send(c);
                    repaint_ctx.request_repaint();
                }
            } else if msg.message == WM_HOTKEYS_SET {
                register_hotkeys(&mut registered, msg.wParam.0 != 0);
            }
        }

        register_hotkeys(&mut registered, false);
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub struct DesktopController;

    impl DesktopController {
        pub fn start(
            _hwnd_ptr: Option<*mut c_void>,
            _cmd_tx: Sender<DesktopCommand>,
            _repaint_ctx: egui::Context,
            _minimize_to_tray_init: bool,
            _global_hotkeys_init: bool,
            _allow_quit: Arc<AtomicBool>,
        ) -> Self {
            Self
        }

        pub fn sync_playback(&mut self, _playing: bool, _track_label: Option<&str>) {}
        pub fn set_minimize_to_tray(&self, _enabled: bool) {}
        pub fn set_global_hotkeys(&self, _enabled: bool) {}
        pub fn hide_to_tray(&self) {}
        pub fn show_window(&self) {}
        pub fn shutdown(&mut self) {}
    }
}

pub use imp::DesktopController;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_png_generators_emit_valid_png_headers() {
        let brand = render_brand_icon_png(32);
        assert!(brand.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
        assert!(brand.len() > 64);

        for kind in [GlyphKind::Previous, GlyphKind::Play, GlyphKind::Pause, GlyphKind::Next] {
            let glyph = render_glyph_png(24, kind);
            assert!(glyph.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
        }
    }
}
