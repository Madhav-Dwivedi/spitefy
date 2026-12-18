//! Atomic disk cache for fetched lyrics and per-track timing offsets.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::Lyrics;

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

fn offsets_file(base_dir: &Path) -> PathBuf {
    lyrics_dir(base_dir).join("offsets.json")
}

fn write_atomic(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, bytes).is_err() {
        return;
    }
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(path);
        if std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

pub fn load_cached(base_dir: &Path, track_key: &str) -> Option<Lyrics> {
    let raw = std::fs::read_to_string(cache_file(base_dir, track_key)).ok()?;
    let mut lyrics: Lyrics = serde_json::from_str(&raw).ok()?;
    lyrics.offset_ms = load_offset(base_dir, track_key);
    Some(lyrics)
}

pub fn save_cached(base_dir: &Path, track_key: &str, lyrics: &Lyrics) {
    if let Ok(json) = serde_json::to_string(lyrics) {
        write_atomic(&cache_file(base_dir, track_key), json.as_bytes());
    }
}

pub fn load_all_offsets(base_dir: &Path) -> HashMap<String, i32> {
    std::fs::read_to_string(offsets_file(base_dir))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn load_offset(base_dir: &Path, track_key: &str) -> i32 {
    load_all_offsets(base_dir).get(track_key).copied().unwrap_or(0)
}

pub fn save_offset(base_dir: &Path, track_key: &str, offset_ms: i32) {
    let mut offsets = load_all_offsets(base_dir);
    if offset_ms == 0 {
        offsets.remove(track_key);
    } else {
        offsets.insert(track_key.to_owned(), offset_ms);
    }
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
            }],
            offset_ms: 0,
        };
        save_cached(&dir, "spotify:track:123", &sample);
        save_offset(&dir, "spotify:track:123", -250);
        let loaded = load_cached(&dir, "spotify:track:123").unwrap();
        assert_eq!(loaded.lines[0].text, "Test line");
        assert_eq!(loaded.offset_ms, -250);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
