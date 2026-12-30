use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

const LASTFM_API_BASE: &str = "https://ws.audioscrobbler.com/2.0/";
const USER_AGENT: &str = "spitefy/0.2.0 (https://github.com/Madhav-Dwivedi/spitefy)";

#[derive(Debug, Error)]
pub enum LastFmError {
    #[error("Last.fm error {status}: {message}")]
    Http { status: u16, message: String },
    #[error("Last.fm request failed: {0}")]
    Network(String),
    #[error("could not decode Last.fm response: {0}")]
    Decode(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SimilarTrackHit {
    pub name: String,
    pub artist: String,
    pub match_score: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SimilarArtistHit {
    pub name: String,
    pub match_score: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastFmTopTrack {
    pub name: String,
    pub artist: String,
    pub playcount: u64,
}

#[derive(Clone)]
pub struct LastFmClient {
    http: Client,
}

impl LastFmClient {
    pub fn new() -> Self {
        Self::new_with_proxy("system", "")
    }

    pub fn new_with_proxy(proxy_mode: &str, proxy_url: &str) -> Self {
        let http = spite_api::apply_proxy(
            Client::builder()
                .user_agent(USER_AGENT)
                .connect_timeout(Duration::from_secs(8))
                .timeout(Duration::from_secs(15)),
            proxy_mode,
            proxy_url,
        )
        .build()
        .unwrap_or_else(|e| {
            log::error!("LastFmClient build failed ({e}); failing closed");
            let mut fc = Client::builder();
            if let Ok(p) = reqwest::Proxy::all("http://127.0.0.1:0") {
                fc = fc.proxy(p);
            }
            fc.build().expect("fail-closed reqwest client")
        });
        Self { http }
    }

    pub async fn track_similar(
        &self,
        api_key: &str,
        artist: &str,
        track: &str,
        limit: usize,
    ) -> Result<Vec<SimilarTrackHit>, LastFmError> {
        let key = api_key.trim();
        let artist = artist.trim();
        let track = track.trim();
        if key.is_empty() || artist.is_empty() || track.is_empty() {
            return Ok(Vec::new());
        }
        let lim = limit.clamp(1, 50).to_string();
        let body = self
            .get_json(
                key,
                &[
                    ("method", "track.getSimilar"),
                    ("artist", artist),
                    ("track", track),
                    ("autocorrect", "1"),
                    ("limit", lim.as_str()),
                    ("api_key", key),
                    ("format", "json"),
                ],
            )
            .await?;
        parse_similar_tracks_json(&body)
    }

    pub async fn tag_top_tracks(
        &self,
        api_key: &str,
        tag: &str,
        limit: usize,
    ) -> Result<Vec<LastFmTopTrack>, LastFmError> {
        let key = api_key.trim();
        let tag = tag.trim();
        if key.is_empty() || tag.is_empty() {
            return Ok(Vec::new());
        }
        let lim = limit.clamp(1, 50).to_string();
        let body = self
            .get_json(
                key,
                &[
                    ("method", "tag.getTopTracks"),
                    ("tag", tag),
                    ("limit", lim.as_str()),
                    ("api_key", key),
                    ("format", "json"),
                ],
            )
            .await?;
        parse_tag_top_tracks_json(&body)
    }

    pub async fn artist_similar(
        &self,
        api_key: &str,
        artist: &str,
        limit: usize,
    ) -> Result<Vec<SimilarArtistHit>, LastFmError> {
        let key = api_key.trim();
        let artist = artist.trim();
        if key.is_empty() || artist.is_empty() {
            return Ok(Vec::new());
        }
        let lim = limit.clamp(1, 50).to_string();
        let body = self
            .get_json(
                key,
                &[
                    ("method", "artist.getSimilar"),
                    ("artist", artist),
                    ("autocorrect", "1"),
                    ("limit", lim.as_str()),
                    ("api_key", key),
                    ("format", "json"),
                ],
            )
            .await?;
        parse_similar_artists_json(&body)
    }

    pub async fn artist_top_tracks(
        &self,
        api_key: &str,
        artist: &str,
        limit: usize,
    ) -> Result<Vec<LastFmTopTrack>, LastFmError> {
        let key = api_key.trim();
        let artist = artist.trim();
        if key.is_empty() || artist.is_empty() {
            return Ok(Vec::new());
        }
        let lim = limit.clamp(1, 50).to_string();
        let body = self
            .get_json(
                key,
                &[
                    ("method", "artist.getTopTracks"),
                    ("artist", artist),
                    ("autocorrect", "1"),
                    ("limit", lim.as_str()),
                    ("api_key", key),
                    ("format", "json"),
                ],
            )
            .await?;
        parse_artist_top_tracks_json(&body, artist)
    }

    async fn get_json(&self, api_key: &str, query: &[(&str, &str)]) -> Result<String, LastFmError> {
        let resp = self
            .http
            .get(LASTFM_API_BASE)
            .query(query)
            .send()
            .await
            .map_err(|e| LastFmError::Network(redact_key(&e.without_url().to_string(), api_key)))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| LastFmError::Network(redact_key(&e.without_url().to_string(), api_key)))?;
        if !status.is_success() {
            return Err(LastFmError::Http {
                status: status.as_u16(),
                message: redact_key(&text, api_key),
            });
        }
        if let Ok(val) = serde_json::from_str::<Value>(&text)
            && let Some(err_code) = val.get("error").and_then(Value::as_u64)
        {
            let msg = val
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Last.fm API error");
            return Err(LastFmError::Http {
                status: err_code.min(u64::from(u16::MAX)) as u16,
                message: redact_key(msg, api_key),
            });
        }
        Ok(text)
    }
}

impl Default for LastFmClient {
    fn default() -> Self {
        Self::new()
    }
}

fn redact_key(msg: &str, api_key: &str) -> String {
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        msg.to_owned()
    } else {
        msg.replace(trimmed, "***")
    }
}

fn value_as_list(val: Option<&Value>) -> Vec<&Value> {
    match val {
        Some(Value::Array(arr)) => arr.iter().collect(),
        Some(obj @ Value::Object(_)) => vec![obj],
        _ => Vec::new(),
    }
}

fn parse_f32_flex(val: Option<&Value>) -> f32 {
    match val {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) as f32,
        Some(Value::String(s)) => s.trim().parse::<f32>().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn parse_u64_flex(val: Option<&Value>) -> u64 {
    match val {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

pub fn parse_similar_tracks_json(raw: &str) -> Result<Vec<SimilarTrackHit>, LastFmError> {
    let value: Value = serde_json::from_str(raw).map_err(|e| LastFmError::Decode(e.to_string()))?;
    if let Some(code) = value.get("error").and_then(Value::as_u64) {
        let msg = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Last.fm API error")
            .to_owned();
        return Err(LastFmError::Http {
            status: code.min(u64::from(u16::MAX)) as u16,
            message: msg,
        });
    }
    let items = value_as_list(value.get("similartracks").and_then(|s| s.get("track")));
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let artist = item
            .get("artist")
            .and_then(|a| a.get("name").or(Some(a)))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if name.is_empty() || artist.is_empty() {
            continue;
        }
        let match_score = parse_f32_flex(item.get("match"));
        out.push(SimilarTrackHit {
            name: name.to_owned(),
            artist: artist.to_owned(),
            match_score,
        });
    }
    Ok(out)
}

pub fn parse_similar_artists_json(raw: &str) -> Result<Vec<SimilarArtistHit>, LastFmError> {
    let value: Value = serde_json::from_str(raw).map_err(|e| LastFmError::Decode(e.to_string()))?;
    if let Some(code) = value.get("error").and_then(Value::as_u64) {
        let msg = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Last.fm API error")
            .to_owned();
        return Err(LastFmError::Http {
            status: code.min(u64::from(u16::MAX)) as u16,
            message: msg,
        });
    }
    let items = value_as_list(value.get("similarartists").and_then(|s| s.get("artist")));
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let match_score = parse_f32_flex(item.get("match"));
        out.push(SimilarArtistHit {
            name: name.to_owned(),
            match_score,
        });
    }
    Ok(out)
}

pub fn parse_artist_top_tracks_json(
    raw: &str,
    fallback_artist: &str,
) -> Result<Vec<LastFmTopTrack>, LastFmError> {
    let value: Value = serde_json::from_str(raw).map_err(|e| LastFmError::Decode(e.to_string()))?;
    if let Some(code) = value.get("error").and_then(Value::as_u64) {
        let msg = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Last.fm API error")
            .to_owned();
        return Err(LastFmError::Http {
            status: code.min(u64::from(u16::MAX)) as u16,
            message: msg,
        });
    }
    let items = value_as_list(value.get("toptracks").and_then(|s| s.get("track")));
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let artist = item
            .get("artist")
            .and_then(|a| a.get("name").or(Some(a)))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_artist.trim());
        if name.is_empty() || artist.is_empty() {
            continue;
        }
        let playcount = parse_u64_flex(item.get("playcount"));
        out.push(LastFmTopTrack {
            name: name.to_owned(),
            artist: artist.to_owned(),
            playcount,
        });
    }
    Ok(out)
}

pub fn parse_tag_top_tracks_json(body: &str) -> Result<Vec<LastFmTopTrack>, LastFmError> {
    let root: Value = serde_json::from_str(body).map_err(|e| LastFmError::Decode(e.to_string()))?;
    let Some(arr) = root
        .get("tracks")
        .and_then(|v| v.get("track"))
        .and_then(Value::as_array)
    else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let artist = item
            .get("artist")
            .and_then(|a| a.get("name").or(Some(a)))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        if name.is_empty() || artist.is_empty() {
            continue;
        }
        out.push(LastFmTopTrack {
            name,
            artist,
            playcount: 0,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_similar_tracks_artists_and_top_tracks() {
        let sim_tracks = r#"{
            "similartracks": {
                "track": [
                    { "name": "Numb", "match": 0.92, "artist": { "name": "Linkin Park" } },
                    { "name": "Bring Me to Life", "match": "0.61", "artist": { "name": "Evanescence" } }
                ]
            }
        }"#;
        let parsed_tracks = parse_similar_tracks_json(sim_tracks).unwrap();
        assert_eq!(parsed_tracks.len(), 2);
        assert_eq!(parsed_tracks[0].name, "Numb");
        assert!((parsed_tracks[0].match_score - 0.92).abs() < 0.001);
        assert_eq!(parsed_tracks[1].artist, "Evanescence");
        assert!((parsed_tracks[1].match_score - 0.61).abs() < 0.001);

        let sim_artist_single = r#"{
            "similarartists": {
                "artist": { "name": "Portishead", "match": "0.88" }
            }
        }"#;
        let parsed_artists = parse_similar_artists_json(sim_artist_single).unwrap();
        assert_eq!(parsed_artists.len(), 1);
        assert_eq!(parsed_artists[0].name, "Portishead");

        let top_tracks = r#"{
            "toptracks": {
                "track": [
                    { "name": "Glory Box", "playcount": "4200000", "artist": { "name": "Portishead" } },
                    { "name": "Roads", "playcount": 1800000 }
                ]
            }
        }"#;
        let parsed_top = parse_artist_top_tracks_json(top_tracks, "Portishead").unwrap();
        assert_eq!(parsed_top.len(), 2);
        assert_eq!(parsed_top[0].playcount, 4_200_000);
        assert_eq!(parsed_top[1].artist, "Portishead");
        assert_eq!(parsed_top[1].playcount, 1_800_000);
    }

    #[test]
    fn redacts_api_key_and_handles_lastfm_error_envelope() {
        assert_eq!(
            redact_key("failed calling ?api_key=secret123&fmt=json", "secret123"),
            "failed calling ?api_key=***&fmt=json"
        );
        let err_json = r#"{"error": 10, "message": "Invalid API key - You must be granted a valid key by last.fm"}"#;
        let err = parse_similar_tracks_json(err_json).unwrap_err();
        assert!(matches!(err, LastFmError::Http { status: 10, .. }));
    }
}
