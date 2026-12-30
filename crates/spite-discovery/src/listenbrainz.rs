use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

const LB_API_BASE: &str = "https://api.listenbrainz.org/1";
const MB_API_BASE: &str = "https://musicbrainz.org/ws/2";
const USER_AGENT: &str = "spitefy/0.2.0 (https://github.com/Madhav-Dwivedi/spitefy)";

#[derive(Debug, Error)]
pub enum ListenBrainzError {
    #[error("ListenBrainz HTTP {status}: {message}")]
    Http { status: u16, message: String },
    #[error("ListenBrainz request failed: {0}")]
    Network(String),
    #[error("could not decode ListenBrainz response: {0}")]
    Decode(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FreshRelease {
    #[serde(default)]
    pub release_name: String,
    #[serde(default)]
    pub artist_credit_name: String,
    #[serde(default)]
    pub release_date: String,
    #[serde(default)]
    pub release_mbid: String,
    #[serde(default)]
    pub release_group_mbid: Option<String>,
    #[serde(default)]
    pub caa_id: Option<u64>,
    #[serde(default)]
    pub listen_count: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopRecording {
    #[serde(default)]
    pub recording_mbid: String,
    #[serde(default)]
    pub recording_name: String,
    #[serde(default)]
    pub artist_name: String,
    #[serde(default)]
    pub release_name: Option<String>,
    #[serde(default)]
    pub total_listen_count: u64,
    #[serde(default)]
    pub total_user_count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimilarArtist {
    pub mbid: String,
    pub name: String,
    pub total_listen_count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LbRadioTrack {
    pub recording_mbid: String,
    pub recording_name: String,
    pub similar_artist_mbid: String,
    pub similar_artist_name: String,
    pub total_listen_count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedForPlaylist {
    pub identifier: String,
    pub title: String,
    pub annotation: String,
    pub creator: String,
    pub date: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedForTrack {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub recording_mbid: String,
}

#[derive(Deserialize)]
struct FreshReleasesEnvelope {
    payload: FreshReleasesPayload,
}

#[derive(Deserialize)]
struct FreshReleasesPayload {
    #[serde(default)]
    releases: Vec<FreshRelease>,
}

#[derive(Deserialize)]
struct MbArtistSearchResponse {
    #[serde(default)]
    artists: Vec<MbArtistHit>,
}

#[derive(Deserialize)]
struct MbArtistHit {
    id: String,
    name: String,
    #[serde(default)]
    score: u32,
}

/// Client for ListenBrainz public discovery endpoints + MusicBrainz MBID resolution.
#[derive(Clone)]
pub struct ListenBrainzClient {
    http: Client,
}

impl ListenBrainzClient {
    pub fn new() -> Self {
        Self::new_with_proxy("system", "")
    }

    pub fn new_with_proxy(proxy_mode: &str, proxy_url: &str) -> Self {
        let http = spite_api::apply_proxy(
            Client::builder()
                .user_agent(USER_AGENT)
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(20)),
            proxy_mode,
            proxy_url,
        )
        .build()
        .unwrap_or_else(|e| {
            log::error!("ListenBrainzClient build failed ({e}); failing closed");
            let mut fc = Client::builder();
            if let Ok(p) = reqwest::Proxy::all("http://127.0.0.1:0") {
                fc = fc.proxy(p);
            }
            fc.build().expect("fail-closed reqwest client")
        });
        Self { http }
    }

    fn lb_url(segments: &[&str]) -> Result<url::Url, ListenBrainzError> {
        let mut parsed = url::Url::parse(LB_API_BASE)
            .map_err(|e| ListenBrainzError::Network(format!("invalid ListenBrainz URL: {e}")))?;
        {
            let mut segs = parsed
                .path_segments_mut()
                .map_err(|_| ListenBrainzError::Network("invalid ListenBrainz base URL".into()))?;
            for s in segments {
                segs.push(s);
            }
        }
        Ok(parsed)
    }

    pub async fn fresh_releases(
        &self,
        days: u16,
        sort: &str,
    ) -> Result<Vec<FreshRelease>, ListenBrainzError> {
        let days = days.clamp(1, 90).to_string();
        let url = format!("{LB_API_BASE}/explore/fresh-releases/");
        let resp = self
            .http
            .get(&url)
            .query(&[
                ("days", days.as_str()),
                ("sort", sort),
                ("past", "true"),
                ("future", "false"),
            ])
            .send()
            .await
            .map_err(|e| ListenBrainzError::Network(e.to_string()))?;
        let text = check_status_and_text(resp).await?;
        parse_fresh_releases_json(&text)
    }

    pub async fn user_fresh_releases(
        &self,
        username: &str,
        days: u16,
        sort: &str,
    ) -> Result<Vec<FreshRelease>, ListenBrainzError> {
        let trimmed = username.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let days = days.clamp(1, 90).to_string();
        let url = Self::lb_url(&["user", trimmed, "fresh_releases"])?;
        let resp = self
            .http
            .get(url)
            .query(&[
                ("days", days.as_str()),
                ("sort", sort),
                ("past", "true"),
                ("future", "false"),
            ])
            .send()
            .await
            .map_err(|e| ListenBrainzError::Network(e.to_string()))?;
        let text = check_status_and_text(resp).await?;
        parse_fresh_releases_json(&text)
    }

    /// Resolves an artist name to a canonical MusicBrainz Artist MBID.
    pub async fn find_artist_mbid(
        &self,
        artist_name: &str,
    ) -> Result<Option<String>, ListenBrainzError> {
        let trimmed = artist_name.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let escaped = escape_lucene_phrase(trimmed);
        let query = format!("artist:\"{escaped}\"");
        let resp = self
            .http
            .get(format!("{MB_API_BASE}/artist/"))
            .query(&[("query", query.as_str()), ("fmt", "json"), ("limit", "3")])
            .send()
            .await
            .map_err(|e| ListenBrainzError::Network(e.to_string()))?;
        let text = check_status_and_text(resp).await?;
        let parsed: MbArtistSearchResponse =
            serde_json::from_str(&text).map_err(|e| ListenBrainzError::Decode(e.to_string()))?;
        let exact = parsed
            .artists
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(trimmed));
        let chosen = exact.or_else(|| parsed.artists.iter().max_by_key(|a| a.score));
        Ok(chosen.map(|a| a.id.clone()))
    }

    pub async fn artist_top_recordings(
        &self,
        artist_mbid: &str,
    ) -> Result<Vec<TopRecording>, ListenBrainzError> {
        let url = Self::lb_url(&[
            "popularity",
            "top-recordings-for-artist",
            artist_mbid.trim(),
        ])?;
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| ListenBrainzError::Network(e.to_string()))?;
        let text = check_status_and_text(resp).await?;
        parse_top_recordings_json(&text)
    }

    pub async fn artist_radio(
        &self,
        artist_mbid: &str,
        mode: &str,
        max_similar_artists: u8,
    ) -> Result<(Vec<SimilarArtist>, Vec<LbRadioTrack>), ListenBrainzError> {
        self.artist_radio_with_popularity(artist_mbid, mode, max_similar_artists, 0, 100)
            .await
    }

    pub async fn artist_radio_with_popularity(
        &self,
        artist_mbid: &str,
        mode: &str,
        max_similar_artists: u8,
        pop_begin: u8,
        pop_end: u8,
    ) -> Result<(Vec<SimilarArtist>, Vec<LbRadioTrack>), ListenBrainzError> {
        let url = Self::lb_url(&["lb-radio", "artist", artist_mbid.trim()])?;
        let max_sim = max_similar_artists.clamp(1, 25).to_string();
        let begin = pop_begin.min(100);
        let end = pop_end.min(100).max(begin);
        let begin_s = begin.to_string();
        let end_s = end.to_string();
        let resp = self
            .http
            .get(url)
            .query(&[
                ("mode", mode),
                ("max_similar_artists", max_sim.as_str()),
                ("max_recordings_per_artist", "3"),
                ("pop_begin", begin_s.as_str()),
                ("pop_end", end_s.as_str()),
            ])
            .send()
            .await
            .map_err(|e| ListenBrainzError::Network(e.to_string()))?;
        let text = check_status_and_text(resp).await?;
        parse_lb_radio_json(&text)
    }

    pub async fn recording_names(
        &self,
        mbids: &[&str],
    ) -> Result<BTreeMap<String, String>, ListenBrainzError> {
        let mut clean: Vec<&str> = Vec::new();
        for mbid in mbids.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            if !clean.contains(&mbid) {
                clean.push(mbid);
            }
        }
        let mut out = BTreeMap::new();
        for chunk in clean.chunks(50) {
            let joined = chunk.join(",");
            let url = format!("{LB_API_BASE}/metadata/recording/");
            let resp = self
                .http
                .get(&url)
                .query(&[("recording_mbids", joined.as_str())])
                .send()
                .await
                .map_err(|e| ListenBrainzError::Network(e.to_string()))?;
            let text = check_status_and_text(resp).await?;
            out.extend(parse_recording_metadata_names(&text)?);
        }
        Ok(out)
    }

    pub async fn user_created_for_playlists(
        &self,
        username: &str,
    ) -> Result<Vec<CreatedForPlaylist>, ListenBrainzError> {
        let trimmed = username.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let url = Self::lb_url(&["user", trimmed, "playlists", "createdfor"])?;
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| ListenBrainzError::Network(e.to_string()))?;
        let text = check_status_and_text(resp).await?;
        parse_created_for_json(&text)
    }

    pub async fn playlist_tracks(
        &self,
        identifier_or_mbid: &str,
    ) -> Result<Vec<CreatedForTrack>, ListenBrainzError> {
        let Some(mbid) = extract_playlist_mbid(identifier_or_mbid) else {
            return Ok(Vec::new());
        };
        let url = Self::lb_url(&["playlist", mbid])?;
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| ListenBrainzError::Network(e.to_string()))?;
        let text = check_status_and_text(resp).await?;
        parse_jspf_playlist_tracks(&text)
    }
}

fn escape_lucene_phrase(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\\' | '"') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

pub fn extract_playlist_mbid(identifier: &str) -> Option<&str> {
    let trimmed = identifier.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_query = trimmed
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/');
    let seg = without_query.rsplit('/').next()?.trim();
    let is_safe_id = !seg.is_empty()
        && seg.len() <= 64
        && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    is_safe_id.then_some(seg)
}

impl Default for ListenBrainzClient {
    fn default() -> Self {
        Self::new()
    }
}

async fn check_status_and_text(resp: reqwest::Response) -> Result<String, ListenBrainzError> {
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| ListenBrainzError::Network(e.to_string()))?;
    if !status.is_success() {
        return Err(ListenBrainzError::Http {
            status: status.as_u16(),
            message: body,
        });
    }
    Ok(body)
}

pub fn parse_fresh_releases_json(raw: &str) -> Result<Vec<FreshRelease>, ListenBrainzError> {
    let env: FreshReleasesEnvelope =
        serde_json::from_str(raw).map_err(|e| ListenBrainzError::Decode(e.to_string()))?;
    Ok(env.payload.releases)
}

pub fn parse_top_recordings_json(raw: &str) -> Result<Vec<TopRecording>, ListenBrainzError> {
    let value: Value =
        serde_json::from_str(raw).map_err(|e| ListenBrainzError::Decode(e.to_string()))?;
    let array = value
        .as_array()
        .or_else(|| value.get("payload").and_then(Value::as_array))
        .ok_or_else(|| ListenBrainzError::Decode("expected array of top recordings".into()))?;
    let mut out = Vec::with_capacity(array.len());
    for item in array {
        let rec: TopRecording = serde_json::from_value(item.clone())
            .map_err(|e| ListenBrainzError::Decode(e.to_string()))?;
        if !rec.recording_name.is_empty() {
            out.push(rec);
        }
    }
    Ok(out)
}

pub fn parse_jspf_playlist_tracks(raw: &str) -> Result<Vec<CreatedForTrack>, ListenBrainzError> {
    let value: Value =
        serde_json::from_str(raw).map_err(|e| ListenBrainzError::Decode(e.to_string()))?;
    let pl = value.get("playlist").unwrap_or(&value);
    let Some(items) = pl.get("track").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_owned();
        let artist = item
            .get("creator")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_owned();
        if title.is_empty() || artist.is_empty() {
            continue;
        }
        let album = item
            .get("album")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_owned();
        let recording_mbid = extract_recording_mbid(item.get("identifier")).unwrap_or_default();
        out.push(CreatedForTrack {
            title,
            artist,
            album,
            recording_mbid,
        });
    }
    Ok(out)
}

