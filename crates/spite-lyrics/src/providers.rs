//! Multi-provider lyrics cascade: Disk Cache -> Unison (TTML/LRC) -> LRCLib (LRC/Plain).

use std::path::Path;

use reqwest::Client;
use serde::Deserialize;
use url::Url;

use crate::{Lyrics, LyricsProvider, cache, lrc, ttml};

const UNISON_API: &str = "https://unison.betterlyrics.org/lyrics";
const LRCLIB_GET: &str = "https://lrclib.net/api/get";
const LRCLIB_SEARCH: &str = "https://lrclib.net/api/search";

#[derive(Clone, Debug)]
pub struct TrackQuery {
    pub track_key: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibTrack {
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    synced_lyrics: Option<String>,
    #[serde(default)]
    plain_lyrics: Option<String>,
}

/// Fetches lyrics for `query` using disk cache -> Unison -> LRCLib, cascading cleanly on 404/errors.
pub async fn fetch_lyrics(
    http: &Client,
    cache_dir: &Path,
    query: &TrackQuery,
) -> Result<Option<Lyrics>, String> {
    if query.title.trim().is_empty() {
        return Ok(None);
    }

    // Check sidecar `.lrc` next to local audio files before hitting online providers.
    if let Some(mut local_lyrics) = try_load_sidecar_lrc(&query.track_key) {
        crate::transliterate::romanize_lyrics(&mut local_lyrics);
        if let Some(override_ms) = cache::load_offset_override(cache_dir, &query.track_key) {
            local_lyrics.offset_ms = override_ms;
        }
        return Ok(Some(local_lyrics));
    }

    if let Some(mut cached) = cache::load_cached(cache_dir, &query.track_key) {
        crate::transliterate::romanize_lyrics(&mut cached);
        return Ok(Some(cached));
    }

    let mut resolved = fetch_unison(http, query).await;
    if resolved.is_none() {
        resolved = fetch_lrclib(http, query).await;
    }

    if let Some(mut lyrics) = resolved {
        crate::transliterate::romanize_lyrics(&mut lyrics);
        cache::save_cached(cache_dir, &query.track_key, &lyrics);
        if let Some(override_ms) = cache::load_offset_override(cache_dir, &query.track_key) {
            lyrics.offset_ms = override_ms;
        }
        return Ok(Some(lyrics));
    }

    Ok(None)
}

async fn fetch_unison(http: &Client, query: &TrackQuery) -> Option<Lyrics> {
    let mut url = Url::parse(UNISON_API).ok()?;
    let dur_secs = (query.duration_ms / 1000).max(1).to_string();
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("song", &query.title);
        if !query.artist.is_empty() {
            pairs.append_pair("artist", &query.artist);
        }
        if !query.album.is_empty() {
            pairs.append_pair("album", &query.album);
        }
        if query.duration_ms > 0 {
            pairs.append_pair("duration", &dur_secs);
        }
    }

    let resp = http
        .get(url)
        .header("User-Agent", "spitefy/0.2.0")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.text().await.ok()?;
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.starts_with('<') {
        return ttml::parse_ttml(trimmed, LyricsProvider::Unison);
    }

    if let Ok(root) = serde_json::from_str::<serde_json::Value>(trimmed) {
        return parse_unison_json(&root);
    }

    lrc::parse_lrc(trimmed, LyricsProvider::Unison)
}

/// Unison wraps its result as `{"success": true, "data": {"lyrics": "...", ...}}`.
fn parse_unison_json(root: &serde_json::Value) -> Option<Lyrics> {
    let json = root.get("data").filter(|d| d.is_object()).unwrap_or(root);
    for key in ["ttml", "richSync", "lyrics", "syncedLyrics"] {
        if let Some(text) = json.get(key).and_then(|v| v.as_str()) {
            let s = text.trim();
            if s.starts_with('<') {
                if let Some(parsed) = ttml::parse_ttml(s, LyricsProvider::Unison) {
                    return Some(parsed);
                }
            } else if let Some(parsed) = lrc::parse_lrc(s, LyricsProvider::Unison) {
                return Some(parsed);
            }
        }
    }
    if let Some(plain) = json.get("plainLyrics").and_then(|v| v.as_str()) {
        return lrc::parse_plain(plain, LyricsProvider::Unison);
    }
    None
}

