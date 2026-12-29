//! Pure-Rust importer for Spotify Extended Streaming History (`.json` / `.zip` / directory).
//!
//! Imports valid music streams (`>= 30s`) into SQLite `play_history` (deduped on
//! `(uri, played_at)`) and routes early skips (`< 30s`) into `track_feedback.skip_count`.
//! Because active mixes use `RecencyWindow` + dormancy gating, importing multi-year
//! archives enriches All-Time Stats and Repeat Rewind without pulling dormant tracks
//! back into Daylist, Daily Mixes, or Autoplay.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::Path;

use serde::{Deserialize, Serialize};
use spite_store::Store;

use crate::model::{TrackRef, TrackSource};

const MIN_VALID_PLAY_MS: u64 = 30_000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryImportSummary {
    pub files_processed: usize,
    pub imported_plays: usize,
    pub duplicates_skipped: usize,
    pub skips_recorded: usize,
    pub non_music_skipped: usize,
    pub earliest_epoch: Option<i64>,
    pub latest_epoch: Option<i64>,
}

/// Parses Spotify ISO-8601 timestamps (`YYYY-MM-DDTHH:MM:SSZ` or `YYYY-MM-DD HH:MM[:SS]`)
/// into UTC Unix epoch seconds.
pub fn parse_spotify_timestamp_epoch(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 16 {
        return None;
    }
    let b = s.as_bytes();
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: i64 = s.get(5..7)?.parse().ok()?;
    let day: i64 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let minute: i64 = s.get(14..16)?.parse().ok()?;
    let second: i64 = if s.len() >= 19 && b.get(16) == Some(&b':') {
        s.get(17..19)?.parse().ok()?
    } else {
        0
    };
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    let days = spite_store::days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second.min(59))
}

fn is_video_history_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("streaming_history_video") || lower.contains("video_history")
}

#[derive(Default)]
struct FeedbackDelta {
    completed: u32,
    skips: u32,
    last_played: i64,
    last_skipped: i64,
}

