//! Filesystem watcher for local audio folders using `notify`.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

/// Watches configured local music directories and sets a dirty flag / invokes
/// a callback whenever audio files are created, modified, renamed, or removed.
pub struct LocalFolderWatcher {
    _watcher: Option<RecommendedWatcher>,
    dirty: Arc<AtomicBool>,
}

impl LocalFolderWatcher {
    pub fn start(dirs: &[PathBuf]) -> Self {
        let dirty = Arc::new(AtomicBool::new(false));
        let dirty_cb = Arc::clone(&dirty);

        let watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            if let Ok(ev) = res
                && !ev.paths.is_empty()
            {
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
        }
    }

    pub fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::AcqRel)
    }
}
