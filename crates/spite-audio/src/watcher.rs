//! Filesystem watcher for local audio folders using `notify`.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

const DEBOUNCE_MS: u64 = 1_500;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn is_audio_ext(path: &std::path::Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "flac" | "mp3" | "ogg" | "wav" | "m4a" | "aac" | "opus" | "lrc"
    )
}

fn event_affects_library(ev: &Event) -> bool {
    if matches!(ev.kind, EventKind::Access(_)) {
        return false;
    }
    let is_remove_or_rename = matches!(
        ev.kind,
        EventKind::Remove(_) | EventKind::Modify(notify::event::ModifyKind::Name(_))
    );
    ev.paths.iter().any(|p| {
        is_audio_ext(p)
            || p.is_dir()
            || (is_remove_or_rename && p.extension().is_none())
    })
}

/// Watches configured local music directories and sets a dirty flag
/// whenever audio files are created, modified, renamed, or removed.
pub struct LocalFolderWatcher {
    _watcher: Option<RecommendedWatcher>,
    dirty: Arc<AtomicBool>,
    last_event_ms: Arc<AtomicU64>,
}

impl LocalFolderWatcher {
    pub fn start(dirs: &[PathBuf]) -> Self {
        let dirty = Arc::new(AtomicBool::new(false));
        let last_event_ms = Arc::new(AtomicU64::new(0));
        let dirty_cb = Arc::clone(&dirty);
        let last_cb = Arc::clone(&last_event_ms);

        let watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            if let Ok(ev) = res
                && event_affects_library(&ev)
            {
                last_cb.store(now_ms(), Ordering::Release);
                dirty_cb.store(true, Ordering::Release);
            }
        });

        let mut watcher = match watcher {
            Ok(w) => w,
            Err(err) => {
                log::warn!("local folder watcher unavailable: {err}");
                return Self {
                    _watcher: None,
                    dirty,
                    last_event_ms,
                };
            }
        };

        for dir in dirs {
            if dir.is_dir()
                && let Err(err) = watcher.watch(dir, RecursiveMode::Recursive)
            {
                log::warn!("failed to watch local folder {}: {err}", dir.display());
            }
        }

        Self {
            _watcher: Some(watcher),
            dirty,
            last_event_ms,
        }
    }

    pub fn take_dirty(&self) -> bool {
        if !self.dirty.load(Ordering::Acquire) {
            return false;
        }
        let last = self.last_event_ms.load(Ordering::Acquire);
        if now_ms().saturating_sub(last) < DEBOUNCE_MS {
            return false;
        }
        self.dirty.swap(false, Ordering::AcqRel)
    }
}