async fn fetch_lrclib(http: &Client, query: &TrackQuery) -> Option<Lyrics> {
    let dur_secs = (query.duration_ms / 1000).to_string();
    if let Ok(mut url) = Url::parse(LRCLIB_GET) {
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("track_name", &query.title);
            if !query.artist.is_empty() {
                pairs.append_pair("artist_name", &query.artist);
            }
            if !query.album.is_empty() {
                pairs.append_pair("album_name", &query.album);
            }
            if query.duration_ms > 0 {
                pairs.append_pair("duration", &dur_secs);
            }
        }
        if let Ok(resp) = http
            .get(url)
            .header("User-Agent", "spitefy/0.2.0")
            .send()
            .await
            && resp.status().is_success()
            && let Ok(item) = resp.json::<LrclibTrack>().await
            && let Some(parsed) = parse_lrclib_item(&item)
        {
            return Some(parsed);
        }
    }

    let mut url = Url::parse(LRCLIB_SEARCH).ok()?;
    let search_q = if query.artist.is_empty() {
        query.title.clone()
    } else {
        format!("{} {}", query.artist, query.title)
    };
    url.query_pairs_mut().append_pair("q", &search_q);
    let resp = http
        .get(url)
        .header("User-Agent", "spitefy/0.2.0")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let items: Vec<LrclibTrack> = resp.json().await.ok()?;
    let best = select_best_lrclib_match(items, query)?;

    parse_lrclib_item(&best)
}

fn select_best_lrclib_match(items: Vec<LrclibTrack>, query: &TrackQuery) -> Option<LrclibTrack> {
    let target_secs = query.duration_ms as f64 / 1000.0;
    let query_title_tokens = normalized_tokens(&strip_edition_suffix(&query.title));
    let query_artist_tokens = normalized_tokens(&query.artist);
    items
        .into_iter()
        .filter_map(|item| {
            let has_lyrics = item
                .synced_lyrics
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
                || item
                    .plain_lyrics
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty());
            if !has_lyrics {
                return None;
            }
            if query.duration_ms > 0
                && let Some(d) = item.duration
                && ((d * 1000.0) - query.duration_ms as f64).abs() > 15_000.0
            {
                return None;
            }
            let title_score = if !query_title_tokens.is_empty() {
                let cand_title = item.track_name.as_deref().unwrap_or("");
                if cand_title.trim().is_empty() {
                    0.5
                } else {
                    let cand_tokens = normalized_tokens(&strip_edition_suffix(cand_title));
                    let s = token_overlap_ratio(&query_title_tokens, &cand_tokens);
                    if s < 0.5 {
                        return None;
                    }
                    s
                }
            } else {
                1.0
            };
            let artist_score = if !query_artist_tokens.is_empty() {
                let cand_artist = item.artist_name.as_deref().unwrap_or("");
                if cand_artist.trim().is_empty() {
                    0.5
                } else {
                    let cand_tokens = normalized_tokens(cand_artist);
                    let s = token_overlap_ratio(&query_artist_tokens, &cand_tokens);
                    if s < 0.5 {
                        return None;
                    }
                    s
                }
            } else {
                1.0
            };
            let has_sync = item
                .synced_lyrics
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty());
            // Weight title/artist similarity heavily ahead of sync bonus so an unrelated
            // synced track sharing one common word cannot beat an exact plain match.
            let similarity_penalty =
                ((2.0 - (title_score + artist_score)).max(0.0) * 10_000.0).round() as i64;
            let sync_penalty = if has_sync { 0_i64 } else { 2_500 };
            let dur_diff = match (query.duration_ms > 0, item.duration) {
                (true, Some(d)) => ((d - target_secs).abs() * 100.0).round() as i64,
                _ => 500,
            };
            Some((similarity_penalty + sync_penalty + dur_diff, item))
        })
        .min_by_key(|(score, _)| *score)
        .map(|(_, item)| item)
}

