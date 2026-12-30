//! Async client for the public ReccoBeats REST API (`https://api.reccobeats.com/v1/`).
//!
//! Provides Spotify-ID-native track recommendations (`GET /v1/track/recommendation`)
//! and acoustic audio features (`GET /v1/audio-features`) backed by `spite-store`'s
//! SQLite `audio_features_cache` table.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use spite_store::{AudioFeaturesRow, Store, now_epoch_secs};
use thiserror::Error;

const DEFAULT_BASE_URL: &str = "https://api.reccobeats.com";
const AUDIO_FEATURES_BATCH_SIZE: usize = 40;
const NOT_FOUND_TTL_SECS: i64 = 14 * 24 * 3600;
const MAX_RETRIES: usize = 2;

#[derive(Debug, Error)]
pub enum ReccoBeatsError {
    #[error("ReccoBeats network error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("ReccoBeats HTTP {0}: {1}")]
    Status(u16, String),
    #[error("ReccoBeats JSON parse error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReccoBeatsRecParams {
    pub seeds: Vec<String>,
    pub negative_seeds: Vec<String>,
    pub size: usize,
    pub popularity: Option<u8>,
    pub target_bpm: Option<f32>,
    pub target_energy: Option<f32>,
    pub target_valence: Option<f32>,
    pub target_danceability: Option<f32>,
    pub target_acousticness: Option<f32>,
    pub feature_weight: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReccoBeatsTrack {
    pub spotify_id: String,
    pub uri: String,
    pub name: String,
    pub artists: Vec<String>,
    pub popularity: Option<u8>,
    pub duration_ms: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct ReccoBeatsClient {
    http: reqwest::Client,
    base_url: String,
}

impl Default for ReccoBeatsClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ReccoBeatsClient {
    pub fn new() -> Self {
        Self::new_with_proxy("system", "")
    }

    pub fn new_with_proxy(proxy_mode: &str, proxy_url: &str) -> Self {
        let http = spite_api::apply_proxy(
            reqwest::Client::builder()
                .user_agent(format!("spitefy/{}", env!("CARGO_PKG_VERSION")))
                .timeout(Duration::from_secs(12)),
            proxy_mode,
            proxy_url,
        )
        .build()
        .unwrap_or_else(|e| {
            log::error!("ReccoBeatsClient build failed ({e}); failing closed");
            let mut fc = reqwest::Client::builder();
            if let Ok(p) = reqwest::Proxy::all("http://127.0.0.1:0") {
                fc = fc.proxy(p);
            }
            fc.build().expect("fail-closed reqwest client")
        });
        Self {
            http,
            base_url: DEFAULT_BASE_URL.to_owned(),
        }
    }

    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        let mut client = Self::new();
        client.base_url = base_url.into().trim_end_matches('/').to_owned();
        client
    }

    /// Fetch acoustic audio features for Spotify track IDs, using SQLite cache first
    /// and batching uncached IDs to `GET /v1/audio-features?ids=...`.
    pub async fn fetch_audio_features(
        &self,
        store: &Store,
        spotify_ids: &[String],
    ) -> HashMap<String, AudioFeaturesRow> {
        let clean_ids = dedupe_valid_spotify_ids(spotify_ids);
        if clean_ids.is_empty() {
            return HashMap::new();
        }

        let now = now_epoch_secs();
        let mut cached = store
            .get_audio_features_batch(&clean_ids)
            .unwrap_or_default();

        let to_fetch: Vec<String> = clean_ids
            .iter()
            .filter(|id| match cached.get(*id) {
                None => true,
                Some(row) if row.is_not_found() => is_not_found_expired(row, now),
                Some(_) => false,
            })
            .cloned()
            .collect();

        if !to_fetch.is_empty() {
            let mut newly_fetched = Vec::new();
            for chunk in to_fetch.chunks(AUDIO_FEATURES_BATCH_SIZE) {
                let ids_param = chunk.join(",");
                let url = format!("{}/v1/audio-features", self.base_url);
                match self
                    .get_json_with_retry(&url, &[("ids".to_owned(), ids_param)])
                    .await
                {
                    Ok(payload) => {
                        let Some(items) = extract_items_strict(&payload) else {
                            log::debug!(
                                "ReccoBeats audio-features returned unrecognized payload shape; skipping cache write"
                            );
                            break;
                        };
                        let requested: HashSet<&str> = chunk.iter().map(String::as_str).collect();
                        let mut matched = HashSet::new();
                        for row in parse_audio_features_items(items, &requested, now) {
                            matched.insert(row.track_id.clone());
                            cached.insert(row.track_id.clone(), row.clone());
                            newly_fetched.push(row);
                        }
                        // Only negative-cache unmatched IDs when the response actually had items,
                        // preventing an empty upstream glitch from poisoning the cache for 14 days.
                        if !matched.is_empty() {
                            for id in chunk {
                                if !matched.contains(id) {
                                    let nf = AudioFeaturesRow {
                                        track_id: id.clone(),
                                        bpm: None,
                                        energy: None,
                                        danceability: None,
                                        valence: None,
                                        acousticness: None,
                                        instrumentalness: None,
                                        speechiness: None,
                                        liveness: None,
                                        loudness: None,
                                        key_pc: None,
                                        mode: None,
                                        source: "not_found".to_owned(),
                                        fetched_at: now,
                                    };
                                    cached.insert(id.clone(), nf.clone());
                                    newly_fetched.push(nf);
                                }
                            }
                        }
                    }
                    Err(err) => {
                        log::debug!("ReccoBeats audio-features batch failed: {err}");
                        break;
                    }
                }
            }
            if !newly_fetched.is_empty() {
                let _ = store.upsert_audio_features_batch(&newly_fetched);
            }
        }

        cached
            .into_iter()
            .filter(|(_, row)| row.has_real_features())
            .collect()
    }

    /// Fetch Spotify-ID recommendations from `GET /v1/track/recommendation`.
    pub async fn recommend(
        &self,
        params: &ReccoBeatsRecParams,
    ) -> Result<Vec<ReccoBeatsTrack>, ReccoBeatsError> {
        let seeds: Vec<String> = dedupe_valid_spotify_ids(&params.seeds)
            .into_iter()
            .take(5)
            .collect();
        if seeds.is_empty() {
            return Ok(Vec::new());
        }
        let neg_seeds: Vec<String> = dedupe_valid_spotify_ids(&params.negative_seeds)
            .into_iter()
            .filter(|id| !seeds.contains(id))
            .take(5)
            .collect();

        let size = params.size.clamp(1, 100);
        let mut query = vec![
            ("seeds".to_owned(), seeds.join(",")),
            ("size".to_owned(), size.to_string()),
        ];
        if !neg_seeds.is_empty() {
            query.push(("negativeSeeds".to_owned(), neg_seeds.join(",")));
        }
        if let Some(pop) = params.popularity {
            query.push(("popularity".to_owned(), pop.min(100).to_string()));
        }
        if let Some(bpm) = params.target_bpm.filter(|v| v.is_finite()) {
            query.push(("tempo".to_owned(), format!("{:.1}", bpm.clamp(40.0, 240.0))));
        }
        if let Some(energy) = params.target_energy.filter(|v| v.is_finite()) {
            query.push((
                "energy".to_owned(),
                format!("{:.3}", energy.clamp(0.0, 1.0)),
            ));
        }
        if let Some(valence) = params.target_valence.filter(|v| v.is_finite()) {
            query.push((
                "valence".to_owned(),
                format!("{:.3}", valence.clamp(0.0, 1.0)),
            ));
        }
        if let Some(dance) = params.target_danceability.filter(|v| v.is_finite()) {
            query.push((
                "danceability".to_owned(),
                format!("{:.3}", dance.clamp(0.0, 1.0)),
            ));
        }
        if let Some(acoustic) = params.target_acousticness.filter(|v| v.is_finite()) {
            query.push((
                "acousticness".to_owned(),
                format!("{:.3}", acoustic.clamp(0.0, 1.0)),
            ));
        }
        if let Some(weight) = params.feature_weight.filter(|v| v.is_finite()) {
            query.push((
                "featureWeight".to_owned(),
                format!("{:.3}", weight.clamp(0.0, 5.0)),
            ));
        }

        let url = format!("{}/v1/track/recommendation", self.base_url);
        let payload = self.get_json_with_retry(&url, &query).await?;
        Ok(parse_recommendations_payload(&payload))
    }

    async fn get_json_with_retry(
        &self,
        url: &str,
        query: &[(String, String)],
    ) -> Result<serde_json::Value, ReccoBeatsError> {
        let mut attempt = 0;
        loop {
            let resp = self
                .http
                .get(url)
                .header("Accept", "application/json")
                .query(query)
                .send()
                .await;
            match resp {
                Ok(r) if r.status().is_success() => {
                    let body = r.text().await?;
                    return Ok(serde_json::from_str(&body)?);
                }
                Ok(r) if r.status() == StatusCode::TOO_MANY_REQUESTS && attempt < MAX_RETRIES => {
                    let delay_secs = r
                        .headers()
                        .get("Retry-After")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|s| s.is_finite())
                        .map(|s| s.clamp(0.5, 10.0))
                        .unwrap_or_else(|| (1_u64 << attempt) as f64);
                    attempt += 1;
                    tokio::time::sleep(Duration::from_secs_f64(delay_secs)).await;
                }
                Ok(r) if r.status().is_server_error() && attempt < MAX_RETRIES => {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(400 * (1_u64 << attempt))).await;
                }
                Ok(r) => {
                    let code = r.status().as_u16();
                    let body = r.text().await.unwrap_or_default();
                    return Err(ReccoBeatsError::Status(
                        code,
                        body.chars().take(160).collect(),
                    ));
                }
                Err(_) if attempt < MAX_RETRIES => {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(400 * (1_u64 << attempt))).await;
                }
                Err(err) => return Err(ReccoBeatsError::Http(err)),
            }
        }
    }
}

