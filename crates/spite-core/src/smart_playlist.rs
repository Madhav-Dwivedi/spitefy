//! Rule-based Smart Playlists, playlist duplicate detection, and CSV/M3U8/XSPF export.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::model::{TrackRef, TrackSource};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchMode {
    #[default]
    All,
    Any,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SmartRule {
    IsLocal { value: bool },
    ArtistContains { needle: String },
    TitleContains { needle: String },
    AlbumContains { needle: String },
    MinDurationMs { ms: u32 },
    MaxDurationMs { ms: u32 },
    MinPlayCount { count: u64 },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartPlaylistSpec {
    pub id: String,
    pub name: String,
    pub match_mode: MatchMode,
    pub rules: Vec<SmartRule>,
    pub limit: Option<usize>,
}

impl SmartRule {
    pub fn matches(&self, track: &TrackRef, play_count: u64) -> bool {
        match self {
            Self::IsLocal { value } => matches!(track.source, TrackSource::Local(_)) == *value,
            Self::ArtistContains { needle } => {
                let n = needle.trim().to_lowercase();
                !n.is_empty() && track.artist_line().to_lowercase().contains(&n)
            }
            Self::TitleContains { needle } => {
                let n = needle.trim().to_lowercase();
                !n.is_empty() && track.name.to_lowercase().contains(&n)
            }
            Self::AlbumContains { needle } => {
                let n = needle.trim().to_lowercase();
                !n.is_empty() && track.album_name.to_lowercase().contains(&n)
            }
            Self::MinDurationMs { ms } => track.duration_ms >= *ms,
            Self::MaxDurationMs { ms } => track.duration_ms > 0 && track.duration_ms <= *ms,
            Self::MinPlayCount { count } => play_count >= *count,
        }
    }
}

pub fn evaluate_smart_playlist(
    spec: &SmartPlaylistSpec,
    candidates: &[TrackRef],
    play_counts: &HashMap<String, u64>,
) -> Vec<TrackRef> {
    if spec.limit == Some(0) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for tr in candidates {
        if tr.uri.is_empty() || !seen.insert(tr.uri.clone()) {
            continue;
        }
        let pc = play_counts.get(&tr.uri).copied().unwrap_or(0);
        let matched = if spec.rules.is_empty() {
            true
        } else {
            match spec.match_mode {
                MatchMode::All => spec.rules.iter().all(|r| r.matches(tr, pc)),
                MatchMode::Any => spec.rules.iter().any(|r| r.matches(tr, pc)),
            }
        };
        if matched {
            out.push(tr.clone());
            if spec.limit.is_some_and(|lim| out.len() >= lim) {
                break;
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateHit {
    pub index: usize,
    pub original_index: usize,
    pub uri: String,
    pub exact_uri: bool,
}

/// Finds exact-URI and fuzzy `(normalized title, primary artist, ±3s duration)` duplicates.
pub fn find_playlist_duplicates(tracks: &[TrackRef]) -> Vec<DuplicateHit> {
    let mut seen_uris: HashMap<String, usize> = HashMap::new();
    let mut seen_fuzzy: HashMap<(String, String), Vec<(usize, u32)>> = HashMap::new();
    let mut hits = Vec::new();

    for (idx, tr) in tracks.iter().enumerate() {
        if !tr.uri.is_empty()
            && let Some(&orig) = seen_uris.get(&tr.uri)
        {
            hits.push(DuplicateHit {
                index: idx,
                original_index: orig,
                uri: tr.uri.clone(),
                exact_uri: true,
            });
            continue;
        }
        if !tr.uri.is_empty() {
            seen_uris.insert(tr.uri.clone(), idx);
        }

        let norm_title = normalize_key(&tr.name);
        let norm_artist = tr
            .artists
            .first()
            .map(|a| normalize_key(a))
            .unwrap_or_default();
        if norm_title.is_empty() || norm_artist.is_empty() {
            continue;
        }
        let key = (norm_title, norm_artist);
        let entry = seen_fuzzy.entry(key).or_default();
        if let Some(&(orig, _)) = entry
            .iter()
            .find(|&&(_, dur)| dur.abs_diff(tr.duration_ms) <= 3_000)
        {
            hits.push(DuplicateHit {
                index: idx,
                original_index: orig,
                uri: tr.uri.clone(),
                exact_uri: false,
            });
        } else {
            entry.push((idx, tr.duration_ms));
        }
    }
    hits
}

fn normalize_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn export_playlist_csv(tracks: &[TrackRef]) -> String {
    let mut out = String::from("title,artists,album,duration_ms,uri\n");
    for tr in tracks {
        out.push_str(&format!(
            "{},{},{},{},{}\n",
            csv_escape(&tr.name),
            csv_escape(&tr.artist_line()),
            csv_escape(&tr.album_name),
            tr.duration_ms,
            csv_escape(&tr.uri),
        ));
    }
    out
}

fn sanitize_m3u_field(raw: &str) -> String {
    raw.replace(['\r', '\n'], " ")
}

pub fn export_playlist_m3u8(name: &str, tracks: &[TrackRef]) -> String {
    let mut out = format!("#EXTM3U\n#PLAYLIST:{}\n", sanitize_m3u_field(name));
    for tr in tracks {
        let secs = tr.duration_ms / 1000;
        out.push_str(&format!(
            "#EXTINF:{secs},{} - {}\n{}\n",
            sanitize_m3u_field(&tr.artist_line()),
            sanitize_m3u_field(&tr.name),
            sanitize_m3u_field(&tr.uri)
        ));
    }
    out
}

pub fn export_playlist_xspf(name: &str, tracks: &[TrackRef]) -> String {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<playlist version=\"1\" xmlns=\"http://xspf.org/ns/0/\">\n  <title>{}</title>\n  <trackList>\n",
        xml_escape(name)
    );
    for tr in tracks {
        out.push_str(&format!(
            "    <track><title>{}</title><creator>{}</creator><album>{}</album><duration>{}</duration><location>{}</location></track>\n",
            xml_escape(&tr.name),
            xml_escape(&tr.artist_line()),
            xml_escape(&tr.album_name),
            tr.duration_ms,
            xml_escape(&tr.uri),
        ));
    }
    out.push_str("  </trackList>\n</playlist>\n");
    out
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(uri: &str, name: &str, artist: &str, dur: u32) -> TrackRef {
        TrackRef {
            uri: uri.into(),
            name: name.into(),
            artists: vec![artist.into()],
            duration_ms: dur,
            ..TrackRef::default()
        }
    }

    #[test]
    fn smart_playlist_evaluates_rules_and_limits() {
        let tracks = vec![
            mk("spotify:track:1", "Nightcall", "Kavinsky", 258_000),
            mk("spotify:track:2", "Odd Look", "Kavinsky", 290_000),
            mk("spotify:track:3", "Other", "Someone", 120_000),
        ];
        let mut plays = HashMap::new();
        plays.insert("spotify:track:1".into(), 5);
        plays.insert("spotify:track:2".into(), 1);
        let spec = SmartPlaylistSpec {
            id: "sp1".into(),
            name: "Heavy Kavinsky".into(),
            match_mode: MatchMode::All,
            rules: vec![
                SmartRule::ArtistContains {
                    needle: "kavinsky".into(),
                },
                SmartRule::MinPlayCount { count: 3 },
            ],
            limit: Some(10),
        };
        let res = evaluate_smart_playlist(&spec, &tracks, &plays);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].name, "Nightcall");
    }

    #[test]
    fn detects_exact_and_fuzzy_duplicates_and_exports_formats() {
        let tracks = vec![
            mk("spotify:track:1", "Nightcall", "Kavinsky", 258_000),
            mk("spotify:track:1", "Nightcall", "Kavinsky", 258_000),
            mk("spotify:track:2", "Nightcall!", "Kavinsky", 259_500),
        ];
        let dups = find_playlist_duplicates(&tracks);
        assert_eq!(dups.len(), 2);
        assert!(dups[0].exact_uri);
        assert!(!dups[1].exact_uri);

        let csv = export_playlist_csv(&tracks[..1]);
        assert!(csv.contains("Nightcall,Kavinsky"));
        let m3u = export_playlist_m3u8("Drive", &tracks[..1]);
        assert!(m3u.starts_with("#EXTM3U"));
        let xspf = export_playlist_xspf("Drive", &tracks[..1]);
        assert!(xspf.contains("<title>Nightcall</title>"));
    }
}
