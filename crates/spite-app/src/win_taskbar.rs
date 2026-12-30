//! Native Windows thumbnail playback buttons and taskbar progress.
//! The window callback only signals changes. COM calls run in eframe's
//! logic pass, including when the app is minimized.
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use spite_core::{JamRole, JamSessionState};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{
    DefSubclassProc, ITaskbarList3, RemoveWindowSubclass, SetWindowSubclass, TBPF_NOPROGRESS,
    TBPF_NORMAL, TBPF_PAUSED, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_DISABLED, THBF_ENABLED,
    THBN_CLICKED, THUMBBUTTON, TaskbarList,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIcon, DestroyIcon, GetSystemMetrics, HICON, RegisterWindowMessageW, SM_CXICON, SM_CYICON,
    WM_COMMAND, WM_DPICHANGED, WM_NCDESTROY, WM_SETTINGCHANGE, WM_THEMECHANGED,
};
use windows::core::{Result, w};

use crate::views::titlebar::{MediaAction, push_media_action};

const PREV: u32 = 42001;
const TOGGLE: u32 = 42002;
const NEXT: u32 = 42003;

fn click(wparam: WPARAM) -> Option<MediaAction> {
    if (wparam.0 >> 16) & 0xffff != THBN_CLICKED as usize {
        return None;
    }
    match wparam.0 as u32 & 0xffff {
        PREV => Some(MediaAction::Prev),
        TOGGLE => Some(MediaAction::PlayPause),
        NEXT => Some(MediaAction::Next),
        _ => None,
    }
}

struct Signals {
    ctx: egui::Context,
    created: Cell<bool>,
    restyle: Cell<bool>,
}

// A dedicated subclass works with both the native and custom title bars.
// The subclass ID doubles as the registered TaskbarButtonCreated message.
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    created_msg: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: the window holds one Rc from installation until WM_NCDESTROY.
    // Subclass callbacks run on the same UI thread as Taskbar::sync.
    let ptr = data as *const Signals;
    if msg == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(window_proc), created_msg);
            drop(Rc::from_raw(ptr));
        }
    } else {
        let signals = unsafe { &*ptr };
        if msg == created_msg as u32 {
            signals.created.set(true);
            signals.ctx.request_repaint();
        } else if matches!(msg, WM_THEMECHANGED | WM_SETTINGCHANGE | WM_DPICHANGED) {
            signals.restyle.set(true);
            signals.ctx.request_repaint();
        } else if msg == WM_COMMAND
            && let Some(action) = click(wparam)
        {
            push_media_action(action);
            return LRESULT(0);
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Glyph {
    Previous,
    Play,
    Pause,
    Next,
}

impl Glyph {
    // Coordinates in a centered unit square. Side buttons are exact mirrors.
    fn covers(self, x: f32, y: f32) -> bool {
        let y = y.abs();
        match self {
            Self::Pause => (0.07..=0.28).contains(&x.abs()) && y <= 0.35,
            Self::Play => x >= -0.25 && y <= (0.38 - x) * 0.58,
            Self::Next | Self::Previous => {
                let x = if self == Self::Next { x } else { -x };
                ((0.205..=0.35).contains(&x) && y <= 0.33) || (x >= -0.35 && y <= (0.21 - x) * 0.59)
            }
        }
    }

    fn pixels(self, width: usize, height: usize, light: bool) -> Vec<u8> {
        // Supersample the edges and emit premultiplied BGRA for CreateIcon.
        let mut pixels = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                let mut hits = 0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let u = (x as f32 + (sx as f32 + 0.5) / 4.0) / width as f32;
                        let v = (y as f32 + (sy as f32 + 0.5) / 4.0) / height as f32;
                        hits += i32::from(self.covers(u - 0.5, v - 0.5));
                    }
                }
                let alpha = ((hits * 255 + 8) / 16) as u8;
                let color = if light { 0 } else { alpha };
                pixels.extend_from_slice(&[color, color, color, alpha]);
            }
        }
        pixels
    }
}

struct Icon(HICON);