fn strip_edition_suffix(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut depth_paren = 0_usize;
    let mut depth_bracket = 0_usize;
    for ch in raw.chars() {
        match ch {
            '(' => depth_paren += 1,
            ')' if depth_paren > 0 => depth_paren -= 1,
            '[' => depth_bracket += 1,
            ']' if depth_bracket > 0 => depth_bracket -= 1,
            _ if depth_paren == 0 && depth_bracket == 0 => out.push(ch),
            _ => {}
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        raw.to_owned()
    } else {
        out
    }
}

fn is_stopword(tok: &str) -> bool {
    matches!(
        tok,
        "the"
            | "a"
            | "an"
            | "and"
            | "or"
            | "of"
            | "in"
            | "to"
            | "for"
            | "on"
            | "at"
            | "by"
            | "feat"
            | "ft"
            | "remaster"
            | "remastered"
            | "version"
            | "edit"
            | "mix"
            | "radio"
            | "deluxe"
            | "bonus"
            | "track"
            | "live"
    )
}

fn normalized_tokens(raw: &str) -> Vec<String> {
    let all: Vec<String> = raw
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect();
    let filtered: Vec<String> = all.iter().filter(|t| !is_stopword(t)).cloned().collect();
    if filtered.is_empty() { all } else { filtered }
}

fn token_overlap_ratio(a: &[String], b: &[String]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let matches_a = a.iter().filter(|tok| b.iter().any(|o| o == *tok)).count() as f64;
    let matches_b = b.iter().filter(|tok| a.iter().any(|o| o == *tok)).count() as f64;
    let recall = matches_a / a.len() as f64;
    let precision = matches_b / b.len() as f64;
    if recall + precision == 0.0 {
        0.0
    } else {
        2.0 * recall * precision / (recall + precision)
    }
}

fn parse_lrclib_item(item: &LrclibTrack) -> Option<Lyrics> {
    if let Some(synced) = item.synced_lyrics.as_deref()
        && let Some(parsed) = lrc::parse_lrc(synced, LyricsProvider::Lrclib)
    {
        return Some(parsed);
    }
    if let Some(plain) = item.plain_lyrics.as_deref() {
        return lrc::parse_plain(plain, LyricsProvider::Lrclib);
    }
    None
}

fn try_load_sidecar_lrc(track_key: &str) -> Option<Lyrics> {
    let raw_path = track_key
        .strip_prefix("local:file:")
        .or_else(|| track_key.strip_prefix("file:///"))
        .unwrap_or(track_key);
    let audio_path = Path::new(raw_path);
    if !audio_path.is_absolute() {
        return None;
    }
    let lrc_path = audio_path.with_extension("lrc");
    if !lrc_path.is_file() {
        return None;
    }
    let content = std::fs::read_to_string(&lrc_path).ok()?;
    lrc::parse_lrc(&content, LyricsProvider::Local)
        .or_else(|| lrc::parse_plain(&content, LyricsProvider::Local))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unison_reads_lyrics_from_the_data_envelope() {
        let root = serde_json::json!({
            "success": true,
            "data": { "lyrics": "[00:01.00] First\n[00:03.00] Second", "format": "lrc" }
        });
        let parsed = parse_unison_json(&root).expect("lyrics inside `data`");
        assert_eq!(parsed.lines.len(), 2);
        assert!(parse_unison_json(&serde_json::json!({ "success": false })).is_none());
    }

    #[test]
    fn sidecar_lrc_is_found_for_scanned_local_uris() {
        let dir = std::env::temp_dir().join(format!("spite_sidecar_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Song.lrc"), "[00:01.00] Hello").unwrap();
        let uri = format!("local:file:{}", dir.join("Song.flac").display());
        assert_eq!(try_load_sidecar_lrc(&uri).unwrap().lines.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lrclib_search_matcher_rejects_duration_or_title_artist_mismatch() {
        let query = TrackQuery {
            track_key: "spotify:track:test".into(),
            title: "Car Radio".into(),
            artist: "Twenty One Pilots".into(),
            album: "Vessel".into(),
            duration_ms: 268_000,
        };
        let items = vec![
            LrclibTrack {
                track_name: Some("Unrelated Song".into()),
                artist_name: Some("Other Artist".into()),
                duration: Some(268.0),
                synced_lyrics: Some("[00:01.00] Wrong".into()),
                plain_lyrics: None,
            },
            LrclibTrack {
                track_name: Some("Car Radio (Extended Remix)".into()),
                artist_name: Some("Twenty One Pilots".into()),
                duration: Some(320.0), // > 15s off
                synced_lyrics: Some("[00:01.00] Too long".into()),
                plain_lyrics: None,
            },
            LrclibTrack {
                track_name: Some("Car Radio".into()),
                artist_name: Some("Twenty One Pilots".into()),
                duration: Some(269.0),
                synced_lyrics: Some("[00:01.00] Right".into()),
                plain_lyrics: None,
            },
        ];
        let best = select_best_lrclib_match(items, &query).unwrap();
        assert_eq!(best.track_name.as_deref(), Some("Car Radio"));
    }
}
