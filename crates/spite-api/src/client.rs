use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{ETAG, HeaderMap, IF_NONE_MATCH, RETRY_AFTER};
use reqwest::{Client, Method, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use thiserror::Error;

use crate::auth::SpotifyAuth;
use crate::models::{
    Album, Artist, ConnectDevice, ConnectPlayerState, CursorPaging, DevicesResponse,
    FollowedArtistsResponse, Paging, PlayHistoryItem, Playlist, PlaylistTrackItem, SavedAlbum,
    SavedTrack, SearchResults, SimpleAlbum, SimplePlaylist, SimpleTrack, SnapshotResponse, Track,
    UserProfile,
};

const API_BASE: &str = "https://api.spotify.com/v1";
const MAX_RETRY_AFTER_SECS: u64 = 10;
const MAX_RATE_LIMIT_RETRIES: u8 = 2;

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("Spotify Web API is not signed in.")]
    NotAuthenticated,
    #[error("Spotify rate limit reached; retry in {retry_after_secs}s.")]
    RateLimited { retry_after_secs: u64 },
    #[error("Spotify API error ({status}): {message}")]
    Http { status: u16, message: String },
    #[error("network error talking to Spotify Web API: {0}")]
    Network(String),
    #[error("could not decode Spotify API response: {0}")]
    Decode(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeRange {
    ShortTerm,
    MediumTerm,
    LongTerm,
}

impl TimeRange {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ShortTerm => "short_term",
            Self::MediumTerm => "medium_term",
            Self::LongTerm => "long_term",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchType {
    Track,
    Album,
    Artist,
    Playlist,
}

impl SearchType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Artist => "artist",
            Self::Playlist => "playlist",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConditionalResponse<T> {
    Modified { data: T, etag: Option<String> },
    NotModified,
}

/// Spotify Feb 2026 Dev Mode capped `/search` to a maximum of 10 items per page.
pub fn clamp_search_limit(limit: u32) -> u32 {
    limit.clamp(1, 10)
}

pub fn parse_retry_after(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
}

/// Async client for the Official Spotify Web API (post-February 2026 Dev Mode endpoints).
pub struct SpotifyApiClient {
    http: Client,
    auth: Arc<SpotifyAuth>,
    base_url: String,
}

impl SpotifyApiClient {
    pub fn new(auth: Arc<SpotifyAuth>) -> Arc<Self> {
        let http = Client::builder()
            .user_agent("spite-fy/0.2.0")
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| Client::new());
        Arc::new(Self {
            http,
            auth,
            base_url: API_BASE.to_owned(),
        })
    }

    #[cfg(test)]
    pub(crate) fn with_base_url(auth: Arc<SpotifyAuth>, base_url: String) -> Arc<Self> {
        Arc::new(Self {
            http: Client::new(),
            auth,
            base_url,
        })
    }

    pub fn auth(&self) -> &Arc<SpotifyAuth> {
        &self.auth
    }

    // -----------------------------------------------------------------------
    // User & Personal Top/History
    // -----------------------------------------------------------------------

    pub async fn me(&self) -> Result<UserProfile, ApiError> {
        self.get_json("/me", &[]).await
    }

    pub async fn top_tracks(
        &self,
        range: TimeRange,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<Track>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            "/me/top/tracks",
            &[
                ("time_range", range.as_str()),
                ("limit", &limit_str),
                ("offset", &offset_str),
            ],
        )
        .await
    }

    pub async fn top_artists(
        &self,
        range: TimeRange,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<Artist>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            "/me/top/artists",
            &[
                ("time_range", range.as_str()),
                ("limit", &limit_str),
                ("offset", &offset_str),
            ],
        )
        .await
    }

    pub async fn recently_played(&self, limit: u32) -> Result<CursorPaging<PlayHistoryItem>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        self.get_json("/me/player/recently-played", &[("limit", &limit_str)])
            .await
    }

    // -----------------------------------------------------------------------
    // Search (clamped to <= 10 per request for Feb 2026 Dev Mode)
    // -----------------------------------------------------------------------

    pub async fn search(
        &self,
        query: &str,
        types: &[SearchType],
        limit: u32,
        offset: u32,
    ) -> Result<SearchResults, ApiError> {
        let type_param = if types.is_empty() {
            "track,album,artist,playlist".to_owned()
        } else {
            types
                .iter()
                .map(|t| t.as_str())
                .collect::<Vec<_>>()
                .join(",")
        };
        let limit_str = clamp_search_limit(limit).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            "/search",
            &[
                ("q", query),
                ("type", &type_param),
                ("limit", &limit_str),
                ("offset", &offset_str),
            ],
        )
        .await
    }

    /// Paginates Spotify `/search` in pages of 10 until `max_items` tracks are collected.
    pub async fn search_tracks_paginated(
        &self,
        query: &str,
        max_items: usize,
    ) -> Result<Vec<Track>, ApiError> {
        let mut tracks = Vec::new();
        let mut offset = 0_u32;
        while tracks.len() < max_items {
            let page = self
                .search(query, &[SearchType::Track], 10, offset)
                .await?;
            let Some(paging) = page.tracks else {
                break;
            };
            let count = paging.items.len();
            if count == 0 {
                break;
            }
            tracks.extend(paging.items);
            if paging.next.is_none() || count < 10 {
                break;
            }
            offset = offset.saturating_add(10);
        }
        tracks.truncate(max_items);
        Ok(tracks)
    }

    // -----------------------------------------------------------------------
    // Individual Catalog Fetches (batch /albums and /artists removed in 2026)
    // -----------------------------------------------------------------------

    pub async fn track(&self, id: &str) -> Result<Track, ApiError> {
        self.get_json(&format!("/tracks/{id}"), &[]).await
    }

    pub async fn album(&self, id: &str) -> Result<Album, ApiError> {
        self.get_json(&format!("/albums/{id}"), &[]).await
    }

    pub async fn album_tracks(
        &self,
        id: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<SimpleTrack>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            &format!("/albums/{id}/tracks"),
            &[("limit", &limit_str), ("offset", &offset_str)],
        )
        .await
    }

    pub async fn artist(&self, id: &str) -> Result<Artist, ApiError> {
        self.get_json(&format!("/artists/{id}"), &[]).await
    }

    pub async fn artist_albums(
        &self,
        id: &str,
        include_groups: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<SimpleAlbum>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            &format!("/artists/{id}/albums"),
            &[
                ("include_groups", include_groups),
                ("limit", &limit_str),
                ("offset", &offset_str),
            ],
        )
        .await
    }

    // -----------------------------------------------------------------------
    // Library & Follows
    // -----------------------------------------------------------------------

    pub async fn saved_tracks(&self, limit: u32, offset: u32) -> Result<Paging<SavedTrack>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            "/me/tracks",
            &[("limit", &limit_str), ("offset", &offset_str)],
        )
        .await
    }

    pub async fn check_saved_tracks(&self, ids: &[&str]) -> Result<Vec<bool>, ApiError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let joined = ids.join(",");
        self.get_json("/me/tracks/contains", &[("ids", &joined)])
            .await
    }

    pub async fn save_tracks(&self, ids: &[&str]) -> Result<(), ApiError> {
        if ids.is_empty() {
            return Ok(());
        }
        let body = json!({ "ids": ids });
        self.send_empty(Method::PUT, "/me/tracks", &[], Some(&body))
            .await
    }

    pub async fn remove_tracks(&self, ids: &[&str]) -> Result<(), ApiError> {
        if ids.is_empty() {
            return Ok(());
        }
        let body = json!({ "ids": ids });
        self.send_empty(Method::DELETE, "/me/tracks", &[], Some(&body))
            .await
    }

    pub async fn saved_albums(&self, limit: u32, offset: u32) -> Result<Paging<SavedAlbum>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            "/me/albums",
            &[("limit", &limit_str), ("offset", &offset_str)],
        )
        .await
    }

    pub async fn save_albums(&self, ids: &[&str]) -> Result<(), ApiError> {
        if ids.is_empty() {
            return Ok(());
        }
        let body = json!({ "ids": ids });
        self.send_empty(Method::PUT, "/me/albums", &[], Some(&body))
            .await
    }

    pub async fn remove_albums(&self, ids: &[&str]) -> Result<(), ApiError> {
        if ids.is_empty() {
            return Ok(());
        }
        let body = json!({ "ids": ids });
        self.send_empty(Method::DELETE, "/me/albums", &[], Some(&body))
            .await
    }

    pub async fn followed_artists(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<CursorPaging<Artist>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        let mut params = vec![("type", "artist"), ("limit", limit_str.as_str())];
        if let Some(cursor) = after.filter(|s| !s.is_empty()) {
            params.push(("after", cursor));
        }
        let resp: FollowedArtistsResponse = self.get_json("/me/following", &params).await?;
        Ok(resp.artists)
    }

    pub async fn check_following_artists(&self, ids: &[&str]) -> Result<Vec<bool>, ApiError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let joined = ids.join(",");
        self.get_json(
            "/me/following/contains",
            &[("type", "artist"), ("ids", &joined)],
        )
        .await
    }

    pub async fn follow_artists(&self, ids: &[&str]) -> Result<(), ApiError> {
        if ids.is_empty() {
            return Ok(());
        }
        let joined = ids.join(",");
        self.send_empty(
            Method::PUT,
            "/me/following",
            &[("type", "artist"), ("ids", &joined)],
            None::<&Value>,
        )
        .await
    }

    pub async fn unfollow_artists(&self, ids: &[&str]) -> Result<(), ApiError> {
        if ids.is_empty() {
            return Ok(());
        }
        let joined = ids.join(",");
        self.send_empty(
            Method::DELETE,
            "/me/following",
            &[("type", "artist"), ("ids", &joined)],
            None::<&Value>,
        )
        .await
    }

    // -----------------------------------------------------------------------
    // Playlists (Full CRUD + ETag Conditional Read)
    // -----------------------------------------------------------------------

    pub async fn my_playlists(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<SimplePlaylist>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            "/me/playlists",
            &[("limit", &limit_str), ("offset", &offset_str)],
        )
        .await
    }

    pub async fn playlist_conditional(
        &self,
        id: &str,
        if_none_match: Option<&str>,
    ) -> Result<ConditionalResponse<Playlist>, ApiError> {
        self.get_json_conditional(&format!("/playlists/{id}"), &[], if_none_match)
            .await
    }

    pub async fn playlist(&self, id: &str) -> Result<Playlist, ApiError> {
        self.get_json(&format!("/playlists/{id}"), &[]).await
    }

    pub async fn playlist_items(
        &self,
        id: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<PlaylistTrackItem>, ApiError> {
        let limit_str = limit.clamp(1, 100).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            &format!("/playlists/{id}/tracks"),
            &[("limit", &limit_str), ("offset", &offset_str)],
        )
        .await
    }

    pub async fn create_playlist(
        &self,
        user_id: &str,
        name: &str,
        description: Option<&str>,
        public: bool,
    ) -> Result<Playlist, ApiError> {
        let body = json!({
            "name": name,
            "description": description.unwrap_or(""),
            "public": public,
        });
        self.send_json(
            Method::POST,
            &format!("/users/{user_id}/playlists"),
            &[],
            Some(&body),
        )
        .await
    }

    pub async fn update_playlist_details(
        &self,
        id: &str,
        name: Option<&str>,
        description: Option<&str>,
        public: Option<bool>,
    ) -> Result<(), ApiError> {
        let mut obj = serde_json::Map::new();
        if let Some(n) = name {
            obj.insert("name".to_owned(), Value::String(n.to_owned()));
        }
        if let Some(d) = description {
            obj.insert("description".to_owned(), Value::String(d.to_owned()));
        }
        if let Some(p) = public {
            obj.insert("public".to_owned(), Value::Bool(p));
        }
        let body = Value::Object(obj);
        self.send_empty(Method::PUT, &format!("/playlists/{id}"), &[], Some(&body))
            .await
    }

    pub async fn add_playlist_items(
        &self,
        id: &str,
        uris: &[&str],
        position: Option<u32>,
    ) -> Result<SnapshotResponse, ApiError> {
        let mut obj = serde_json::Map::new();
        obj.insert("uris".to_owned(), json!(uris));
        if let Some(pos) = position {
            obj.insert("position".to_owned(), json!(pos));
        }
        let body = Value::Object(obj);
        self.send_json(
            Method::POST,
            &format!("/playlists/{id}/tracks"),
            &[],
            Some(&body),
        )
        .await
    }

    pub async fn remove_playlist_items(
        &self,
        id: &str,
        uris: &[&str],
        snapshot_id: Option<&str>,
    ) -> Result<SnapshotResponse, ApiError> {
        let tracks: Vec<Value> = uris.iter().map(|u| json!({ "uri": u })).collect();
        let mut obj = serde_json::Map::new();
        obj.insert("tracks".to_owned(), Value::Array(tracks));
        if let Some(snap) = snapshot_id {
            obj.insert("snapshot_id".to_owned(), Value::String(snap.to_owned()));
        }
        let body = Value::Object(obj);
        self.send_json(
            Method::DELETE,
            &format!("/playlists/{id}/tracks"),
            &[],
            Some(&body),
        )
        .await
    }

    pub async fn reorder_playlist_items(
        &self,
        id: &str,
        range_start: u32,
        insert_before: u32,
        range_length: u32,
        snapshot_id: Option<&str>,
    ) -> Result<SnapshotResponse, ApiError> {
        let mut obj = serde_json::Map::new();
        obj.insert("range_start".to_owned(), json!(range_start));
        obj.insert("insert_before".to_owned(), json!(insert_before));
        obj.insert("range_length".to_owned(), json!(range_length));
        if let Some(snap) = snapshot_id {
            obj.insert("snapshot_id".to_owned(), Value::String(snap.to_owned()));
        }
        let body = Value::Object(obj);
        self.send_json(
            Method::PUT,
            &format!("/playlists/{id}/tracks"),
            &[],
            Some(&body),
        )
        .await
    }

    pub async fn follow_playlist(&self, id: &str, public: bool) -> Result<(), ApiError> {
        let body = json!({ "public": public });
        self.send_empty(
            Method::PUT,
            &format!("/playlists/{id}/followers"),
            &[],
            Some(&body),
        )
        .await
    }

    pub async fn unfollow_playlist(&self, id: &str) -> Result<(), ApiError> {
        self.send_empty(
            Method::DELETE,
            &format!("/playlists/{id}/followers"),
            &[],
            None::<&Value>,
        )
        .await
    }

    // -----------------------------------------------------------------------
    // Spotify Connect Discovery & Remote Control
    // -----------------------------------------------------------------------

    pub async fn devices(&self) -> Result<Vec<ConnectDevice>, ApiError> {
        let resp: DevicesResponse = self.get_json("/me/player/devices", &[]).await?;
        Ok(resp.devices)
    }

    pub async fn player_state(&self) -> Result<Option<ConnectPlayerState>, ApiError> {
        self.get_optional_json("/me/player", &[]).await
    }

    pub async fn transfer_playback(&self, device_id: &str, play: bool) -> Result<(), ApiError> {
        let body = json!({
            "device_ids": [device_id],
            "play": play,
        });
        self.send_empty(Method::PUT, "/me/player", &[], Some(&body))
            .await
    }

    pub async fn remote_play(
        &self,
        device_id: Option<&str>,
        context_uri: Option<&str>,
        uris: Option<&[&str]>,
        position_ms: Option<u32>,
    ) -> Result<(), ApiError> {
        let mut obj = serde_json::Map::new();
        if let Some(ctx) = context_uri {
            obj.insert("context_uri".to_owned(), json!(ctx));
        }
        if let Some(list) = uris {
            obj.insert("uris".to_owned(), json!(list));
        }
        if let Some(pos) = position_ms {
            obj.insert("position_ms".to_owned(), json!(pos));
        }
        let body = Value::Object(obj);
        let params: Vec<(&str, &str)> = device_id
            .map(|id| vec![("device_id", id)])
            .unwrap_or_default();
        self.send_empty(Method::PUT, "/me/player/play", &params, Some(&body))
            .await
    }

    pub async fn remote_pause(&self, device_id: Option<&str>) -> Result<(), ApiError> {
        let params: Vec<(&str, &str)> = device_id
            .map(|id| vec![("device_id", id)])
            .unwrap_or_default();
        self.send_empty(Method::PUT, "/me/player/pause", &params, None::<&Value>)
            .await
    }

    pub async fn remote_next(&self, device_id: Option<&str>) -> Result<(), ApiError> {
        let params: Vec<(&str, &str)> = device_id
            .map(|id| vec![("device_id", id)])
            .unwrap_or_default();
        self.send_empty(Method::POST, "/me/player/next", &params, None::<&Value>)
            .await
    }

    pub async fn remote_prev(&self, device_id: Option<&str>) -> Result<(), ApiError> {
        let params: Vec<(&str, &str)> = device_id
            .map(|id| vec![("device_id", id)])
            .unwrap_or_default();
        self.send_empty(Method::POST, "/me/player/previous", &params, None::<&Value>)
            .await
    }

    pub async fn remote_seek(
        &self,
        device_id: Option<&str>,
        position_ms: u32,
    ) -> Result<(), ApiError> {
        let pos_str = position_ms.to_string();
        let mut params = vec![("position_ms", pos_str.as_str())];
        if let Some(id) = device_id {
            params.push(("device_id", id));
        }
        self.send_empty(Method::PUT, "/me/player/seek", &params, None::<&Value>)
            .await
    }

    pub async fn remote_volume(
        &self,
        device_id: Option<&str>,
        volume_percent: u8,
    ) -> Result<(), ApiError> {
        let vol_str = volume_percent.min(100).to_string();
        let mut params = vec![("volume_percent", vol_str.as_str())];
        if let Some(id) = device_id {
            params.push(("device_id", id));
        }
        self.send_empty(Method::PUT, "/me/player/volume", &params, None::<&Value>)
            .await
    }

    pub async fn remote_shuffle(
        &self,
        device_id: Option<&str>,
        state: bool,
    ) -> Result<(), ApiError> {
        let state_str = if state { "true" } else { "false" };
        let mut params = vec![("state", state_str)];
        if let Some(id) = device_id {
            params.push(("device_id", id));
        }
        self.send_empty(Method::PUT, "/me/player/shuffle", &params, None::<&Value>)
            .await
    }

    pub async fn remote_repeat(
        &self,
        device_id: Option<&str>,
        state: &str,
    ) -> Result<(), ApiError> {
        let mut params = vec![("state", state)];
        if let Some(id) = device_id {
            params.push(("device_id", id));
        }
        self.send_empty(Method::PUT, "/me/player/repeat", &params, None::<&Value>)
            .await
    }

    pub async fn remote_add_to_queue(
        &self,
        device_id: Option<&str>,
        uri: &str,
    ) -> Result<(), ApiError> {
        let mut params = vec![("uri", uri)];
        if let Some(id) = device_id {
            params.push(("device_id", id));
        }
        self.send_empty(Method::POST, "/me/player/queue", &params, None::<&Value>)
            .await
    }

    // -----------------------------------------------------------------------
    // Internal HTTP Transport with 401 Refresh & 429 Backoff
    // -----------------------------------------------------------------------

    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ApiError> {
        self.send_json(Method::GET, path, query, None::<&Value>)
            .await
    }

    async fn get_optional_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Option<T>, ApiError> {
        let resp = self
            .execute(Method::GET, path, query, None::<&Value>, None)
            .await?;
        if resp.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        let parsed = resp
            .json::<T>()
            .await
            .map_err(|e| ApiError::Decode(e.to_string()))?;
        Ok(Some(parsed))
    }

    async fn get_json_conditional<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
        if_none_match: Option<&str>,
    ) -> Result<ConditionalResponse<T>, ApiError> {
        let resp = self
            .execute(Method::GET, path, query, None::<&Value>, if_none_match)
            .await?;
        if resp.status() == StatusCode::NOT_MODIFIED {
            return Ok(ConditionalResponse::NotModified);
        }
        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let data = resp
            .json::<T>()
            .await
            .map_err(|e| ApiError::Decode(e.to_string()))?;
        Ok(ConditionalResponse::Modified { data, etag })
    }

    async fn send_json<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&B>,
    ) -> Result<T, ApiError> {
        let resp = self.execute(method, path, query, body, None).await?;
        resp.json::<T>()
            .await
            .map_err(|e| ApiError::Decode(e.to_string()))
    }

    async fn send_empty<B: Serialize + Sync>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&B>,
    ) -> Result<(), ApiError> {
        let _ = self.execute(method, path, query, body, None).await?;
        Ok(())
    }

    async fn execute<B: Serialize + Sync>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&B>,
        if_none_match: Option<&str>,
    ) -> Result<reqwest::Response, ApiError> {
        let url = format!("{}{}", self.base_url.trim_end_matches('/'), path);
        let mut refreshed_after_401 = false;
        let mut rate_limit_retries = 0_u8;

        loop {
            let token = self
                .auth
                .access_token(refreshed_after_401)
                .await
                .map_err(|_| ApiError::NotAuthenticated)?;
            let mut req = self.http.request(method.clone(), &url).bearer_auth(&token);
            if !query.is_empty() {
                req = req.query(query);
            }
            if let Some(etag) = if_none_match {
                req = req.header(IF_NONE_MATCH, etag);
            }
            if let Some(payload) = body {
                req = req.json(payload);
            }
            let resp = req
                .send()
                .await
                .map_err(|e| ApiError::Network(e.to_string()))?;
            let status = resp.status();

            if status == StatusCode::UNAUTHORIZED && !refreshed_after_401 {
                refreshed_after_401 = true;
                continue;
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = parse_retry_after(resp.headers()).unwrap_or(2);
                if rate_limit_retries < MAX_RATE_LIMIT_RETRIES
                    && retry_after <= MAX_RETRY_AFTER_SECS
                {
                    rate_limit_retries += 1;
                    log::warn!(
                        "Spotify API 429 rate limit on {path}; sleeping {retry_after}s (attempt {rate_limit_retries})"
                    );
                    tokio::time::sleep(Duration::from_secs(retry_after.max(1))).await;
                    continue;
                }
                return Err(ApiError::RateLimited {
                    retry_after_secs: retry_after,
                });
            }
            if status == StatusCode::NO_CONTENT
                || status == StatusCode::NOT_MODIFIED
                || status.is_success()
            {
                return Ok(resp);
            }

            let err_body = resp.text().await.unwrap_or_default();
            let message = extract_spotify_error(&err_body).unwrap_or(err_body);
            return Err(ApiError::Http {
                status: status.as_u16(),
                message,
            });
        }
    }
}