impl Drop for Icon {
    fn drop(&mut self) {
        // Explorer copies the HICON during AddButtons / UpdateButtons.
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Controls {
    playing: bool,
    disabled: [bool; 3],
}

impl Controls {
    fn new(playing: bool, jam: &JamSessionState) -> Self {
        let dis = &jam.disallows;
        let disabled = if jam.role == JamRole::Participant {
            [
                dis.skipping_prev,
                if playing { dis.pausing } else { dis.resuming },
                dis.skipping_next,
            ]
        } else {
            [false; 3]
        };
        Self { playing, disabled }
    }

    fn specs(self) -> [(u32, Glyph, &'static str); 3] {
        [
            (PREV, Glyph::Previous, "Previous track"),
            if self.playing {
                (TOGGLE, Glyph::Pause, "Pause")
            } else {
                (TOGGLE, Glyph::Play, "Play")
            },
            (NEXT, Glyph::Next, "Next track"),
        ]
    }

    fn publish(self, list: &ITaskbarList3, hwnd: HWND, add: bool) -> Result<()> {
        let light =
            crate::theme::read_light_preference(w!("SystemUsesLightTheme")).unwrap_or(false);
        let width = unsafe { GetSystemMetrics(SM_CXICON) }.clamp(16, 256) as usize;
        let height = unsafe { GetSystemMetrics(SM_CYICON) }.clamp(16, 256) as usize;
        let mask = vec![0u8; width.div_ceil(16) * 2 * height];
        let mut icons = Vec::with_capacity(3);
        let mut buttons = [THUMBBUTTON::default(); 3];
        for (i, (id, glyph, tip)) in self.specs().into_iter().enumerate() {
            let pixels = glyph.pixels(width, height, light);
            // SAFETY: mask rows are WORD-aligned; pixels contain width*height BGRA quads.
            let icon = Icon(unsafe {
                CreateIcon(
                    None,
                    width as i32,
                    height as i32,
                    1,
                    32,
                    mask.as_ptr(),
                    pixels.as_ptr(),
                )?
            });
            let button = &mut buttons[i];
            button.dwMask = THB_ICON | THB_TOOLTIP | THB_FLAGS;
            button.dwFlags = if self.disabled[i] {
                THBF_DISABLED
            } else {
                THBF_ENABLED
            };
            button.iId = id;
            button.hIcon = icon.0;
            for (dest, ch) in button.szTip.iter_mut().zip(tip.encode_utf16()) {
                *dest = ch;
            }
            icons.push(icon);
        }
        unsafe {
            if add {
                list.ThumbBarAddButtons(hwnd, &buttons)
            } else {
                list.ThumbBarUpdateButtons(hwnd, &buttons)
            }
        }
    }
}

pub struct Taskbar {
    hwnd: HWND,
    signals: Rc<Signals>,
    list: Option<ITaskbarList3>,
    ready: bool,
    controls: Option<Controls>,
    progress: Option<(bool, u32, u32)>,
    retry_at: Option<Instant>,
}

impl Taskbar {
    pub fn new(raw: *mut std::ffi::c_void, ctx: &egui::Context) -> Option<Self> {
        if raw.is_null() || crate::single_instance::is_qa_env() {
            return None;
        }
        let hwnd = HWND(raw);
        let message = unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) } as usize;
        if message == 0 {
            log::warn!("Could not register TaskbarButtonCreated");
            return None;
        }
        let signals = Rc::new(Signals {
            ctx: ctx.clone(),
            created: Cell::new(false),
            restyle: Cell::new(false),
        });
        let data = Rc::into_raw(signals.clone());
        if !unsafe { SetWindowSubclass(hwnd, Some(window_proc), message, data as usize) }.as_bool()
        {
            unsafe {
                drop(Rc::from_raw(data));
            }
            log::warn!("Could not install taskbar thumbnail controls");
            return None;
        }
        Some(Self {
            hwnd,
            signals,
            list: None,
            ready: false,
            controls: None,
            progress: None,
            retry_at: None,
        })
    }

    pub fn sync(&mut self, playing: bool, pos_ms: u32, dur_ms: u32, jam: &JamSessionState) {
        // Explorer creates a new taskbar button after a tray restore or shell restart.
        if self.signals.created.replace(false) {
            self.ready = true;
            self.list = None;
            self.controls = None;
            self.progress = None;
            self.retry_at = None;
        }
        if !self.ready || self.retry_at.is_some_and(|at| Instant::now() < at) {
            return;
        }
        let controls = Controls::new(playing, jam);
        let progress = (playing, pos_ms / 1000, dur_ms);
        let restyle = self.signals.restyle.replace(false);
        if self.controls == Some(controls) && self.progress == Some(progress) && !restyle {
            return;
        }
        if let Err(err) = self.update(controls, restyle, progress, pos_ms) {
            if self.retry_at.is_none() {
                log::warn!("Taskbar update failed: {err}");
            }
            self.list = None;
            if restyle {
                self.signals.restyle.set(true);
            }
            let delay = Duration::from_secs(2);
            self.retry_at = Some(Instant::now() + delay);
            self.signals.ctx.request_repaint_after(delay);
        } else {
            self.retry_at = None;
        }
    }

    fn update(
        &mut self,
        controls: Controls,
        restyle: bool,
        progress: (bool, u32, u32),
        pos_ms: u32,
    ) -> Result<()> {
        if self.list.is_none() {
            // The UI thread has initialized COM by the first logic pass.
            let list: ITaskbarList3 =
                unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)? };
            unsafe {
                list.HrInit()?;
            }
            self.list = Some(list);
        }
        let list = self.list.as_ref().unwrap();
        if self.controls != Some(controls) || restyle {
            controls.publish(list, self.hwnd, self.controls.is_none())?;
            self.controls = Some(controls);
        }
        if self.progress != Some(progress) {
            let (playing, _, duration) = progress;
            unsafe {
                if duration == 0 {
                    list.SetProgressState(self.hwnd, TBPF_NOPROGRESS)?;
                } else {
                    list.SetProgressValue(self.hwnd, pos_ms.min(duration) as u64, duration as u64)?;
                    list.SetProgressState(
                        self.hwnd,
                        if playing { TBPF_NORMAL } else { TBPF_PAUSED },
                    )?;
                }
            }
            self.progress = Some(progress);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
        SW_SHOWMINNOACTIVE, SendMessageW, ShowWindow, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
    };