/// Imports Spotify Extended Streaming History (or Standard Account Data) from a `.json`
/// file, a `.zip` archive, or a directory containing `.json` files.
pub fn import_spotify_history(store: &Store, path: &Path) -> Result<HistoryImportSummary, String> {
    if !path.exists() {
        return Err(format!("path does not exist: {}", path.display()));
    }
    let mut summary = HistoryImportSummary::default();
    let mut history_rows: Vec<(String, String, Option<String>, i64)> = Vec::new();
    let mut skip_events: HashMap<String, Vec<i64>> = HashMap::new();

    if path.is_dir() {
        let entries = std::fs::read_dir(path)
            .map_err(|e| format!("failed reading directory {}: {e}", path.display()))?;
        let mut files: Vec<_> = entries
            .filter_map(|e| e.ok().map(|ent| ent.path()))
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            })
            .collect();
        files.sort();
        for file in files {
            let fname = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if is_video_history_filename(fname) {
                continue;
            }
            let meta_len = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
            if meta_len > 64 * 1024 * 1024 {
                return Err(format!(
                    "history file {} exceeds 64 MB limit",
                    file.display()
                ));
            }
            let raw = std::fs::read_to_string(&file)
                .map_err(|e| format!("failed reading {}: {e}", file.display()))?;
            ingest_json_array(&raw, &mut summary, &mut history_rows, &mut skip_events);
        }
    } else if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        let file = std::fs::File::open(path)
            .map_err(|e| format!("failed opening zip {}: {e}", path.display()))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| format!("invalid zip archive {}: {e}", path.display()))?;
        const MAX_ZIP_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
        const MAX_ZIP_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
        let mut total_extracted: u64 = 0;
        for idx in 0..archive.len() {
            let entry = archive
                .by_index(idx)
                .map_err(|e| format!("failed reading zip entry {idx}: {e}"))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_owned();
            if !name.to_ascii_lowercase().ends_with(".json") || is_video_history_filename(&name) {
                continue;
            }
            let mut raw = String::new();
            let mut capped = entry.take(MAX_ZIP_ENTRY_BYTES + 1);
            if capped.read_to_string(&mut raw).is_ok() {
                if raw.len() as u64 > MAX_ZIP_ENTRY_BYTES {
                    return Err(format!("zip entry '{name}' exceeds 64 MB safety limit"));
                }
                total_extracted = total_extracted.saturating_add(raw.len() as u64);
                if total_extracted > MAX_ZIP_TOTAL_BYTES {
                    return Err("zip archive exceeds 256 MB total decompressed limit".to_owned());
                }
                ingest_json_array(&raw, &mut summary, &mut history_rows, &mut skip_events);
            }
        }
    } else {
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !is_video_history_filename(fname) {
            let raw = std::fs::read_to_string(path)
                .map_err(|e| format!("failed reading {}: {e}", path.display()))?;
            ingest_json_array(&raw, &mut summary, &mut history_rows, &mut skip_events);
        }
    }

    let mut feedback_deltas: HashMap<String, FeedbackDelta> = HashMap::new();
    if !history_rows.is_empty() {
        let (newly_inserted, dupes) = store
            .insert_history_batch_returning_new(&history_rows)
            .map_err(|e| format!("SQLite history import failed: {e}"))?;
        summary.imported_plays = newly_inserted.len();
        summary.duplicates_skipped = dupes;
        for (uri, played_at) in newly_inserted {
            let delta = feedback_deltas.entry(uri).or_default();
            delta.completed = delta.completed.saturating_add(1);
            delta.last_played = delta.last_played.max(played_at);
        }
    }

    let existing_fb = store.list_track_feedback().unwrap_or_default();
    for (uri, mut timestamps) in skip_events {
        timestamps.sort_unstable();
        timestamps.dedup();
        let prev_last_skip = existing_fb.get(&uri).map_or(0, |f| f.last_skipped_at);
        let new_skips: Vec<i64> = timestamps
            .into_iter()
            .filter(|&ts| ts > prev_last_skip)
            .collect();
        if !new_skips.is_empty() {
            let delta = feedback_deltas.entry(uri).or_default();
            delta.skips = delta.skips.saturating_add(new_skips.len() as u32);
            if let Some(&max_ts) = new_skips.last() {
                delta.last_skipped = delta.last_skipped.max(max_ts);
            }
        }
    }

    for (uri, delta) in feedback_deltas {
        let _ = store.upsert_track_feedback_counts(
            &uri,
            delta.completed,
            delta.skips,
            delta.last_played,
            delta.last_skipped,
        );
    }

    Ok(summary)
}