pub fn is_valid_spotify_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() == 22 && trimmed.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub fn extract_spotify_id_from_uri(uri_or_id: &str) -> Option<String> {
    let trimmed = uri_or_id.trim();
    let candidate = trimmed.strip_prefix("spotify:track:").unwrap_or(trimmed);
    is_valid_spotify_id(candidate).then(|| candidate.to_owned())
}

pub fn extract_spotify_track_id_from_href(href: &str) -> Option<String> {
    let after = href.split("/track/").nth(1)?;
    let id: String = after
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect();
    is_valid_spotify_id(&id).then_some(id)
}

pub fn is_not_found_expired(row: &AudioFeaturesRow, now_secs: i64) -> bool {
    row.is_not_found() && now_secs.saturating_sub(row.fetched_at) >= NOT_FOUND_TTL_SECS
}

fn dedupe_valid_spotify_ids(ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in ids {
        if let Some(id) = extract_spotify_id_from_uri(raw)
            && seen.insert(id.clone())
        {
            out.push(id);
        }
    }
    out
}

fn extract_items_strict(payload: &serde_json::Value) -> Option<&[serde_json::Value]> {
    if let Some(arr) = payload.as_array() {
        return Some(arr.as_slice());
    }
    if let Some(obj) = payload.as_object() {
        for key in ["content", "audio_features", "data"] {
            if let Some(arr) = obj.get(key).and_then(|v| v.as_array()) {
                return Some(arr.as_slice());
            }
        }
    }
    None
}