fn extract_recording_mbid(identifier: Option<&Value>) -> Option<String> {
    let extract_one = |s: &str| -> Option<String> {
        let clean = s.trim().trim_end_matches('/');
        if clean.is_empty() {
            return None;
        }
        if let Some((_, tail)) = clean.rsplit_once("/recording/") {
            let seg = tail.split(['/', '?', '#']).next().unwrap_or("").trim();
            if !seg.is_empty() {
                return Some(seg.to_owned());
            }
        }
        None
    };
    match identifier {
        Some(Value::String(s)) => extract_one(s),
        Some(Value::Array(arr)) => arr.iter().filter_map(Value::as_str).find_map(extract_one),
        _ => None,
    }
}

pub fn parse_lb_radio_json(
    raw: &str,
) -> Result<(Vec<SimilarArtist>, Vec<LbRadioTrack>), ListenBrainzError> {
    let value: Value =
        serde_json::from_str(raw).map_err(|e| ListenBrainzError::Decode(e.to_string()))?;
    let payload = value.get("payload").unwrap_or(&value);
    let obj = payload
        .as_object()
        .ok_or_else(|| ListenBrainzError::Decode("expected LB radio map payload".into()))?;

    let mut artists_map: BTreeMap<String, SimilarArtist> = BTreeMap::new();
    let mut tracks = Vec::new();

    for (mbid, entries_val) in obj {
        let Some(entries) = entries_val.as_array() else {
            continue;
        };
        for entry in entries {
            let recording_mbid = entry
                .get("recording_mbid")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let recording_name = entry
                .get("recording_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let similar_artist_mbid = entry
                .get("similar_artist_mbid")
                .and_then(Value::as_str)
                .unwrap_or(mbid)
                .to_owned();
            let similar_artist_name = entry
                .get("similar_artist_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let listen_count = entry
                .get("total_listen_count")
                .and_then(Value::as_u64)
                .unwrap_or(0);

            if !similar_artist_name.is_empty() {
                artists_map
                    .entry(similar_artist_mbid.clone())
                    .and_modify(|a| {
                        a.total_listen_count = a.total_listen_count.max(listen_count);
                    })
                    .or_insert_with(|| SimilarArtist {
                        mbid: similar_artist_mbid.clone(),
                        name: similar_artist_name.clone(),
                        total_listen_count: listen_count,
                    });
            }
            if !similar_artist_name.is_empty()
                && (!recording_name.is_empty() || !recording_mbid.is_empty())
            {
                tracks.push(LbRadioTrack {
                    recording_mbid,
                    recording_name,
                    similar_artist_mbid,
                    similar_artist_name,
                    total_listen_count: listen_count,
                });
            }
        }
    }

    let mut artists: Vec<SimilarArtist> = artists_map.into_values().collect();
    artists.sort_by_key(|a| std::cmp::Reverse(a.total_listen_count));
    Ok((artists, tracks))
}

pub fn parse_recording_metadata_names(
    raw: &str,
) -> Result<BTreeMap<String, String>, ListenBrainzError> {
    let value: Value =
        serde_json::from_str(raw).map_err(|e| ListenBrainzError::Decode(e.to_string()))?;
    let obj = value
        .as_object()
        .ok_or_else(|| ListenBrainzError::Decode("expected recording metadata map".into()))?;
    let mut names = BTreeMap::new();
    for (mbid, entry) in obj {
        if let Some(name) = entry
            .get("recording")
            .and_then(|r| r.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|n| !n.is_empty())
        {
            names.insert(mbid.clone(), name.to_owned());
        }
    }
    Ok(names)
}

pub fn parse_created_for_json(raw: &str) -> Result<Vec<CreatedForPlaylist>, ListenBrainzError> {
    let value: Value =
        serde_json::from_str(raw).map_err(|e| ListenBrainzError::Decode(e.to_string()))?;
    let playlists = value
        .get("playlists")
        .and_then(Value::as_array)
        .ok_or_else(|| ListenBrainzError::Decode("expected playlists array".into()))?;
    let mut out = Vec::new();
    for item in playlists {
        let p = item.get("playlist").unwrap_or(item);
        let title = p
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if title.is_empty() {
            continue;
        }
        out.push(CreatedForPlaylist {
            identifier: p
                .get("identifier")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            title,
            annotation: p
                .get("annotation")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            creator: p
                .get("creator")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            date: p
                .get("date")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fresh_releases_payload() {
        let json = r#"{
            "payload": {
                "releases": [
                    {
                        "release_name": "Hypernova",
                        "artist_credit_name": "Nora Synth",
                        "release_date": "2026-12-12",
                        "release_mbid": "rel-1",
                        "listen_count": 420
                    }
                ]
            }
        }"#;
        let releases = parse_fresh_releases_json(json).unwrap();
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].release_name, "Hypernova");
        assert_eq!(releases[0].artist_credit_name, "Nora Synth");

        let user_json = r#"{
            "payload": {
                "releases": [
                    {
                        "release_name": "Clancy",
                        "artist_credit_name": "Twenty One Pilots",
                        "release_date": "2026-12-10",
                        "release_mbid": "rel-user-1"
                    }
                ],
                "user_id": "tester"
            }
        }"#;
        let user_releases = parse_fresh_releases_json(user_json).unwrap();
        assert_eq!(user_releases.len(), 1);
        assert_eq!(user_releases[0].release_name, "Clancy");
        assert_eq!(user_releases[0].artist_credit_name, "Twenty One Pilots");
    }

    #[test]
    fn parses_top_recordings_and_lb_radio_payloads() {
        let top_json = r#"[
            {
                "recording_mbid": "rec-1",
                "recording_name": "Everything In Its Right Place",
                "artist_name": "Radiohead",
                "release_name": "Kid A",
                "total_listen_count": 500000,
                "total_user_count": 90000
            }
        ]"#;
        let recs = parse_top_recordings_json(top_json).unwrap();
        assert_eq!(recs[0].recording_name, "Everything In Its Right Place");

        let radio_json = r#"{
            "payload": {
                "mbid-a": [
                    {
                        "recording_mbid": "r1",
                        "recording_name": "Teardrop",
                        "similar_artist_mbid": "mbid-a",
                        "similar_artist_name": "Massive Attack",
                        "total_listen_count": 300000
                    }
                ],
                "mbid-b": [
                    {
                        "recording_mbid": "r2",
                        "recording_name": "Glory Box",
                        "similar_artist_mbid": "mbid-b",
                        "similar_artist_name": "Portishead",
                        "total_listen_count": 200000
                    }
                ]
            }
        }"#;
        let (artists, tracks) = parse_lb_radio_json(radio_json).unwrap();
        assert_eq!(artists.len(), 2);
        assert_eq!(artists[0].name, "Massive Attack");
        assert_eq!(tracks.len(), 2);
    }

    #[test]
    fn parses_created_for_playlists_payload() {
        let json = r#"{
            "playlists": [
                {
                    "playlist": {
                        "identifier": "https://listenbrainz.org/playlist/abc",
                        "title": "Weekly Exploration for tester",
                        "annotation": "Fresh picks",
                        "creator": "listenbrainz",
                        "date": "2026-12-14T00:00:00+00:00"
                    }
                }
            ]
        }"#;
        let lists = parse_created_for_json(json).unwrap();
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0].title, "Weekly Exploration for tester");
    }

    #[test]
    fn parses_recording_metadata_names_payload() {
        let json = r#"{
            "mbid-1": { "recording": { "name": "Papercut", "length": 184000 } },
            "mbid-2": { "recording": { "name": "" } },
            "mbid-3": {}
        }"#;
        let names = parse_recording_metadata_names(json).unwrap();
        assert_eq!(names.len(), 1);
        assert_eq!(names.get("mbid-1").map(String::as_str), Some("Papercut"));
    }

    #[test]
    fn parses_jspf_playlist_tracks_and_extracts_mbid() {
        assert_eq!(
            extract_playlist_mbid("https://listenbrainz.org/playlist/1111-2222-3333/"),
            Some("1111-2222-3333")
        );
        assert_eq!(extract_playlist_mbid("bare-mbid"), Some("bare-mbid"));
        assert_eq!(extract_playlist_mbid("   "), None);

        let jspf = r#"{
            "playlist": {
                "title": "Weekly Exploration",
                "track": [
                    {
                        "title": "Nude",
                        "creator": "Radiohead",
                        "album": "In Rainbows",
                        "identifier": ["https://musicbrainz.org/recording/rec-mbid-1"]
                    },
                    {
                        "title": "Missing Artist",
                        "creator": ""
                    }
                ]
            }
        }"#;
        let tracks = parse_jspf_playlist_tracks(jspf).unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "Nude");
        assert_eq!(tracks[0].artist, "Radiohead");
        assert_eq!(tracks[0].album, "In Rainbows");
        assert_eq!(tracks[0].recording_mbid, "rec-mbid-1");
    }
}