    #[test]
    fn button_order_tooltips_and_jam_locks_follow_playback() {
        let mut jam = JamSessionState::default();
        jam.disallows.pausing = true;
        jam.disallows.skipping_prev = true;
        assert_eq!(Controls::new(true, &jam).disabled, [false; 3]);
        jam.role = JamRole::Participant;
        let paused = Controls::new(false, &jam);
        let playing = Controls::new(true, &jam);
        assert_eq!(
            paused.specs(),
            [
                (PREV, Glyph::Previous, "Previous track"),
                (TOGGLE, Glyph::Play, "Play"),
                (NEXT, Glyph::Next, "Next track"),
            ]
        );
        assert_eq!(playing.specs()[1], (TOGGLE, Glyph::Pause, "Pause"));
        assert_eq!(paused.disabled, [true, false, false]);
        assert_eq!(playing.disabled, [true, true, false]);
    }

    #[test]
    fn transport_icons_are_visible_and_mirrored_at_multiple_scales() {
        for size in [32, 40, 48, 64] {
            for light in [false, true] {
                let prev = Glyph::Previous.pixels(size, size, light);
                let next = Glyph::Next.pixels(size, size, light);
                let play = Glyph::Play.pixels(size, size, light);
                let pause = Glyph::Pause.pixels(size, size, light);
                for image in [&prev, &next, &play, &pause] {
                    assert_eq!(image.len(), 4 * size * size);
                    assert_eq!(image[3], 0);
                    assert!(
                        image
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .any(|p| p[3] == 255 && p[0] == if light { 0 } else { 255 })
                    );
                }
                let center = 4 * (size / 2 * size + size / 2) + 3;
                assert_eq!(play[center], 255);
                assert_eq!(pause[center], 0);
                for (a, b) in prev.chunks_exact(4 * size).zip(next.chunks_exact(4 * size)) {
                    assert!(
                        a.as_chunks::<4>()
                            .0
                            .iter()
                            .eq(b.as_chunks::<4>().0.iter().rev())
                    );
                }
            }
        }
    }

    #[test]
    fn native_window_routes_only_thumbnail_clicks_and_releases_subclass() {
        // The default test is hidden and works on CI without Explorer.
        // Opt in on an interactive Windows desktop to exercise the shell as well.
        let desktop = std::env::var_os("SPITE_TEST_TASKBAR_DESKTOP").is_some();
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let hwnd = CreateWindowExW(
                WS_EX_APPWINDOW,
                w!("STATIC"),
                w!("spitefy controls test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                320,
                180,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let mut bar = Taskbar::new(hwnd.0, &egui::Context::default()).unwrap();
            let jam = JamSessionState::default();
            bar.sync(false, 0, 0, &jam);
            assert!(bar.list.is_none());
            if desktop {
                let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
                let deadline = Instant::now() + Duration::from_secs(6);
                while !bar.signals.created.get() && Instant::now() < deadline {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(
                    bar.signals.created.get(),
                    "Explorer did not signal TaskbarButtonCreated"
                );
                for playing in [false, true, false] {
                    bar.sync(playing, 1200, 60000, &jam);
                    assert_eq!(bar.controls, Some(Controls::new(playing, &jam)));
                    assert!(bar.retry_at.is_none());
                }
            }
            for cmd in [
                PREV,
                999 | (THBN_CLICKED << 16),
                PREV | (THBN_CLICKED << 16),
                TOGGLE | (THBN_CLICKED << 16),
                NEXT | (THBN_CLICKED << 16),
            ] {
                SendMessageW(hwnd, WM_COMMAND, Some(WPARAM(cmd as usize)), None);
            }
            assert_eq!(
                crate::views::titlebar::drain_media_actions(),
                [MediaAction::Prev, MediaAction::PlayPause, MediaAction::Next]
            );
            DestroyWindow(hwnd).unwrap();
            assert_eq!(Rc::strong_count(&bar.signals), 1);
            drop(bar);
            CoUninitialize();
        }
    }
}