fn extract_items(payload: &serde_json::Value) -> &[serde_json::Value] {
    extract_items_strict(payload).unwrap_or(&[])
}

fn f32_field(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<f32> {
    obj.get(key).and_then(|v| v.as_f64()).map(|v| v as f32)
}

fn i32_field(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<i32> {
    obj.get(key).and_then(|v| v.as_i64()).map(|v| v as i32)
}

pub fn parse_audio_features_payload(
    payload: &serde_json::Value,
    requested: &HashSet<&str>,
    fetched_at: i64,
) -> Vec<AudioFeaturesRow> {
    parse_audio_features_items(extract_items(payload), requested, fetched_at)
}

fn parse_audio_features_items(
    items: &[serde_json::Value],
    requested: &HashSet<&str>,
    fetched_at: i64,
) -> Vec<AudioFeaturesRow> {
    let mut out = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let track_id = obj
            .get("href")
            .and_then(|v| v.as_str())
            .and_then(extract_spotify_track_id_from_href)
            .or_else(|| {
                obj.get("id")
                    .and_then(|v| v.as_str())
                    .filter(|id| requested.contains(id) && is_valid_spotify_id(id))
                    .map(str::to_owned)
            });
        let Some(track_id) = track_id else {
            continue;
        };
        let row = AudioFeaturesRow {
            track_id,
            bpm: f32_field(obj, "tempo").or_else(|| f32_field(obj, "bpm")),
            energy: f32_field(obj, "energy"),
            danceability: f32_field(obj, "danceability"),
            valence: f32_field(obj, "valence"),
            acousticness: f32_field(obj, "acousticness"),
            instrumentalness: f32_field(obj, "instrumentalness"),
            speechiness: f32_field(obj, "speechiness"),
            liveness: f32_field(obj, "liveness"),
            loudness: f32_field(obj, "loudness"),
            key_pc: i32_field(obj, "key"),
            mode: i32_field(obj, "mode"),
            source: "reccobeats".to_owned(),
            fetched_at,
        };
        if row.has_real_features() {
            out.push(row);
        }
    }
    out
}

pub fn parse_recommendations_payload(payload: &serde_json::Value) -> Vec<ReccoBeatsTrack> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in extract_items(payload) {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(spotify_id) = obj
            .get("href")
            .and_then(|v| v.as_str())
            .and_then(extract_spotify_track_id_from_href)
        else {
            continue;
        };
        if !seen.insert(spotify_id.clone()) {
            continue;
        }
        let name = obj
            .get("trackTitle")
            .or_else(|| obj.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_owned();
        if name.is_empty() {
            continue;
        }
        let artists: Vec<String> = obj
            .get("artists")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a.get("name").and_then(|n| n.as_str()))
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let popularity = obj
            .get("popularity")
            .and_then(|v| v.as_u64())
            .map(|v| v.min(100) as u8);
        let duration_ms = obj
            .get("durationMs")
            .or_else(|| obj.get("duration_ms"))
            .and_then(|v| v.as_u64())
            .map(|v| v.min(u64::from(u32::MAX)) as u32);
        out.push(ReccoBeatsTrack {
            uri: format!("spotify:track:{spotify_id}"),
            spotify_id,
            name,
            artists,
            popularity,
            duration_ms,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_spotify_track_id_from_href_and_uri() {
        assert_eq!(
            extract_spotify_track_id_from_href(
                "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC?si=abc"
            )
            .as_deref(),
            Some("4uLU6hMCjMI75M1A2tKUQC")
        );
        assert_eq!(
            extract_spotify_id_from_uri("spotify:track:4uLU6hMCjMI75M1A2tKUQC").as_deref(),
            Some("4uLU6hMCjMI75M1A2tKUQC")
        );
        assert!(extract_spotify_track_id_from_href("https://example.com/track/short").is_none());
    }

    #[test]
    fn parses_reccobeats_audio_features_and_recommendations() {
        let af_json = serde_json::json!({
            "content": [{
                "id": "rb-uuid-1",
                "href": "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC",
                "tempo": 124.5,
                "energy": 0.81,
                "danceability": 0.74,
                "valence": 0.62,
                "acousticness": 0.05,
                "key": 9,
                "mode": 0
            }]
        });
        let req = HashSet::from(["4uLU6hMCjMI75M1A2tKUQC"]);
        let rows = parse_audio_features_payload(&af_json, &req, 1_700_000_000);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].track_id, "4uLU6hMCjMI75M1A2tKUQC");
        assert!((rows[0].bpm.unwrap() - 124.5).abs() < 0.01);
        assert_eq!(rows[0].key_pc, Some(9));
        assert_eq!(rows[0].mode, Some(0));

        let rec_json = serde_json::json!({
            "content": [{
                "href": "https://open.spotify.com/track/0VjIjW4GlUZAMYd2vXMi3b",
                "trackTitle": "Blinding Lights",
                "artists": [{"name": "The Weeknd"}],
                "popularity": 88,
                "durationMs": 200040
            }]
        });
        let recs = parse_recommendations_payload(&rec_json);
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].uri, "spotify:track:0VjIjW4GlUZAMYd2vXMi3b");
        assert_eq!(recs[0].name, "Blinding Lights");
        assert_eq!(recs[0].artists, vec!["The Weeknd"]);
    }

    #[test]
    fn not_found_ttl_expires_after_14_days() {
        let row = AudioFeaturesRow {
            track_id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
            bpm: None,
            energy: None,
            danceability: None,
            valence: None,
            acousticness: None,
            instrumentalness: None,
            speechiness: None,
            liveness: None,
            loudness: None,
            key_pc: None,
            mode: None,
            source: "not_found".to_owned(),
            fetched_at: 1_000_000,
        };
        assert!(!is_not_found_expired(&row, 1_000_000 + 13 * 86_400));
        assert!(is_not_found_expired(&row, 1_000_000 + 14 * 86_400));
    }
}
