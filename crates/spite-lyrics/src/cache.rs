//! Atomic disk cache for fetched lyrics and per-track timing offsets.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::Lyrics;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
static OFFSET_LOCK: Mutex<()> = Mutex::new(());

fn lyrics_dir(base_dir: &Path) -> PathBuf {
    base_dir.join("lyrics")
}

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn cache_file(base_dir: &Path, track_key: &str) -> PathBuf {
    lyrics_dir(base_dir).join(format!("{}.json", sha256_hex(track_key)))
}

pub fn offsets_file_name() -> &'static str {
    "lyrics_offsets.json"
}

fn offsets_file(base_dir: &Path) -> PathBuf {
    let preferred = base_dir.join(offsets_file_name());
    if preferred.is_file() {
        return preferred;
    }
    let legacy = lyrics_dir(base_dir).join("offsets.json");
    if legacy.is_file() {
        return legacy;
    }
    preferred
}

/// Migrates any legacy `cache_dir/lyrics/offsets.json` into `data_dir/lyrics_offsets.json`
/// so clearing `cache_dir/lyrics` never destroys user timing offsets.
pub fn migrate_offsets_if_needed(cache_base_dir: &Path, data_base_dir: &Path) {
    let target = data_base_dir.join(offsets_file_name());
    if target.is_file() {
        return;
    }
    let legacy = lyrics_dir(cache_base_dir).join("offsets.json");
    if legacy.is_file()
        && let Ok(bytes) = std::fs::read(&legacy)
    {
        write_atomic(&target, &bytes);
    }
}

/// Clears cached lyrics JSON files inside `base_dir/lyrics` while preserving
/// any legacy `offsets.json` if it lives in the same directory.
pub fn clear_cached_lyrics(base_dir: &Path) {
    let dir = lyrics_dir(base_dir);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.file_name().and_then(|n| n.to_str()) == Some("offsets.json") {
            continue;
        }
        if path.is_file() {
            let _ = std::fs::remove_file(&path);
        } else if path.is_dir() {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}.{seq}.tmp", std::process::id()));
    let write_ok = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if write_ok.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }

    for attempt in 0..5_u32 {
        if std::fs::rename(&tmp, path).is_ok() {
            return;
        }
        if attempt < 4 {
            std::thread::sleep(Duration::from_millis(10 * u64::from(attempt + 1)));
        }
    }
    let _ = std::fs::remove_file(&tmp);
}

pub fn load_cached(base_dir: &Path, track_key: &str) -> Option<Lyrics> {
    let raw = std::fs::read_to_string(cache_file(base_dir, track_key)).ok()?;
    let mut lyrics: Lyrics = serde_json::from_str(&raw).ok()?;
    if let Some(override_ms) = load_offset_override(base_dir, track_key) {
        lyrics.offset_ms = override_ms;
    }
    Some(lyrics)
}

pub fn save_cached(base_dir: &Path, track_key: &str, lyrics: &Lyrics) {
    if let Ok(json) = serde_json::to_string(lyrics) {
        write_atomic(&cache_file(base_dir, track_key), json.as_bytes());
    }
}

fn read_offsets_file(base_dir: &Path) -> HashMap<String, i32> {
    std::fs::read_to_string(offsets_file(base_dir))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn load_all_offsets(base_dir: &Path) -> HashMap<String, i32> {
    let _guard = OFFSET_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read_offsets_file(base_dir)
}

pub fn load_offset_override(base_dir: &Path, track_key: &str) -> Option<i32> {
    let _guard = OFFSET_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read_offsets_file(base_dir).get(track_key).copied()
}

pub fn load_offset(base_dir: &Path, track_key: &str) -> i32 {
    load_offset_override(base_dir, track_key).unwrap_or(0)
}

pub fn save_offset(base_dir: &Path, track_key: &str, offset_ms: i32) {
    let _guard = OFFSET_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut offsets = read_offsets_file(base_dir);
    offsets.insert(track_key.to_owned(), offset_ms);
    if let Ok(json) = serde_json::to_string_pretty(&offsets) {
        write_atomic(&offsets_file(base_dir), json.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LyricLine, LyricsProvider, SyncKind};

    #[test]
    fn roundtrips_cached_lyrics_and_per_track_offset() {
        let dir = std::env::temp_dir().join(format!("spite_lyrics_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sample = Lyrics {
            provider: LyricsProvider::Lrclib,
            sync_kind: SyncKind::Line,
            lines: vec![LyricLine {
                start_ms: 1000,
                end_ms: 4000,
                text: "Test line".to_owned(),
                words: Vec::new(),
                agent: None,
                romanized: None,
                translation: None,
            }],
            offset_ms: 350,
        };
        save_cached(&dir, "spotify:track:123", &sample);
        // Preserves embedded LRC offset when user hasn't set an override.
        assert_eq!(load_offset_override(&dir, "spotify:track:123"), None);
        let initial = load_cached(&dir, "spotify:track:123").unwrap();
        assert_eq!(initial.offset_ms, 350);

        save_offset(&dir, "spotify:track:123", -250);
        let loaded = load_cached(&dir, "spotify:track:123").unwrap();
        assert_eq!(loaded.lines[0].text, "Test line");
        assert_eq!(loaded.offset_ms, -250);

        save_offset(&dir, "spotify:track:123", 0);
        assert_eq!(load_offset_override(&dir, "spotify:track:123"), Some(0));
        let zeroed = load_cached(&dir, "spotify:track:123").unwrap();
        assert_eq!(zeroed.offset_ms, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
