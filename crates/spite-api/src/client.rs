use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

use parking_lot::Mutex;
use reqwest::header::{ETAG, HeaderMap, IF_NONE_MATCH, RETRY_AFTER};
use reqwest::{Client, Method, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use thiserror::Error;

use crate::auth::{SpotifyAuth, TokenError};
use crate::models::{
    Album, AlbumsResponse, Artist, ArtistsResponse, ConnectDevice, ConnectPlayerState,
    ConnectQueue, CursorPaging, DevicesResponse, FollowedArtistsResponse, Paging, PlayHistoryItem,
    PlayOffset, Playlist, PlaylistTrackItem, SavedAlbum, SavedTrack, SearchResults, SimpleAlbum,
    SimplePlaylist, SimpleTrack, SnapshotResponse, Track, TracksResponse, UserProfile,
};

const API_BASE: &str = "https://api.spotify.com/v1";
const MAX_RETRY_AFTER_SECS: u64 = 10;
const MAX_RATE_LIMIT_RETRIES: u8 = 3;

#[derive(Clone, Debug, Error)]
pub enum ApiError {
    #[error("Spotify Web API is not signed in.")]
    NotAuthenticated,
    #[error("Spotify rate limit reached; retry in {retry_after_secs}s.")]
    RateLimited { retry_after_secs: u64 },
    #[error(
        "Spotify Personal API quota exceeded{}. Stop calling affected endpoints until the quota resets.",
        retry_after_secs.map(|s| format!(" (retry in {s}s)")).unwrap_or_default()
    )]
    QuotaExceeded {
        retry_after_secs: Option<u64>,
        message: String,
    },
    #[error("Spotify API forbidden (403): {message}. {hint}")]
    Forbidden { message: String, hint: &'static str },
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

/// Spotify Personal OpenAPI spec caps `/search` at 10 items per page.
pub fn clamp_search_limit(limit: u32) -> u32 {
    limit.clamp(1, 10)
}

/// Spotify Personal OpenAPI spec caps `/artists/{id}/albums` at 10 items per page.
pub fn clamp_artist_albums_limit(limit: u32) -> u32 {
    limit.clamp(1, 10)
}

pub fn is_valid_spotify_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn validate_spotify_id<'a>(id: &'a str, kind: &str) -> Result<&'a str, ApiError> {
    let trimmed = id.trim();
    if is_valid_spotify_id(trimmed) {
        Ok(trimmed)
    } else {
        Err(ApiError::Http {
            status: 400,
            message: format!("invalid Spotify {kind} ID"),
        })
    }
}

