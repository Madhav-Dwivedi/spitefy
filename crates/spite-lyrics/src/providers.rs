//! Multi-provider lyrics cascade: Disk Cache -> Unison (TTML) -> LRCLib (LRC/Plain) (MIT).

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
    pub local_lyrics: Option<(String, bool)>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibTrack {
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

    if let Some((raw, is_sidecar)) = &query.local_lyrics {
        let provider = if *is_sidecar {
            LyricsProvider::LocalSidecar
        } else {
            LyricsProvider::EmbeddedTag
        };
        if let Some(mut lyrics) = lrc::parse_lrc(raw, provider).or_else(|| lrc::parse_plain(raw, provider)) {
            lyrics.offset_ms = cache::load_offset(cache_dir, &query.track_key);
            return Ok(Some(lyrics));
        }
    }

    if let Some(cached) = cache::load_cached(cache_dir, &query.track_key) {
        return Ok(Some(cached));
    }

    let mut resolved = fetch_unison(http, query).await;
    if resolved.is_none() {
        resolved = fetch_lrclib(http, query).await;
    }

    if let Some(mut lyrics) = resolved {
        cache::save_cached(cache_dir, &query.track_key, &lyrics);
        lyrics.offset_ms = cache::load_offset(cache_dir, &query.track_key);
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
        .header("User-Agent", "spite-fy/0.1.0")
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

    if let Ok(json) = serde_json::from_str::<serde_json::Value>(trimmed) {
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
    }

    lrc::parse_lrc(trimmed, LyricsProvider::Unison)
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
            .header("User-Agent", "spite-fy/0.1.0")
            .send()
            .await
            && resp.status().is_success()
            && let Ok(item) = resp.json::<LrclibTrack>().await
            && let Some(parsed) = parse_lrclib_item(&item)
        {
            return Some(parsed);
        }
    }

    // Fallback: search endpoint picking closest duration match.
    let mut url = Url::parse(LRCLIB_SEARCH).ok()?;
    let search_q = if query.artist.is_empty() {
        query.title.clone()
    } else {
        format!("{} {}", query.artist, query.title)
    };
    url.query_pairs_mut().append_pair("q", &search_q);
    let resp = http
        .get(url)
        .header("User-Agent", "spite-fy/0.1.0")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let items: Vec<LrclibTrack> = resp.json().await.ok()?;
    let target_secs = query.duration_ms as f64 / 1000.0;
    let best = items
        .into_iter()
        .filter(|item| {
            item.synced_lyrics.as_deref().is_some_and(|s| !s.trim().is_empty())
                || item.plain_lyrics.as_deref().is_some_and(|s| !s.trim().is_empty())
        })
        .min_by_key(|item| {
            let has_sync_penalty = if item.synced_lyrics.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                0_i64
            } else {
                100_000
            };
            let dur_diff = match (query.duration_ms > 0, item.duration) {
                (true, Some(d)) => ((d - target_secs).abs() * 100.0).round() as i64,
                _ => 500,
            };
            has_sync_penalty + dur_diff
        })?;

    parse_lrclib_item(&best)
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