fn extract_spotify_error(body: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    parsed
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn clamps_search_limit_for_dev_mode() {
        assert_eq!(clamp_search_limit(0), 1);
        assert_eq!(clamp_search_limit(5), 5);
        assert_eq!(clamp_search_limit(50), 10);
    }

    #[test]
    fn deserializes_playlist_with_null_item_and_devices() {
        let playlist_json = r#"{
            "id": "pl1",
            "uri": "spotify:playlist:pl1",
            "name": "My Mix",
            "snapshot_id": "snap_1",
            "tracks": {
                "total": 2,
                "items": [
                    { "is_local": false, "track": { "id": "t1", "uri": "spotify:track:t1", "name": "Track One", "duration_ms": 180000 } },
                    { "is_local": false, "track": null }
                ]
            }
        }"#;
        let playlist: Playlist = serde_json::from_str(playlist_json).unwrap();
        assert_eq!(playlist.tracks.items.len(), 2);
        assert!(playlist.tracks.items[0].track.is_some());
        assert!(playlist.tracks.items[1].track.is_none());

        let dev_json = r#"{"devices":[{"id":"d1","is_active":true,"name":"spite-fy","type":"Computer","volume_percent":75,"supports_volume":true}]}"#;
        let devices: DevicesResponse = serde_json::from_str(dev_json).unwrap();
        assert_eq!(devices.devices.len(), 1);
        assert_eq!(devices.devices[0].name, "spite-fy");
    }

    #[tokio::test]
    async fn handles_retry_after_header_parsing() {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, "7".parse().unwrap());
        assert_eq!(parse_retry_after(&headers), Some(7));

        // Verify mock server unauthenticated path cleanly reports NotAuthenticated
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _server = tokio::spawn(async move {
            if let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0_u8; 512];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                    .await;
            }
        });
        let auth = SpotifyAuth::new_in_memory("0123456789abcdef0123456789abcdef");
        let client = SpotifyApiClient::with_base_url(auth, format!("http://{addr}"));
        let res = client.me().await;
        assert!(matches!(res, Err(ApiError::NotAuthenticated)));
    }
}
