//! Local Listening Stats & "Wrapped" aggregations built from SQLite `play_history`.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use spite_store::HistoryRecord;

use crate::model::{TrackRef, TrackSource};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatsRange {
    Days7,
    #[default]
    Days30,
    Year,
    AllTime,
}

impl StatsRange {
    pub fn label(self) -> &'static str {
        match self {
            Self::Days7 => "Last 7 Days",
            Self::Days30 => "Last 30 Days",
            Self::Year => "Past Year",
            Self::AllTime => "All Time",
        }
    }

    pub fn since_epoch(self) -> i64 {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        match self {
            Self::Days7 => now.saturating_sub(7 * 86_400),
            Self::Days30 => now.saturating_sub(30 * 86_400),
            Self::Year => now.saturating_sub(365 * 86_400),
            Self::AllTime => 0,
        }
    }

    pub fn from_arg(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "7d" | "week" => Self::Days7,
            "30d" | "month" => Self::Days30,
            "year" | "365d" | "1y" => Self::Year,
            _ => Self::AllTime,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListeningStats {
    pub total_plays: u64,
    pub total_ms: u64,
    pub unique_tracks: usize,
    pub unique_artists: usize,
    pub local_plays: u64,
    pub spotify_plays: u64,
    pub top_tracks: Vec<(TrackRef, u64)>,
    pub top_artists: Vec<(String, u64)>,
    pub top_albums: Vec<(String, u64)>,
    pub hourly_counts: [u32; 24],
    /// Mon=0..Sun=6 by UTC hour 0..23.
    #[serde(default)]
    pub weekday_hour_counts: [[u32; 24]; 7],
}

pub fn compute_listening_stats(records: &[HistoryRecord], top_limit: usize) -> ListeningStats {
    let mut totals = StatsAccumulator::default();
    totals.add(records);
    totals.finish(top_limit)
}

#[derive(Default)]
pub(crate) struct StatsAccumulator {
    stats: ListeningStats,
    utc_offset_secs: i64,
    track_counts: HashMap<String, (TrackRef, u64)>,
    artist_counts: HashMap<String, u64>,
    album_counts: HashMap<(String, String), (String, u64)>,
}

impl StatsAccumulator {
    pub(crate) fn with_utc_offset(utc_offset_secs: i64) -> Self {
        Self {
            utc_offset_secs,
            ..Self::default()
        }
    }

    pub(crate) fn add(&mut self, records: &[HistoryRecord]) {
        let Self {
            stats,
            utc_offset_secs,
            track_counts,
            artist_counts,
            album_counts,
        } = self;
        for rec in records {
            let Ok(track) = serde_json::from_str::<TrackRef>(&rec.track_json) else {
                continue;
            };
            stats.total_plays += 1;
            stats.total_ms += rec.listened_ms.unwrap_or(u64::from(track.duration_ms));
            match track.source {
                TrackSource::Local(_) => stats.local_plays += 1,
                TrackSource::Spotify => stats.spotify_plays += 1,
            }
            let local_ts = rec.played_at.saturating_add(*utc_offset_secs);
            let hour = ((local_ts.rem_euclid(86_400)) / 3600) as usize;
            // 1970-01-01 was Thursday (index 3 in Mon=0..Sun=6).
            let weekday = ((local_ts.div_euclid(86_400) + 3).rem_euclid(7)) as usize;
            if hour < 24 {
                stats.hourly_counts[hour] = stats.hourly_counts[hour].saturating_add(1);
                if weekday < 7 {
                    stats.weekday_hour_counts[weekday][hour] =
                        stats.weekday_hour_counts[weekday][hour].saturating_add(1);
                }
            }

            if !track.uri.is_empty() {
                track_counts
                    .entry(track.uri.clone())
                    .and_modify(|e| e.1 += 1)
                    .or_insert_with(|| (track.clone(), 1));
            }
            for art in &track.artists {
                let trimmed = art.trim();
                if !trimmed.is_empty() {
                    *artist_counts.entry(trimmed.to_owned()).or_insert(0) += 1;
                }
            }
            let album_name = track.album_name.trim();
            if !album_name.is_empty() {
                let primary_artist = track
                    .artists
                    .first()
                    .map(|a| a.trim().to_lowercase())
                    .unwrap_or_default();
                let key = if !track.album_id.is_empty() {
                    (track.album_id.clone(), String::new())
                } else {
                    (album_name.to_lowercase(), primary_artist)
                };
                album_counts
                    .entry(key)
                    .and_modify(|e| e.1 += 1)
                    .or_insert_with(|| (album_name.to_owned(), 1));
            }
        }
    }

    pub(crate) fn finish(self, top_limit: usize) -> ListeningStats {
        let Self {
            mut stats,
            utc_offset_secs: _,
            track_counts,
            artist_counts,
            album_counts,
        } = self;
        stats.unique_tracks = track_counts.len();
        stats.unique_artists = artist_counts.len();

        let mut tracks_vec: Vec<(TrackRef, u64)> = track_counts.into_values().collect();
        tracks_vec.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(&b.0.name)));
        tracks_vec.truncate(top_limit);
        stats.top_tracks = tracks_vec;

        let mut artists_vec: Vec<(String, u64)> = artist_counts.into_iter().collect();
        artists_vec.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        artists_vec.truncate(top_limit);
        stats.top_artists = artists_vec;

        let mut albums_vec: Vec<(String, u64)> = album_counts.into_values().collect();
        albums_vec.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        albums_vec.truncate(top_limit);
        stats.top_albums = albums_vec;

        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_top_tracks_artists_and_hourly_distribution() {
        let t1 = TrackRef {
            id: "1".into(),
            uri: "spotify:track:1".into(),
            name: "Midnight".into(),
            artists: vec!["Synth Artist".into()],
            album_name: "Neon".into(),
            duration_ms: 180_000,
            source: TrackSource::Spotify,
            ..TrackRef::default()
        };
        let t2 = TrackRef {
            id: "2".into(),
            uri: "local:file:C:/a.flac".into(),
            name: "Dawn".into(),
            artists: vec!["Local Artist".into()],
            album_name: "Morning".into(),
            duration_ms: 200_000,
            source: TrackSource::Local(std::path::PathBuf::from("C:/a.flac")),
            ..TrackRef::default()
        };
        let recs = vec![
            HistoryRecord {
                id: 1,
                uri: t1.uri.clone(),
                track_json: serde_json::to_string(&t1).unwrap(),
                context_uri: None,
                listened_ms: Some(2500),
                played_at: 3600 * 14,
            },
            HistoryRecord {
                id: 2,
                uri: t1.uri.clone(),
                track_json: serde_json::to_string(&t1).unwrap(),
                context_uri: None,
                listened_ms: Some(2500),
                played_at: 3600 * 14 + 300,
            },
            HistoryRecord {
                id: 3,
                uri: t2.uri.clone(),
                track_json: serde_json::to_string(&t2).unwrap(),
                context_uri: None,
                listened_ms: Some(2500),
                played_at: 3600 * 22,
            },
        ];

        let stats = compute_listening_stats(&recs, 5);
        assert_eq!(stats.total_plays, 3);
        assert_eq!(stats.total_ms, 7500);
        assert_eq!(stats.spotify_plays, 2);
        assert_eq!(stats.local_plays, 1);
        assert_eq!(stats.unique_tracks, 2);
        assert_eq!(stats.top_tracks[0].0.name, "Midnight");
        assert_eq!(stats.top_tracks[0].1, 2);
        assert_eq!(stats.hourly_counts[14], 2);
        assert_eq!(stats.hourly_counts[22], 1);
        // Day 0 (1970-01-01) is Thursday = index 3.
        assert_eq!(stats.weekday_hour_counts[3][14], 2);
        assert_eq!(stats.weekday_hour_counts[3][22], 1);
    }
}