pub fn to_spotify_uri(kind: &str, id_or_uri: &str) -> String {
    let trimmed = id_or_uri.trim();
    if trimmed.starts_with("spotify:") {
        trimmed.to_owned()
    } else {
        format!("spotify:{kind}:{trimmed}")
    }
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

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct CoalesceKey {
    client_id: String,
    user_id: Option<String>,
    path: String,
    query: Vec<(String, String)>,
    if_none_match: Option<String>,
}

#[derive(Clone, Debug)]
struct CoalescedGet {
    status: u16,
    etag: Option<String>,
    body: Arc<String>,
}

type InFlightGetTx = tokio::sync::broadcast::Sender<Result<CoalescedGet, ApiError>>;

/// Async client for the Official Spotify Web API (Personal-tier OpenAPI spec).
pub struct SpotifyApiClient {
    http: Client,
    auth: Arc<SpotifyAuth>,
    base_url: String,
    quota_blocked_until: Mutex<Option<Instant>>,
    rate_limited_until: Mutex<Option<Instant>>,
    in_flight_gets: Arc<Mutex<HashMap<CoalesceKey, InFlightGetTx>>>,
}

impl SpotifyApiClient {
    pub fn new(auth: Arc<SpotifyAuth>) -> Arc<Self> {
        Self::new_with_proxy(auth, "system", "")
    }

    pub fn new_with_proxy(auth: Arc<SpotifyAuth>, proxy_mode: &str, proxy_url: &str) -> Arc<Self> {
        let http = crate::apply_proxy(
            Client::builder()
                .user_agent("spitefy/0.2.0")
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(20)),
            proxy_mode,
            proxy_url,
        )
        .build()
        .unwrap_or_else(|e| {
            log::error!("SpotifyApiClient HTTP client build failed ({e}); failing closed");
            let mut fc = Client::builder();
            if let Ok(p) = reqwest::Proxy::all("http://127.0.0.1:0") {
                fc = fc.proxy(p);
            }
            fc.build().expect("fail-closed reqwest client")
        });
        Arc::new(Self {
            http,
            auth,
            base_url: API_BASE.to_owned(),
            quota_blocked_until: Mutex::new(None),
            rate_limited_until: Mutex::new(None),
            in_flight_gets: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    #[cfg(test)]
    pub(crate) fn with_base_url(auth: Arc<SpotifyAuth>, base_url: String) -> Arc<Self> {
        Arc::new(Self {
            http: Client::new(),
            auth,
            base_url,
            quota_blocked_until: Mutex::new(None),
            rate_limited_until: Mutex::new(None),
            in_flight_gets: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn auth(&self) -> &Arc<SpotifyAuth> {
        &self.auth
    }

    /// Returns remaining Personal-tier quota cooldown seconds if currently blocked by `429 QUOTA_EXCEEDED`.
    pub fn quota_blocked_remaining_secs(&self) -> Option<u64> {
        let mut blocked = self.quota_blocked_until.lock();
        if let Some(until) = *blocked {
            let now = Instant::now();
            if until > now {
                let wait = until - now;
                return Some(wait.as_secs() + u64::from(wait.subsec_nanos() != 0));
            }
            *blocked = None;
        }
        None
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

    pub async fn recently_played(
        &self,
        limit: u32,
    ) -> Result<CursorPaging<PlayHistoryItem>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        self.get_json("/me/player/recently-played", &[("limit", &limit_str)])
            .await
    }

    // -----------------------------------------------------------------------
    // Search (clamped to <= 10 per request per Personal OpenAPI spec)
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
            let page = self.search(query, &[SearchType::Track], 10, offset).await?;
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
    // Catalog Fetches (single + Personal-spec batch endpoints)
    // Note: Personal quota counts 1 quota unit per requested item on batch endpoints.
    // -----------------------------------------------------------------------

    pub fn reset_account_state(&self) {
        self.in_flight_gets.lock().clear();
        *self.quota_blocked_until.lock() = None;
        *self.rate_limited_until.lock() = None;
    }

    pub async fn track(&self, id: &str) -> Result<Track, ApiError> {
        let id = validate_spotify_id(id, "track")?;
        self.get_json(&format!("/tracks/{id}"), &[]).await
    }

    /// Batch track lookup (`GET /tracks?ids=...`, max 50 IDs/request).
    /// Note: Personal tier counts 1 quota unit per requested item.
    pub async fn tracks(&self, ids: &[&str]) -> Result<Vec<Option<Track>>, ApiError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let unique = dedup_ids(ids);
        let mut by_id: HashMap<String, Track> = HashMap::with_capacity(unique.len());
        for chunk in unique.chunks(50) {
            let joined = chunk.join(",");
            let resp: TracksResponse = self.get_json("/tracks", &[("ids", &joined)]).await?;
            for track in resp.tracks.into_iter().flatten() {
                if !track.id.is_empty() {
                    by_id.insert(track.id.clone(), track);
                }
            }
        }
        Ok(ids.iter().map(|id| by_id.get(*id).cloned()).collect())
    }

    pub async fn album(&self, id: &str) -> Result<Album, ApiError> {
        let id = validate_spotify_id(id, "album")?;
        self.get_json(&format!("/albums/{id}"), &[]).await
    }

    /// Batch album lookup (`GET /albums?ids=...`, max 20 IDs/request).
    /// Note: Personal tier counts 1 quota unit per requested item.
    pub async fn albums(&self, ids: &[&str]) -> Result<Vec<Option<Album>>, ApiError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let unique = dedup_ids(ids);
        let mut by_id: HashMap<String, Album> = HashMap::with_capacity(unique.len());
        for chunk in unique.chunks(20) {
            let joined = chunk.join(",");
            let resp: AlbumsResponse = self.get_json("/albums", &[("ids", &joined)]).await?;
            for album in resp.albums.into_iter().flatten() {
                if !album.id.is_empty() {
                    by_id.insert(album.id.clone(), album);
                }
            }
        }
        Ok(ids.iter().map(|id| by_id.get(*id).cloned()).collect())
    }

    pub async fn album_tracks(
        &self,
        id: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<SimpleTrack>, ApiError> {
        let id = validate_spotify_id(id, "album")?;
        let limit_str = limit.clamp(1, 50).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            &format!("/albums/{id}/tracks"),
            &[("limit", &limit_str), ("offset", &offset_str)],
        )
        .await
    }

    pub async fn artist(&self, id: &str) -> Result<Artist, ApiError> {
        let id = validate_spotify_id(id, "artist")?;
        self.get_json(&format!("/artists/{id}"), &[]).await
    }

    /// Batch artist lookup (`GET /artists?ids=...`, max 50 IDs/request).
    /// Note: Personal tier counts 1 quota unit per requested item.
    pub async fn artists(&self, ids: &[&str]) -> Result<Vec<Option<Artist>>, ApiError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let unique = dedup_ids(ids);
        let mut by_id: HashMap<String, Artist> = HashMap::with_capacity(unique.len());
        for chunk in unique.chunks(50) {
            let joined = chunk.join(",");
            let resp: ArtistsResponse = self.get_json("/artists", &[("ids", &joined)]).await?;
            for artist in resp.artists.into_iter().flatten() {
                if !artist.id.is_empty() {
                    by_id.insert(artist.id.clone(), artist);
                }
            }
        }
        Ok(ids.iter().map(|id| by_id.get(*id).cloned()).collect())
    }

    pub async fn artist_albums(
        &self,
        id: &str,
        include_groups: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<SimpleAlbum>, ApiError> {
        let id = validate_spotify_id(id, "artist")?;
        let limit_str = clamp_artist_albums_limit(limit).to_string();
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
    // Unified Library & Follows (Personal spec `/me/library*` + read endpoints)
    // -----------------------------------------------------------------------

    pub async fn saved_tracks(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<SavedTrack>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            "/me/tracks",
            &[("limit", &limit_str), ("offset", &offset_str)],
        )
        .await
    }

    pub async fn saved_albums(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<SavedAlbum>, ApiError> {
        let limit_str = limit.clamp(1, 50).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            "/me/albums",
            &[("limit", &limit_str), ("offset", &offset_str)],
        )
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

    pub async fn save_library_uris(&self, uris: &[&str]) -> Result<(), ApiError> {
        for chunk in uris.chunks(40) {
            let joined = chunk.join(",");
            self.send_empty(
                Method::PUT,
                "/me/library",
                &[("uris", &joined)],
                None::<&Value>,
            )
            .await?;
        }
        Ok(())
    }

    pub async fn remove_library_uris(&self, uris: &[&str]) -> Result<(), ApiError> {
        for chunk in uris.chunks(40) {
            let joined = chunk.join(",");
            self.send_empty(
                Method::DELETE,
                "/me/library",
                &[("uris", &joined)],
                None::<&Value>,
            )
            .await?;
        }
        Ok(())
    }

    pub async fn check_library_uris(&self, uris: &[&str]) -> Result<Vec<bool>, ApiError> {
        let mut out = Vec::with_capacity(uris.len());
        for chunk in uris.chunks(40) {
            let joined = chunk.join(",");
            let res: Vec<bool> = self
                .get_json("/me/library/contains", &[("uris", &joined)])
                .await?;
            out.extend(res);
        }
        Ok(out)
    }

    pub async fn check_saved_tracks(&self, ids: &[&str]) -> Result<Vec<bool>, ApiError> {
        let uris: Vec<String> = ids.iter().map(|id| to_spotify_uri("track", id)).collect();
        let refs: Vec<&str> = uris.iter().map(String::as_str).collect();
        self.check_library_uris(&refs).await
    }

    pub async fn save_tracks(&self, ids: &[&str]) -> Result<(), ApiError> {
        let uris: Vec<String> = ids.iter().map(|id| to_spotify_uri("track", id)).collect();
        let refs: Vec<&str> = uris.iter().map(String::as_str).collect();
        self.save_library_uris(&refs).await
    }

    pub async fn remove_tracks(&self, ids: &[&str]) -> Result<(), ApiError> {
        let uris: Vec<String> = ids.iter().map(|id| to_spotify_uri("track", id)).collect();
        let refs: Vec<&str> = uris.iter().map(String::as_str).collect();
        self.remove_library_uris(&refs).await
    }

    pub async fn check_saved_albums(&self, ids: &[&str]) -> Result<Vec<bool>, ApiError> {
        let uris: Vec<String> = ids.iter().map(|id| to_spotify_uri("album", id)).collect();
        let refs: Vec<&str> = uris.iter().map(String::as_str).collect();
        self.check_library_uris(&refs).await
    }

    pub async fn save_albums(&self, ids: &[&str]) -> Result<(), ApiError> {
        let uris: Vec<String> = ids.iter().map(|id| to_spotify_uri("album", id)).collect();
        let refs: Vec<&str> = uris.iter().map(String::as_str).collect();
        self.save_library_uris(&refs).await
    }

    pub async fn remove_albums(&self, ids: &[&str]) -> Result<(), ApiError> {
        let uris: Vec<String> = ids.iter().map(|id| to_spotify_uri("album", id)).collect();
        let refs: Vec<&str> = uris.iter().map(String::as_str).collect();
        self.remove_library_uris(&refs).await
    }

    pub async fn check_following_artists(&self, ids: &[&str]) -> Result<Vec<bool>, ApiError> {
        let uris: Vec<String> = ids.iter().map(|id| to_spotify_uri("artist", id)).collect();
        let refs: Vec<&str> = uris.iter().map(String::as_str).collect();
        self.check_library_uris(&refs).await
    }

    pub async fn follow_artists(&self, ids: &[&str]) -> Result<(), ApiError> {
        let uris: Vec<String> = ids.iter().map(|id| to_spotify_uri("artist", id)).collect();
        let refs: Vec<&str> = uris.iter().map(String::as_str).collect();
        self.save_library_uris(&refs).await
    }

    pub async fn unfollow_artists(&self, ids: &[&str]) -> Result<(), ApiError> {
        let uris: Vec<String> = ids.iter().map(|id| to_spotify_uri("artist", id)).collect();
        let refs: Vec<&str> = uris.iter().map(String::as_str).collect();
        self.remove_library_uris(&refs).await
    }

    // -----------------------------------------------------------------------
    // Playlists (Personal OpenAPI spec `/me/playlists` + `/playlists/{id}/items`)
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
        let id = validate_spotify_id(id, "playlist")?;
        self.get_json_conditional(&format!("/playlists/{id}"), &[], if_none_match)
            .await
    }

    pub async fn playlist(&self, id: &str) -> Result<Playlist, ApiError> {
        let id = validate_spotify_id(id, "playlist")?;
        self.get_json(&format!("/playlists/{id}"), &[]).await
    }

    pub async fn playlist_items(
        &self,
        id: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<PlaylistTrackItem>, ApiError> {
        let id = validate_spotify_id(id, "playlist")?;
        let limit_str = limit.clamp(1, 100).to_string();
        let offset_str = offset.to_string();
        self.get_json(
            &format!("/playlists/{id}/items"),
            &[("limit", &limit_str), ("offset", &offset_str)],
        )
        .await
    }

    pub async fn create_playlist(
        &self,
        name: &str,
        description: Option<&str>,
        public: bool,
    ) -> Result<Playlist, ApiError> {
        let body = json!({
            "name": name,
            "description": description.unwrap_or(""),
            "public": public,
        });
        self.send_json(Method::POST, "/me/playlists", &[], Some(&body))
            .await
    }

    pub async fn update_playlist_details(
        &self,
        id: &str,
        name: Option<&str>,
        description: Option<&str>,
        public: Option<bool>,
    ) -> Result<(), ApiError> {
        let id = validate_spotify_id(id, "playlist")?;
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
        let id = validate_spotify_id(id, "playlist")?;
        if uris.is_empty() {
            return Ok(SnapshotResponse::default());
        }
        let mut last_snapshot = SnapshotResponse::default();
        for (idx, chunk) in uris.chunks(100).enumerate() {
            let mut obj = serde_json::Map::new();
            obj.insert("uris".to_owned(), json!(chunk));
            if let Some(pos) = position {
                let offset_pos = pos.saturating_add((idx as u32).saturating_mul(100));
                obj.insert("position".to_owned(), json!(offset_pos));
            }
            let body = Value::Object(obj);
            last_snapshot = self
                .send_json(
                    Method::POST,
                    &format!("/playlists/{id}/items"),
                    &[],
                    Some(&body),
                )
                .await?;
        }
        Ok(last_snapshot)
    }

    pub async fn remove_playlist_items(
        &self,
        id: &str,
        uris: &[&str],
        snapshot_id: Option<&str>,
    ) -> Result<SnapshotResponse, ApiError> {
        let id = validate_spotify_id(id, "playlist")?;
        if uris.is_empty() {
            return Ok(SnapshotResponse::default());
        }
        let mut current_snapshot = snapshot_id.map(str::to_owned);
        let mut last_snapshot = SnapshotResponse::default();
        for chunk in uris.chunks(100) {
            let items: Vec<Value> = chunk.iter().map(|u| json!({ "uri": u })).collect();
            let mut obj = serde_json::Map::new();
            obj.insert("items".to_owned(), Value::Array(items));
            if let Some(snap) = current_snapshot.as_deref() {
                obj.insert("snapshot_id".to_owned(), Value::String(snap.to_owned()));
            }
            let body = Value::Object(obj);
            last_snapshot = self
                .send_json(
                    Method::DELETE,
                    &format!("/playlists/{id}/items"),
                    &[],
                    Some(&body),
                )
                .await?;
            if !last_snapshot.snapshot_id.is_empty() {
                current_snapshot = Some(last_snapshot.snapshot_id.clone());
            }
        }
        Ok(last_snapshot)
    }

    pub async fn reorder_playlist_items(
        &self,
        id: &str,
        range_start: u32,
        insert_before: u32,
        range_length: u32,
        snapshot_id: Option<&str>,
    ) -> Result<SnapshotResponse, ApiError> {
        let id = validate_spotify_id(id, "playlist")?;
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
            &format!("/playlists/{id}/items"),
            &[],
            Some(&body),
        )
        .await
    }

    pub async fn follow_playlist(&self, id: &str) -> Result<(), ApiError> {
        let uri = to_spotify_uri("playlist", id);
        self.save_library_uris(&[uri.as_str()]).await
    }

    pub async fn unfollow_playlist(&self, id: &str) -> Result<(), ApiError> {
        let uri = to_spotify_uri("playlist", id);
        self.remove_library_uris(&[uri.as_str()]).await
    }

    pub async fn check_following_playlist(&self, id: &str) -> Result<bool, ApiError> {
        let uri = to_spotify_uri("playlist", id);
        let res = self.check_library_uris(&[uri.as_str()]).await?;
        Ok(res.into_iter().next().unwrap_or(false))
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

    pub async fn currently_playing(&self) -> Result<Option<ConnectPlayerState>, ApiError> {
        self.get_optional_json("/me/player/currently-playing", &[])
            .await
    }

    pub async fn queue(&self) -> Result<ConnectQueue, ApiError> {
        self.get_json("/me/player/queue", &[]).await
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
        self.remote_play_with_offset(device_id, context_uri, uris, None, position_ms)
            .await
    }

    pub async fn remote_play_with_offset(
        &self,
        device_id: Option<&str>,
        context_uri: Option<&str>,
        uris: Option<&[&str]>,
        offset: Option<&PlayOffset>,
        position_ms: Option<u32>,
    ) -> Result<(), ApiError> {
        let mut obj = serde_json::Map::new();
        if let Some(ctx) = context_uri {
            obj.insert("context_uri".to_owned(), json!(ctx));
        }
        if let Some(list) = uris {
            obj.insert("uris".to_owned(), json!(list));
        }
        match offset {
            Some(PlayOffset::Position(pos)) => {
                obj.insert("offset".to_owned(), json!({ "position": pos }));
            }
            Some(PlayOffset::Uri(uri)) => {
                obj.insert("offset".to_owned(), json!({ "uri": uri }));
            }
            None => {}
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
    // Internal HTTP Transport with 401 Refresh, 403 Diagnostics & 429 Handling
    // -----------------------------------------------------------------------

    async fn execute_get_coalesced(
        &self,
        path: &str,
        query: &[(&str, &str)],
        if_none_match: Option<&str>,
    ) -> Result<CoalescedGet, ApiError> {
        let auth_status = self.auth.status();
        let key = CoalesceKey {
            client_id: auth_status.client_id,
            user_id: auth_status.user_id,
            path: path.to_owned(),
            query: query
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            if_none_match: if_none_match.map(str::to_owned),
        };

        let (leader_tx, mut follower_rx) = {
            let mut map = self.in_flight_gets.lock();
            if let Some(existing) = map.get(&key) {
                (None, Some(existing.subscribe()))
            } else {
                let (tx, _rx) = tokio::sync::broadcast::channel(1);
                map.insert(key.clone(), tx.clone());
                (Some(tx), None)
            }
        };

        if let Some(ref mut rx) = follower_rx {
            return match rx.recv().await {
                Ok(res) => res,
                Err(_) => {
                    // Leader was dropped before sending; execute independently.
                    self.execute_get_raw(path, query, if_none_match).await
                }
            };
        }

        struct InFlightGuard {
            map: Arc<Mutex<HashMap<CoalesceKey, InFlightGetTx>>>,
            key: CoalesceKey,
        }
        impl Drop for InFlightGuard {
            fn drop(&mut self) {
                self.map.lock().remove(&self.key);
            }
        }
        let _guard = InFlightGuard {
            map: Arc::clone(&self.in_flight_gets),
            key,
        };

        let result = self.execute_get_raw(path, query, if_none_match).await;
        if let Some(tx) = leader_tx {
            let _ = tx.send(result.clone());
        }
        result
    }

    async fn execute_get_raw(
        &self,
        path: &str,
        query: &[(&str, &str)],
        if_none_match: Option<&str>,
    ) -> Result<CoalescedGet, ApiError> {
        let resp = self
            .execute(Method::GET, path, query, None::<&Value>, if_none_match)
            .await?;
        let status = resp.status().as_u16();
        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let body = if status == StatusCode::NO_CONTENT.as_u16()
            || status == StatusCode::NOT_MODIFIED.as_u16()
        {
            String::new()
        } else {
            resp.text()
                .await
                .map_err(|e| ApiError::Decode(e.to_string()))?
        };
        Ok(CoalescedGet {
            status,
            etag,
            body: Arc::new(body),
        })
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ApiError> {
        let res = self.execute_get_coalesced(path, query, None).await?;
        serde_json::from_str::<T>(&res.body).map_err(|e| ApiError::Decode(e.to_string()))
    }

    async fn get_optional_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Option<T>, ApiError> {
        let res = self.execute_get_coalesced(path, query, None).await?;
        if res.status == StatusCode::NO_CONTENT.as_u16() || res.body.trim().is_empty() {
            return Ok(None);
        }
        let parsed =
            serde_json::from_str::<T>(&res.body).map_err(|e| ApiError::Decode(e.to_string()))?;
        Ok(Some(parsed))
    }

    async fn get_json_conditional<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
        if_none_match: Option<&str>,
    ) -> Result<ConditionalResponse<T>, ApiError> {
        let res = self
            .execute_get_coalesced(path, query, if_none_match)
            .await?;
        if res.status == StatusCode::NOT_MODIFIED.as_u16() {
            return Ok(ConditionalResponse::NotModified);
        }
        let data =
            serde_json::from_str::<T>(&res.body).map_err(|e| ApiError::Decode(e.to_string()))?;
        Ok(ConditionalResponse::Modified {
            data,
            etag: res.etag,
        })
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

    fn extend_cooldown(gate: &Mutex<Option<Instant>>, seconds: u64) {
        let now = Instant::now();
        let deadline = now
            .checked_add(Duration::from_secs(seconds.max(1)))
            .unwrap_or_else(|| now + Duration::from_secs(365 * 86400));
        let mut current = gate.lock();
        *current = Some(current.map_or(deadline, |prev| prev.max(deadline)));
    }

    async fn wait_for_request_slot(&self) -> Result<(), ApiError> {
        loop {
            if let Some(remaining) = self.quota_blocked_remaining_secs() {
                return Err(ApiError::QuotaExceeded {
                    retry_after_secs: Some(remaining),
                    message: "Spotify Personal API quota cooldown active.".into(),
                });
            }
            let until = *self.rate_limited_until.lock();
            let Some(wait) = until
                .and_then(|t| t.checked_duration_since(Instant::now()))
                .filter(|d| !d.is_zero())
            else {
                return Ok(());
            };
            if wait > Duration::from_secs(MAX_RETRY_AFTER_SECS) {
                return Err(ApiError::RateLimited {
                    retry_after_secs: wait.as_secs() + u64::from(wait.subsec_nanos() != 0),
                });
            }
            tokio::time::sleep(wait).await;
        }
    }

    async fn execute<B: Serialize + Sync>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&B>,
        if_none_match: Option<&str>,
    ) -> Result<reqwest::Response, ApiError> {
        let mut parsed = url::Url::parse(self.base_url.trim_end_matches('/'))
            .map_err(|e| ApiError::Network(format!("invalid API base URL: {e}")))?;
        {
            let mut segs = parsed
                .path_segments_mut()
                .map_err(|_| ApiError::Network("API base URL cannot be a base".to_owned()))?;
            for seg in path.trim_start_matches('/').split('/') {
                if !seg.is_empty() {
                    segs.push(seg);
                }
            }
        }
        let url = parsed.to_string();
        let mut attempted_refresh = false;
        let mut failed_token: Option<String> = None;
        let mut rate_limit_retries = 0_u8;

        loop {
            self.wait_for_request_slot().await?;
            let token = match self
                .auth
                .access_token_for_retry(failed_token.as_deref())
                .await
            {
                Ok(t) => t,
                Err(TokenError::NotAuthenticated(_)) => return Err(ApiError::NotAuthenticated),
                Err(TokenError::Transient(msg)) => return Err(ApiError::Network(msg)),
            };
            failed_token = None;

            let mut req = self.http.request(method.clone(), &url).bearer_auth(&token);
            if !query.is_empty() {
                req = req.query(query);
            }
            if let Some(etag) = if_none_match {
                req = req.header(IF_NONE_MATCH, etag);
            }
            if let Some(payload) = body {
                req = req.json(payload);
            } else if matches!(method, Method::POST | Method::PUT) {
                req = req.header(reqwest::header::CONTENT_LENGTH, 0);
            }
            self.wait_for_request_slot().await?;
            let resp = req
                .send()
                .await
                .map_err(|e| ApiError::Network(e.to_string()))?;
            let status = resp.status();

            if status == StatusCode::UNAUTHORIZED && !attempted_refresh {
                attempted_refresh = true;
                failed_token = Some(token);
                continue;
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = parse_retry_after(resp.headers());
                let err_body = resp.text().await.unwrap_or_default();
                let (parsed_msg, reason) = extract_spotify_error_details(&err_body);
                let message = parsed_msg.unwrap_or(err_body);

                if reason.as_deref() == Some("QUOTA_EXCEEDED") {
                    Self::extend_cooldown(&self.quota_blocked_until, retry_after.unwrap_or(60));
                    log::warn!(
                        "Spotify Personal API QUOTA_EXCEEDED on {path}; stopping without retry"
                    );
                    return Err(ApiError::QuotaExceeded {
                        retry_after_secs: retry_after,
                        message,
                    });
                }

                let wait_secs = retry_after.unwrap_or(2);
                Self::extend_cooldown(&self.rate_limited_until, wait_secs);
                if rate_limit_retries < MAX_RATE_LIMIT_RETRIES && wait_secs <= MAX_RETRY_AFTER_SECS
                {
                    rate_limit_retries += 1;
                    log::warn!(
                        "Spotify API 429 rate limit on {path}; sleeping {wait_secs}s (attempt {rate_limit_retries})"
                    );
                    // The shared gate also observes changes made by concurrent requests.
                    continue;
                }
                return Err(ApiError::RateLimited {
                    retry_after_secs: wait_secs,
                });
            }
            if status == StatusCode::NO_CONTENT
                || status == StatusCode::NOT_MODIFIED
                || status.is_success()
            {
                return Ok(resp);
            }

            let err_body = resp.text().await.unwrap_or_default();
            let (parsed_msg, _) = extract_spotify_error_details(&err_body);
            let message = parsed_msg.unwrap_or(err_body);

            if status == StatusCode::FORBIDDEN {
                let hint = if path.starts_with("/me/player") {
                    "Playback control requires Spotify Premium; also verify the signed-in user is on your app's Dashboard User Management allowlist, the app owner has Premium, and required scopes were granted."
                } else {
                    "Verify the signed-in user is on your app's Dashboard User Management allowlist (Personal tier allows owner + up to 5 users), the app owner has Spotify Premium, and required scopes were granted."
                };
                return Err(ApiError::Forbidden { message, hint });
            }

            return Err(ApiError::Http {
                status: status.as_u16(),
                message,
            });
        }
    }
}

fn dedup_ids<'a>(ids: &[&'a str]) -> Vec<&'a str> {
    let mut seen = std::collections::HashSet::with_capacity(ids.len());
    let mut out = Vec::with_capacity(ids.len());
    for &id in ids {
        if !id.is_empty() && seen.insert(id) {
            out.push(id);
        }
    }
    out
}

fn extract_spotify_error_details(body: &str) -> (Option<String>, Option<String>) {
    let Ok(parsed) = serde_json::from_str::<Value>(body) else {
        return (None, None);
    };
    let error = parsed.get("error");
    let message = error
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let reason = error
        .and_then(|e| e.get("reason"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    (message, reason)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn clamps_search_and_artist_albums_limits_for_personal_tier() {
        assert_eq!(clamp_search_limit(0), 1);
        assert_eq!(clamp_search_limit(5), 5);
        assert_eq!(clamp_search_limit(50), 10);

        assert_eq!(clamp_artist_albums_limit(0), 1);
        assert_eq!(clamp_artist_albums_limit(5), 5);
        assert_eq!(clamp_artist_albums_limit(50), 10);
    }

    #[test]
    fn deserializes_personal_playlist_items_local_episode_and_legacy_aliases() {
        let personal_json = r#"{
            "id": "pl1",
            "uri": "spotify:playlist:pl1",
            "name": "Personal Mix",
            "snapshot_id": "snap_1",
            "items": {
                "total": 4,
                "items": [
                    { "is_local": false, "item": { "type": "track", "id": "t1", "uri": "spotify:track:t1", "name": "Track One", "duration_ms": 180000 } },
                    { "is_local": true, "item": { "type": "track", "id": null, "uri": "spotify:local:::Local+File:210", "name": "Local Song", "duration_ms": null, "is_local": true, "album": { "id": null, "uri": null, "name": "Local Album", "release_date": null }, "artists": [ { "id": null, "uri": null, "name": "Indie" } ] } },
                    { "is_local": false, "item": { "type": "episode", "id": "e1", "uri": "spotify:episode:e1", "name": "Podcast Ep", "duration_ms": 900000 } },
                    { "is_local": false, "item": null }
                ]
            }
        }"#;
        let playlist: Playlist = serde_json::from_str(personal_json).unwrap();
        assert_eq!(playlist.total_items(), 4);
        assert_eq!(playlist.item_list().len(), 4);
        assert_eq!(playlist.item_list()[0].track().unwrap().name, "Track One");
        assert!(playlist.item_list()[1].track().unwrap().is_local);
        assert!(playlist.item_list()[2].track().is_none());
        assert!(playlist.item_list()[3].track().is_none());

        let simple_json = r#"{
            "id": "sp1",
            "uri": "spotify:playlist:sp1",
            "name": "My Playlist",
            "items": { "href": "https://api.spotify.com/v1/playlists/sp1/items", "total": 42 }
        }"#;
        let simple: SimplePlaylist = serde_json::from_str(simple_json).unwrap();
        assert_eq!(simple.items.total, 42);

        let editorial_json = r#"{
            "id": "ed1",
            "uri": "spotify:playlist:ed1",
            "name": "Editorial Mix",
            "snapshot_id": "snap_ed"
        }"#;
        let editorial: Playlist = serde_json::from_str(editorial_json).unwrap();
        assert_eq!(editorial.total_items(), 0);
        assert!(editorial.item_list().is_empty());

        let legacy_json = r#"{
            "id": "pl_old",
            "uri": "spotify:playlist:pl_old",
            "name": "Legacy",
            "tracks": {
                "total": 1,
                "items": [
                    { "track": { "id": "t9", "uri": "spotify:track:t9", "name": "Old Track", "duration_ms": 120000 } }
                ]
            }
        }"#;
        let legacy: Playlist = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy.total_items(), 1);
        assert_eq!(legacy.item_list()[0].track().unwrap().name, "Old Track");

        let dev_json = r#"{"devices":[{"id":"d1","is_active":true,"name":"spitefy","type":"Computer","volume_percent":75,"supports_volume":true}]}"#;
        let devices: DevicesResponse = serde_json::from_str(dev_json).unwrap();
        assert_eq!(devices.devices.len(), 1);
        assert_eq!(devices.devices[0].name, "spitefy");
    }

    #[tokio::test]
    async fn handles_retry_after_header_and_not_authenticated() {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, "7".parse().unwrap());
        assert_eq!(parse_retry_after(&headers), Some(7));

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

    #[tokio::test(start_paused = true)]
    async fn waiting_requests_observe_longest_quota_deadline() {
        let auth = SpotifyAuth::new_in_memory("0123456789abcdef0123456789abcdef");
        let client = SpotifyApiClient::with_base_url(auth, String::new());
        SpotifyApiClient::extend_cooldown(&client.rate_limited_until, 2);
        let other = client.clone();
        let waiter = tokio::spawn(async move { other.wait_for_request_slot().await });
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());
        SpotifyApiClient::extend_cooldown(&client.quota_blocked_until, 86400);
        SpotifyApiClient::extend_cooldown(&client.quota_blocked_until, 600);
        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(matches!(
            waiter.await.unwrap(),
            Err(ApiError::QuotaExceeded { .. })
        ));
        assert_eq!(client.quota_blocked_remaining_secs(), Some(86398));
        tokio::time::advance(Duration::from_secs(86398)).await;
        client.wait_for_request_slot().await.unwrap();
    }

    #[tokio::test]
    async fn quota_exceeded_429_does_not_retry() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _server = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0_u8; 1024];
                let _ = s.read(&mut buf).await;
                let body = r#"{"error":{"status":429,"message":"Too many requests","reason":"QUOTA_EXCEEDED"}}"#;
                let resp = format!(
                    "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let auth = SpotifyAuth::new_in_memory_authenticated(
            "0123456789abcdef0123456789abcdef",
            "tok_quota",
        );
        let client = SpotifyApiClient::with_base_url(auth, format!("http://{addr}"));
        let err = client.me().await.unwrap_err();
        assert!(matches!(
            err,
            ApiError::QuotaExceeded {
                retry_after_secs: Some(1),
                ..
            }
        ));
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // Circuit breaker prevents immediate follow-up calls without hitting the server.
        let blocked = client.me().await.unwrap_err();
        assert!(matches!(blocked, ApiError::QuotaExceeded { .. }));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn rate_limit_429_without_reason_retries_and_succeeds() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _server = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let n = hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0_u8; 1024];
                let _ = s.read(&mut buf).await;
                let resp = if n == 0 {
                    let body = r#"{"error":{"status":429,"message":"Too many requests"}}"#;
                    format!(
                        "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                } else {
                    let body = r#"{"id":"u1","display_name":"Madhav"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                };
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let auth = SpotifyAuth::new_in_memory_authenticated(
            "0123456789abcdef0123456789abcdef",
            "tok_rate",
        );
        let client = SpotifyApiClient::with_base_url(auth, format!("http://{addr}"));
        let profile = client.me().await.unwrap();
        assert_eq!(profile.id, "u1");
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn forbidden_403_returns_actionable_hint() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _server = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0_u8; 1024];
                let _ = s.read(&mut buf).await;
                let body = r#"{"error":{"status":403,"message":"Forbidden"}}"#;
                let resp = format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let auth =
            SpotifyAuth::new_in_memory_authenticated("0123456789abcdef0123456789abcdef", "tok_403");
        let client = SpotifyApiClient::with_base_url(auth, format!("http://{addr}"));

        let err_player = client
            .remote_play(None, None, None, None)
            .await
            .unwrap_err();
        match err_player {
            ApiError::Forbidden { hint, .. } => assert!(hint.contains("Spotify Premium")),
            other => panic!("expected Forbidden, got {other:?}"),
        }

        let err_lib = client.my_playlists(10, 0).await.unwrap_err();
        match err_lib {
            ApiError::Forbidden { hint, .. } => assert!(hint.contains("User Management allowlist")),
            other => panic!("expected Forbidden, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn tracks_chunks_by_50_and_remote_play_with_offset_serializes_body() {
        let requests = Arc::new(parking_lot::Mutex::new(Vec::<(String, String)>::new()));
        let reqs_srv = Arc::clone(&requests);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _server = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0_u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                let first_line = raw.lines().next().unwrap_or("").to_owned();
                let body_part = raw.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
                reqs_srv.lock().push((first_line.clone(), body_part));
                let resp = if first_line.starts_with("GET /tracks") {
                    let body = r#"{"tracks":[]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                } else {
                    "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n".to_owned()
                };
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let auth = SpotifyAuth::new_in_memory_authenticated(
            "0123456789abcdef0123456789abcdef",
            "tok_batch",
        );
        let client = SpotifyApiClient::with_base_url(auth, format!("http://{addr}"));
        let ids: Vec<String> = (0..65).map(|i| format!("id{i}")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        client.tracks(&refs).await.unwrap();

        client
            .remote_play_with_offset(
                Some("dev1"),
                Some("spotify:playlist:pl1"),
                None,
                Some(&PlayOffset::Position(3)),
                None,
            )
            .await
            .unwrap();

        let captured = requests.lock();
        assert_eq!(captured.len(), 3);
        assert!(captured[0].0.contains("GET /tracks?ids="));
        assert!(captured[1].0.contains("GET /tracks?ids="));
        assert!(captured[2].0.contains("PUT /me/player/play?device_id=dev1"));
        assert!(
            captured[2]
                .1
                .contains("\"context_uri\":\"spotify:playlist:pl1\"")
        );
        assert!(captured[2].1.contains("\"position\":3"));
    }

    #[tokio::test]
    async fn single_flight_coalesces_concurrent_identical_gets() {
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _server = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                hits_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut buf = [0_u8; 2048];
                let _ = s.read(&mut buf).await;
                tokio::time::sleep(Duration::from_millis(40)).await;
                let body = r#"{"id":"u1","display_name":"Coalesced"}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let auth = SpotifyAuth::new_in_memory_authenticated(
            "0123456789abcdef0123456789abcdef",
            "tok_coalesce",
        );
        let client = SpotifyApiClient::with_base_url(auth, format!("http://{addr}"));

        let mut handles = Vec::new();
        for _ in 0..5 {
            let c = Arc::clone(&client);
            handles.push(tokio::spawn(async move { c.me().await }));
        }
        for h in handles {
            let profile = h.await.unwrap().unwrap();
            assert_eq!(profile.id, "u1");
            assert_eq!(profile.display_name.as_deref(), Some("Coalesced"));
        }
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
