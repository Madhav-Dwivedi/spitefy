//! Windows Taskbar Thumbnail Toolbar (`ITaskbarList3`: Prev / Play-Pause / Next)
//! and taskbar progress indicator.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskbarAction {
    Prev,
    PlayPause,
    Next,
}

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use parking_lot::Mutex;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::{
        ITaskbarList3, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, THB_FLAGS, THB_TOOLTIP,
        THBF_ENABLED, THBN_CLICKED, THUMBBUTTON, TaskbarList,
    };
    use windows::Win32::UI::WindowsAndMessaging::WM_COMMAND;

    use super::TaskbarAction;
    use crate::single_instance::is_qa_env;

    const BTN_PREV: u32 = 42001;
    const BTN_PLAY_PAUSE: u32 = 42002;
    const BTN_NEXT: u32 = 42003;

    static TASKBAR_HWND: AtomicUsize = AtomicUsize::new(0);
    static TASKBAR_READY: AtomicBool = AtomicBool::new(false);
    static ACTIONS: Mutex<Vec<TaskbarAction>> = Mutex::new(Vec::new());
    static EGUI_CTX: Mutex<Option<egui::Context>> = Mutex::new(None);
    static LAST_PROGRESS: Mutex<(bool, u32, u32)> = Mutex::new((false, 0, 0));

    fn fill_tip(buf: &mut [u16; 260], tip: &str) {
        buf.fill(0);
        for (dst, ch) in buf.iter_mut().take(259).zip(tip.encode_utf16()) {
            *dst = ch;
        }
    }

    pub fn set_egui_ctx(ctx: &egui::Context) {
        *EGUI_CTX.lock() = Some(ctx.clone());
    }

    pub fn init(raw_hwnd: *mut std::ffi::c_void) {
        if is_qa_env() || raw_hwnd.is_null() {
            return;
        }
        let hwnd = HWND(raw_hwnd as *mut _);
        TASKBAR_HWND.store(raw_hwnd as usize, Ordering::Relaxed);

        let Ok(list) = (unsafe {
            CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER)
        }) else {
            log::debug!("ITaskbarList3 unavailable");
            return;
        };
        if unsafe { list.HrInit() }.is_err() {
            return;
        }

        let mut btns = [
            THUMBBUTTON {
                dwMask: THB_FLAGS | THB_TOOLTIP,
                iId: BTN_PREV,
                dwFlags: THBF_ENABLED,
                ..Default::default()
            },
            THUMBBUTTON {
                dwMask: THB_FLAGS | THB_TOOLTIP,
                iId: BTN_PLAY_PAUSE,
                dwFlags: THBF_ENABLED,
                ..Default::default()
            },
            THUMBBUTTON {
                dwMask: THB_FLAGS | THB_TOOLTIP,
                iId: BTN_NEXT,
                dwFlags: THBF_ENABLED,
                ..Default::default()
            },
        ];
        fill_tip(&mut btns[0].szTip, "Previous Track");
        fill_tip(&mut btns[1].szTip, "Play / Pause");
        fill_tip(&mut btns[2].szTip, "Next Track");

        if unsafe { list.ThumbBarAddButtons(hwnd, &btns) }.is_ok() {
            TASKBAR_READY.store(true, Ordering::Release);
        }
    }

    pub fn update_progress(is_playing: bool, pos_ms: u32, dur_ms: u32) {
        if !TASKBAR_READY.load(Ordering::Acquire) {
            return;
        }
        let bucket_pos = pos_ms / 1000;
        let bucket_dur = dur_ms / 1000;
        {
            let mut last = LAST_PROGRESS.lock();
            if *last == (is_playing, bucket_pos, bucket_dur) {
                return;
            }
            *last = (is_playing, bucket_pos, bucket_dur);
        }
        let raw = TASKBAR_HWND.load(Ordering::Relaxed);
        if raw == 0 {
            return;
        }
        let hwnd = HWND(raw as *mut _);
        let Ok(list) = (unsafe {
            CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER)
        }) else {
            return;
        };
        unsafe {
            let _ = list.HrInit();
            if dur_ms == 0 {
                let _ = list.SetProgressState(hwnd, TBPF_NOPROGRESS);
            } else {
                let _ =
                    list.SetProgressState(hwnd, if is_playing { TBPF_NORMAL } else { TBPF_PAUSED });
                let _ = list.SetProgressValue(hwnd, u64::from(pos_ms), u64::from(dur_ms));
            }
        }
    }

    pub fn handle_window_message(
        _hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        if msg != WM_COMMAND {
            return None;
        }
        let hi = ((wparam.0 >> 16) & 0xFFFF) as u32;
        if hi != THBN_CLICKED {
            return None;
        }
        let lo = (wparam.0 & 0xFFFF) as u32;
        let act = match lo {
            BTN_PREV => TaskbarAction::Prev,
            BTN_PLAY_PAUSE => TaskbarAction::PlayPause,
            BTN_NEXT => TaskbarAction::Next,
            _ => return None,
        };
        ACTIONS.lock().push(act);
        if let Some(ctx) = EGUI_CTX.lock().as_ref() {
            ctx.request_repaint();
        }
        Some(LRESULT(0))
    }

    pub fn drain_actions() -> Vec<TaskbarAction> {
        std::mem::take(&mut *ACTIONS.lock())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::TaskbarAction;
    pub fn set_egui_ctx(_ctx: &egui::Context) {}
    pub fn init(_raw_hwnd: *mut std::ffi::c_void) {}
    pub fn update_progress(_is_playing: bool, _pos_ms: u32, _dur_ms: u32) {}
    pub fn drain_actions() -> Vec<TaskbarAction> {
        Vec::new()
    }
}

#[cfg(windows)]
pub use imp::handle_window_message;
pub use imp::{drain_actions, init, set_egui_ctx, update_progress};
