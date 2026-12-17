use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use spite_engine::atomic::write_bytes_atomic;
use spite_engine::types::Track;

pub const MAX_SAVED_QUEUES: usize = 10;
pub const MAX_SAVED_TRACKS_PER_QUEUE: usize = 300;

const RESUME_QUEUES_FILE: &str = "resume_queues.json";
const SKIPPED_TRACKS_FILE: &str = "skipped_tracks.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SavedQueueEntry {
    pub context: String,
    pub title: String,
    pub cover_url: String,
    pub tracks: Vec<Track>,
    pub current_index: usize,
    pub position_ms: u32,
    pub shuffle: bool,
    pub updated_at: u64,
}

pub type SkippedTracksMap = HashMap<String, HashSet<String>>;

pub fn load_resume_queues(dir: &Path) -> Vec<SavedQueueEntry> {
    std::fs::read_to_string(dir.join(RESUME_QUEUES_FILE))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_resume_queues(dir: &Path, entries: &[SavedQueueEntry]) {
    match serde_json::to_vec_pretty(entries) {
        Ok(bytes) => {
            if let Err(err) = write_bytes_atomic(&dir.join(RESUME_QUEUES_FILE), &bytes, false) {
                log::warn!("could not write {RESUME_QUEUES_FILE}: {err}");
            }
        }
        Err(err) => log::warn!("could not serialize {RESUME_QUEUES_FILE}: {err}"),
    }
}

pub fn upsert_resume_queue(entries: &mut Vec<SavedQueueEntry>, mut entry: SavedQueueEntry) {
    if entry.tracks.is_empty() {
        return;
    }

    let len = entry.tracks.len();
    let clamped_idx = entry.current_index.min(len - 1);
    if len > MAX_SAVED_TRACKS_PER_QUEUE {
        let mut start = clamped_idx.saturating_sub(50);
        let max_start = len - MAX_SAVED_TRACKS_PER_QUEUE;
        if start > max_start {
            start = max_start;
        }
        let end = (start + MAX_SAVED_TRACKS_PER_QUEUE).min(len);
        entry.tracks = entry.tracks[start..end].to_vec();
        entry.current_index = clamped_idx - start;
    } else {
        entry.current_index = clamped_idx;
    }

    if !entry.context.is_empty() {
        entries.retain(|existing| existing.context != entry.context);
    }
    entries.insert(0, entry);
    if entries.len() > MAX_SAVED_QUEUES {
        entries.truncate(MAX_SAVED_QUEUES);
    }
}

pub fn load_skipped_tracks(dir: &Path) -> SkippedTracksMap {
    std::fs::read_to_string(dir.join(SKIPPED_TRACKS_FILE))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_skipped_tracks(dir: &Path, map: &SkippedTracksMap) {
    match serde_json::to_vec_pretty(map) {
        Ok(bytes) => {
            if let Err(err) = write_bytes_atomic(&dir.join(SKIPPED_TRACKS_FILE), &bytes, false) {
                log::warn!("could not write {SKIPPED_TRACKS_FILE}: {err}");
            }
        }
        Err(err) => log::warn!("could not serialize {SKIPPED_TRACKS_FILE}: {err}"),
    }
}

pub fn filter_skipped_playlist_tracks(
    tracks: &[Track],
    clicked_index: usize,
    skipped: &HashSet<String>,
) -> (Vec<Track>, usize) {
    if skipped.is_empty() || tracks.is_empty() {
        return (tracks.to_vec(), clicked_index.min(tracks.len().saturating_sub(1)));
    }

    let mut filtered = Vec::with_capacity(tracks.len());
    let mut mapped_index = None;
    for (idx, track) in tracks.iter().enumerate() {
        let is_clicked = idx == clicked_index;
        if is_clicked || !skipped.contains(&track.uri) {
            if is_clicked {
                mapped_index = Some(filtered.len());
            }
            filtered.push(track.clone());
        }
    }

    if filtered.is_empty() {
        return (tracks.to_vec(), clicked_index.min(tracks.len().saturating_sub(1)));
    }

    (filtered, mapped_index.unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_track(i: usize) -> Track {
        Track {
            id: format!("id_{i}"),
            uri: format!("spotify:track:{i}"),
            name: format!("Track {i}"),
            duration_ms: 180_000,
            ..Track::default()
        }
    }

    #[test]
    fn upsert_resume_queue_dedups_caps_and_windows_tracks() {
        let mut entries = Vec::new();
        for i in 0..12 {
            let entry = SavedQueueEntry {
                context: format!("playlist:{i}"),
                title: format!("Playlist {i}"),
                tracks: vec![dummy_track(i)],
                current_index: 0,
                position_ms: 15_000,
                updated_at: i as u64,
                ..SavedQueueEntry::default()
            };
            upsert_resume_queue(&mut entries, entry);
        }
        assert_eq!(entries.len(), MAX_SAVED_QUEUES);
        assert_eq!(entries[0].context, "playlist:11");
        assert_eq!(entries[9].context, "playlist:2");

        // Re-inserting an existing context deduplicates and moves it to front.
        upsert_resume_queue(
            &mut entries,
            SavedQueueEntry {
                context: "playlist:5".to_owned(),
                title: "Playlist 5".to_owned(),
                tracks: (0..450).map(dummy_track).collect(),
                current_index: 200,
                position_ms: 42_000,
                updated_at: 99,
                ..SavedQueueEntry::default()
            },
        );
        assert_eq!(entries.len(), MAX_SAVED_QUEUES);
        assert_eq!(entries[0].context, "playlist:5");
        assert_eq!(entries[0].tracks.len(), MAX_SAVED_TRACKS_PER_QUEUE);
        assert_eq!(entries[0].tracks[entries[0].current_index].uri, "spotify:track:200");
        assert_eq!(
            entries.iter().filter(|e| e.context == "playlist:5").count(),
            1
        );
    }

    #[test]
    fn persistence_round_trips_queues_and_skipped_tracks() {
        let dir = std::env::temp_dir().join(format!(
            "spite-fy-persistence-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let queues = vec![SavedQueueEntry {
            context: "album:abc".to_owned(),
            title: "Test Album".to_owned(),
            cover_url: "https://example.com/art.jpg".to_owned(),
            tracks: vec![dummy_track(1), dummy_track(2)],
            current_index: 1,
            position_ms: 65_000,
            shuffle: true,
            updated_at: 1_700_000_000,
        }];
        save_resume_queues(&dir, &queues);
        let loaded_queues = load_resume_queues(&dir);
        assert_eq!(loaded_queues, queues);

        let mut skipped = SkippedTracksMap::new();
        skipped.insert(
            "pl1".to_owned(),
            HashSet::from(["spotify:track:1".to_owned(), "spotify:track:3".to_owned()]),
        );
        save_skipped_tracks(&dir, &skipped);
        let loaded_skipped = load_skipped_tracks(&dir);
        assert_eq!(loaded_skipped, skipped);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn filter_skipped_playlist_tracks_keeps_clicked_row_and_remaps_index() {
        let tracks: Vec<Track> = (0..5).map(dummy_track).collect();
        let skipped = HashSet::from(["spotify:track:1".to_owned(), "spotify:track:3".to_owned()]);

        // Clicking an unskipped track omits skipped tracks and updates index.
        let (filtered, idx) = filter_skipped_playlist_tracks(&tracks, 4, &skipped);
        let uris: Vec<&str> = filtered.iter().map(|t| t.uri.as_str()).collect();
        assert_eq!(uris, vec!["spotify:track:0", "spotify:track:2", "spotify:track:4"]);
        assert_eq!(idx, 2);

        // Clicking a skipped track keeps it so explicit click still plays it.
        let (filtered2, idx2) = filter_skipped_playlist_tracks(&tracks, 1, &skipped);
        let uris2: Vec<&str> = filtered2.iter().map(|t| t.uri.as_str()).collect();
        assert_eq!(
            uris2,
            vec![
                "spotify:track:0",
                "spotify:track:1",
                "spotify:track:2",
                "spotify:track:4"
            ]
        );
        assert_eq!(idx2, 1);
    }
}