fn ingest_json_array(
    raw: &str,
    summary: &mut HistoryImportSummary,
    history_rows: &mut Vec<(String, String, Option<String>, i64)>,
    skip_events: &mut HashMap<String, Vec<i64>>,
) {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return;
    };
    summary.files_processed += 1;

    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let track_name = obj
            .get("master_metadata_track_name")
            .or_else(|| obj.get("trackName"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let artist_name = obj
            .get("master_metadata_album_artist_name")
            .or_else(|| obj.get("artistName"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let (Some(track_name), Some(artist_name)) = (track_name, artist_name) else {
            summary.non_music_skipped += 1;
            continue;
        };

        let raw_uri = obj
            .get("spotify_track_uri")
            .or_else(|| obj.get("spotifyTrackUri"))
            .and_then(|v| v.as_str())
            .map(str::trim);
        if let Some(u) = raw_uri
            && (u.starts_with("spotify:episode:") || u.starts_with("spotify:show:"))
        {
            summary.non_music_skipped += 1;
            continue;
        }

        let uri = match raw_uri {
            Some(u) if u.starts_with("spotify:track:") => u.to_owned(),
            _ => format!(
                "spotify:imported:{}:{}",
                artist_name.to_lowercase(),
                track_name.to_lowercase()
            ),
        };
        let id = uri
            .strip_prefix("spotify:track:")
            .unwrap_or("")
            .to_owned();

        let ts_raw = obj
            .get("ts")
            .or_else(|| obj.get("endTime"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let Some(played_at) = parse_spotify_timestamp_epoch(ts_raw) else {
            summary.non_music_skipped += 1;
            continue;
        };

        let ms_played = obj
            .get("ms_played")
            .or_else(|| obj.get("msPlayed"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        let album_name = obj
            .get("master_metadata_album_album_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_owned();

        if ms_played < MIN_VALID_PLAY_MS {
            summary.skips_recorded += 1;
            skip_events.entry(uri).or_default().push(played_at);
            continue;
        }

        summary.earliest_epoch = Some(
            summary
                .earliest_epoch
                .map_or(played_at, |e| e.min(played_at)),
        );
        summary.latest_epoch = Some(summary.latest_epoch.map_or(played_at, |l| l.max(played_at)));

        let track_ref = TrackRef {
            uri: uri.clone(),
            id,
            name: track_name.to_owned(),
            artists: vec![artist_name.to_owned()],
            album_name,
            duration_ms: ms_played.min(u64::from(u32::MAX)) as u32,
            source: TrackSource::Spotify,
            ..TrackRef::default()
        };
        if let Ok(json) = serde_json::to_string(&track_ref) {
            history_rows.push((uri, json, None, played_at));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    #[test]
    fn parses_iso_and_standard_spotify_timestamps() {
        assert_eq!(
            parse_spotify_timestamp_epoch("2024-01-01T00:00:00Z"),
            Some(1_704_067_200)
        );
        assert_eq!(
            parse_spotify_timestamp_epoch("2024-01-01 00:00"),
            Some(1_704_067_200)
        );
        assert!(parse_spotify_timestamp_epoch("not-a-date").is_none());
    }

    #[test]
    fn imports_json_and_zip_routes_skips_and_deduplicates() {
        let store = Store::open_in_memory().unwrap();
        let dir = std::env::temp_dir().join(format!("spite_hist_imp_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let sample_json = serde_json::json!([
            {
                "ts": "2024-06-15T18:30:00Z",
                "ms_played": 210000,
                "master_metadata_track_name": "Starboy",
                "master_metadata_album_artist_name": "The Weeknd",
                "master_metadata_album_album_name": "Starboy",
                "spotify_track_uri": "spotify:track:7MXVkk9YMctZqd1Srtv4MB"
            },
            {
                "ts": "2024-06-15T18:31:00Z",
                "ms_played": 8000,
                "master_metadata_track_name": "Skipped Song",
                "master_metadata_album_artist_name": "Artist B",
                "spotify_track_uri": "spotify:track:4uLU6hMCjMI75M1A2tKUQC"
            },
            {
                "ts": "2024-06-15T19:00:00Z",
                "ms_played": 300000,
                "master_metadata_track_name": null,
                "spotify_episode_uri": "spotify:episode:123"
            }
        ])
        .to_string();

        let zip_path = dir.join("my_spotify_data.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("Spotify Extended Streaming History/Streaming_History_Audio_2024.json", opts)
                .unwrap();
            zip.write_all(sample_json.as_bytes()).unwrap();
            zip.start_file("Spotify Extended Streaming History/Streaming_History_Video_2024.json", opts)
                .unwrap();
            zip.write_all(sample_json.as_bytes()).unwrap();
            zip.finish().unwrap();
        }

        let first = import_spotify_history(&store, &zip_path).unwrap();
        assert_eq!(first.files_processed, 1);
        assert_eq!(first.imported_plays, 1);
        assert_eq!(first.duplicates_skipped, 0);
        assert_eq!(first.skips_recorded, 1);
        assert_eq!(first.non_music_skipped, 1);

        // Re-importing the same archive is idempotent for both play_history and track_feedback.
        let second = import_spotify_history(&store, &zip_path).unwrap();
        assert_eq!(second.imported_plays, 0);
        assert_eq!(second.duplicates_skipped, 1);

        let fb = store.list_track_feedback().unwrap();
        assert_eq!(fb["spotify:track:7MXVkk9YMctZqd1Srtv4MB"].completed_plays, 1);
        assert_eq!(fb["spotify:track:4uLU6hMCjMI75M1A2tKUQC"].skip_count, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
