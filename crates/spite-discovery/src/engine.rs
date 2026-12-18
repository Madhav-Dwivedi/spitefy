use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use spite_api::{
    ApiError, Artist, Image, SearchType, SimpleAlbum, SimpleArtist, SpotifyApiClient, TimeRange,
    Track,
};
use spite_store::Store;
use thiserror::Error;

use crate::lastfm::LastFmClient;
use crate::listenbrainz::{
    CreatedForPlaylist, CreatedForTrack, FreshRelease, LbRadioTrack, ListenBrainzClient,
    ListenBrainzError, SimilarArtist, extract_playlist_mbid,
};

const ARTIST_RELEASE_TTL_SECS: i64 = 12 * 3600;
const FRESH_RELEASE_CACHE_TTL_SECS: i64 = 6 * 3600;
const URI_MAPPING_TTL_SECS: i64 = 14 * 24 * 3600;
const NEGATIVE_URI_MAPPING_TTL_SECS: i64 = 24 * 3600;
const MBID_CACHE_TTL_SECS: i64 = 30 * 24 * 3600;
const RADIO_CACHE_TTL_SECS: i64 = 24 * 3600;
const CREATED_FOR_CACHE_TTL_SECS: i64 = 6 * 3600;
const JSPF_CACHE_TTL_SECS: i64 = 12 * 3600;
const MADE_FOR_YOU_CACHE_TTL_SECS: i64 = 3 * 3600;
const EMPTY_ARTIST_RELEASE_SENTINEL_ID: &str = "__empty__";

#[derive(Debug, Error)]
pub enum DiscoveryError {
    #[error(transparent)]
    Spotify(#[from] ApiError),
    #[error(transparent)]
    ListenBrainz(#[from] ListenBrainzError),
    #[error("storage error: {0}")]
    Store(#[from] spite_store::StoreError),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedAlbum {
    pub release: FreshRelease,
    pub spotify_album: Option<SimpleAlbum>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistRadioResult {
    pub seed_artist: String,
    pub similar_artists: Vec<SimilarArtist>,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryPopularity {
    Mainstream,
    #[default]
    Balanced,
    DeepCuts,
}

impl DiscoveryPopularity {
    pub const ALL: [Self; 3] = [Self::Mainstream, Self::Balanced, Self::DeepCuts];

    pub fn from_key(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mainstream" | "main" | "hits" => Self::Mainstream,
            "deep" | "deep_cuts" | "deepcuts" | "underground" => Self::DeepCuts,
            _ => Self::Balanced,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Mainstream => "mainstream",
            Self::Balanced => "balanced",
            Self::DeepCuts => "deep",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mainstream => "Mainstream",
            Self::Balanced => "Balanced",
            Self::DeepCuts => "Deep Cuts",
        }
    }

    pub fn pop_range(self) -> (u8, u8) {
        match self {
            Self::Mainstream => (55, 100),
            Self::Balanced => (0, 100),
            Self::DeepCuts => (0, 50),
        }
    }

    pub fn lb_mode(self) -> &'static str {
        match self {
            Self::Mainstream => "easy",
            Self::Balanced => "medium",
            Self::DeepCuts => "hard",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RadioSeed {
    Artist { name: String },
    Track { name: String, artist: String },
}

impl Default for RadioSeed {
    fn default() -> Self {
        Self::Artist {
            name: String::new(),
        }
    }
}

impl RadioSeed {
    pub fn seed_artist(&self) -> &str {
        match self {
            Self::Artist { name } => name.trim(),
            Self::Track { artist, .. } => artist.trim(),
        }
    }

    pub fn seed_track(&self) -> Option<&str> {
        match self {
            Self::Artist { .. } => None,
            Self::Track { name, .. } => {
                let t = name.trim();
                (!t.is_empty()).then_some(t)
            }
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Artist { name } => name.trim().to_owned(),
            Self::Track { name, artist } => {
                let n = name.trim();
                let a = artist.trim();
                if a.is_empty() {
                    n.to_owned()
                } else if n.is_empty() {
                    a.to_owned()
                } else {
                    format!("{n} — {a}")
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct RadioOptions {
    pub seed: RadioSeed,
    pub popularity: DiscoveryPopularity,
    pub limit: usize,
    pub exclude_uris: Vec<String>,
    pub lastfm_api_key: Option<String>,
    pub max_spotify_searches: usize,
    pub allow_network_resolve: bool,
    pub include_seed_track: bool,
}

impl Default for RadioOptions {
    fn default() -> Self {
        Self {
            seed: RadioSeed::default(),
            popularity: DiscoveryPopularity::Balanced,
            limit: 16,
            exclude_uris: Vec::new(),
            lastfm_api_key: None,
            max_spotify_searches: 15,
            allow_network_resolve: true,
            include_seed_track: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RadioSource {
    Hybrid,
    #[default]
    ListenBrainz,
    LastFm,
    LocalFallback,
    Cached,
}

impl RadioSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hybrid => "ListenBrainz + Last.fm",
            Self::ListenBrainz => "ListenBrainz",
            Self::LastFm => "Last.fm",
            Self::LocalFallback => "Local History",
            Self::Cached => "Cached Mix",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadioMixResult {
    pub seed: RadioSeed,
    pub popularity: DiscoveryPopularity,
    pub source: RadioSource,
    pub similar_artists: Vec<SimilarArtist>,
    pub tracks: Vec<Track>,
    pub quota_limited: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedLbPlaylist {
    pub mbid: String,
    pub raw_tracks: Vec<CreatedForTrack>,
    pub tracks: Vec<Track>,
    pub quota_limited: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenreShelf {
    pub label: String,
    pub query: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MadeForYouKind {
    #[default]
    Daylist,
    DailyMix,
    OnRepeat,
    RepeatRewind,
    WeeklyDiscovery,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MadeForYouMix {
    pub id: String,
    pub kind: MadeForYouKind,
    pub title: String,
    pub subtitle: String,
    pub description: String,
    pub accent_hint: String,
    #[serde(default)]
    pub cover_urls: Vec<String>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TasteProfile {
    #[serde(default)]
    pub short_term_tracks: Vec<Track>,
    #[serde(default)]
    pub long_term_tracks: Vec<Track>,
    #[serde(default)]
    pub top_artists: Vec<Artist>,
    #[serde(default)]
    pub recently_played: Vec<Track>,
    #[serde(default)]
    pub saved_tracks: Vec<Track>,
    pub local_hour: u8,
    pub utc_offset_secs: i64,
}

#[derive(Clone, Debug)]
struct RadioCandidate {
    artist: String,
    track: String,
}

#[derive(Default)]
struct BlocklistFilter {
    track_keys: HashSet<String>,
    artists: HashSet<String>,
}

impl BlocklistFilter {
    fn load(store: &Store) -> Result<Self, DiscoveryError> {
        let entries = store.list_blocklist()?;
        let mut track_keys = HashSet::new();
        let mut artists = HashSet::new();
        for e in entries {
            let key = e.target_key.trim();
            if key.is_empty() {
                continue;
            }
            if e.kind == "track" {
                track_keys.insert(key.to_owned());
                if let Some(id) = key.strip_prefix("spotify:track:") {
                    track_keys.insert(id.to_owned());
                } else if !key.contains(':') {
                    track_keys.insert(format!("spotify:track:{key}"));
                }
            } else if e.kind == "artist" {
                artists.insert(key.to_lowercase());
            }
        }
        Ok(Self {
            track_keys,
            artists,
        })
    }

    fn blocks_candidate(&self, artist: &str) -> bool {
        let lower = artist.trim().to_lowercase();
        !lower.is_empty() && self.artists.contains(&lower)
    }

    fn blocks_track(&self, track: &Track) -> bool {
        if !track.uri.is_empty() && self.track_keys.contains(track.uri.as_str()) {
            return true;
        }
        if !track.id.is_empty() && self.track_keys.contains(track.id.as_str()) {
            return true;
        }
        track
            .artists
            .iter()
            .any(|a| self.blocks_candidate(&a.name))
    }
}

/// Pure helper that deduplicates by album ID and orders newest `release_date` first.
pub fn merge_and_sort_releases(mut albums: Vec<SimpleAlbum>, limit: usize) -> Vec<SimpleAlbum> {
    albums.sort_by(|a, b| {
        b.release_date
            .cmp(&a.release_date)
            .then_with(|| a.name.cmp(&b.name))
    });
    let mut seen = HashSet::new();
    albums.retain(|a| !a.id.is_empty() && seen.insert(a.id.clone()));
    albums.truncate(limit);
    albums
}

/// Hybrid discovery coordinator combining Spotify Web API personal context,
/// public ListenBrainz discovery feeds, optional Last.fm similarity, and
/// persistent SQLite caching.
pub struct DiscoveryEngine {
    api: Arc<SpotifyApiClient>,
    store: Arc<Store>,
    lb: ListenBrainzClient,
    lastfm: LastFmClient,
}

impl DiscoveryEngine {
    pub fn new(api: Arc<SpotifyApiClient>, store: Arc<Store>) -> Arc<Self> {
        Arc::new(Self {
            api,
            store,
            lb: ListenBrainzClient::new(),
            lastfm: LastFmClient::new(),
        })
    }

    pub fn curated_genres() -> Vec<GenreShelf> {
        vec![
            GenreShelf {
                label: "New Electronic".into(),
                query: "genre:electronic tag:new".into(),
            },
            GenreShelf {
                label: "Indie & Alternative".into(),
                query: "genre:indie tag:new".into(),
            },
            GenreShelf {
                label: "Hip-Hop".into(),
                query: "genre:hip-hop tag:new".into(),
            },
            GenreShelf {
                label: "Jazz & Neo-Soul".into(),
                query: "genre:jazz".into(),
            },
            GenreShelf {
                label: "Ambient & Chill".into(),
                query: "genre:ambient".into(),
            },
            GenreShelf {
                label: "Rock & Post-Punk".into(),
                query: "genre:rock tag:new".into(),
            },
        ]
    }

    /// Personalized Release Radar from followed artists merged with short-term top
    /// artists, incrementally refreshed against SQLite TTLs (including empty
    /// sentinel rows) to avoid hitting Spotify rate limits.
    pub async fn release_radar(
        &self,
        limit: usize,
        max_artists_to_refresh: usize,
    ) -> Result<Vec<SimpleAlbum>, DiscoveryError> {
        let followed = self.api.followed_artists(None, 25).await?;
        let mut artist_ids: Vec<String> = Vec::new();
        let mut seen_ids = HashSet::new();
        for art in followed.items {
            if !art.id.is_empty() && seen_ids.insert(art.id.clone()) {
                artist_ids.push(art.id);
            }
        }
        if let Ok(top) = self.api.top_artists(TimeRange::ShortTerm, 12, 0).await {
            for art in top.items {
                if !art.id.is_empty() && seen_ids.insert(art.id.clone()) {
                    artist_ids.push(art.id);
                }
            }
        }

        let mut refreshed = 0_usize;
        for artist_id in &artist_ids {
            if refreshed >= max_artists_to_refresh {
                break;
            }
            if !self
                .store
                .artist_releases_stale(artist_id, ARTIST_RELEASE_TTL_SECS)?
            {
                continue;
            }
            match self
                .api
                .artist_albums(artist_id, "album,single", 10, 0)
                .await
            {
                Ok(page) => {
                    refreshed += 1;
                    let serialized: Vec<(String, String, String)> = page
                        .items
                        .iter()
                        .filter_map(|album| {
                            let json = serde_json::to_string(album).ok()?;
                            Some((album.id.clone(), album.release_date.clone(), json))
                        })
                        .collect();
                    let refs: Vec<(&str, &str, &str)> = serialized
                        .iter()
                        .map(|(id, date, json)| (id.as_str(), date.as_str(), json.as_str()))
                        .collect();
                    if refs.is_empty() {
                        self.store.upsert_artist_releases(
                            artist_id,
                            &[(EMPTY_ARTIST_RELEASE_SENTINEL_ID, "", "{}")],
                        )?;
                    } else {
                        self.store.upsert_artist_releases(artist_id, &refs)?;
                    }
                }
                Err(ApiError::RateLimited { .. } | ApiError::QuotaExceeded { .. }) => break,
                Err(err) => {
                    log::debug!("skipping artist {artist_id} release refresh: {err}");
                }
            }
        }

        let rows = self.store.latest_artist_releases(limit.saturating_mul(3))?;
        let albums: Vec<SimpleAlbum> = rows
            .into_iter()
            .filter(|row| row.album_id != EMPTY_ARTIST_RELEASE_SENTINEL_ID)
            .filter_map(|row| serde_json::from_str::<SimpleAlbum>(&row.album_json).ok())
            .collect();
        Ok(merge_and_sort_releases(albums, limit))
    }

    /// ListenBrainz public Fresh Releases cached in SQLite, resolving up to
    /// `resolve_limit` albums into playable Spotify URIs (discarding
    /// non-Spotify releases when signed in so every row plays directly).
    pub async fn fresh_releases(
        &self,
        days: u16,
        resolve_limit: usize,
    ) -> Result<Vec<ResolvedAlbum>, DiscoveryError> {
        let cache_key = format!("lb:fresh_releases:{days}");
        let releases = if let Some(cached) = self.store.get_api_cache(&cache_key)?
            && cached.is_fresh
        {
            serde_json::from_str::<Vec<FreshRelease>>(&cached.payload_json).unwrap_or_default()
        } else {
            let fetched = self.lb.fresh_releases(days, "release_date").await?;
            if let Ok(json) = serde_json::to_string(&fetched) {
                let _ = self.store.set_api_cache(
                    &cache_key,
                    None,
                    &json,
                    FRESH_RELEASE_CACHE_TTL_SECS,
                );
            }
            fetched
        };

        let authenticated = self.api.auth().status().connected;
        let mut out = Vec::with_capacity(resolve_limit.min(releases.len()));
        for release in releases.into_iter().take(resolve_limit) {
            let spotify_album = self.resolve_album(&release, authenticated).await?;
            if authenticated && spotify_album.is_none() {
                continue;
            }
            out.push(ResolvedAlbum {
                release,
                spotify_album,
            });
        }
        Ok(out)
    }

    /// Taste-tailored, Spotify-only Fresh Releases: combines cached followed/top
    /// artist releases (`artist_releases`) with ListenBrainz fresh releases
    /// (personalized user feed when configured, or global feed strictly
    /// filtered to the user's taste artists), discarding anything unavailable on
    /// Spotify.
    pub async fn personalized_fresh_releases(
        &self,
        days: u16,
        limit: usize,
        lb_username: Option<&str>,
        taste_artists: &[String],
    ) -> Result<Vec<ResolvedAlbum>, DiscoveryError> {
        let limit = limit.max(1);
        let blocklist = BlocklistFilter::load(&self.store)?;
        let now_secs = now_epoch_secs();

        let mut taste_set: HashSet<String> = HashSet::new();
        let mut push_taste = |raw: &str| {
            let trimmed = raw.trim().to_lowercase();
            if !trimmed.is_empty() && !blocklist.blocks_candidate(&trimmed) {
                taste_set.insert(trimmed);
            }
        };
        for art in taste_artists {
            push_taste(art);
        }
        if let Ok(history) = self.store.recent_history(80) {
            for row in history {
                if let Some(tr) = hydrate_cached_track_json(&row.track_json) {
                    for art in tr.artists {
                        push_taste(&art.name);
                    }
                }
            }
        }

        let mut seen_album_ids = HashSet::new();
        let mut out: Vec<ResolvedAlbum> = Vec::new();
        let mut fallback_native: Vec<ResolvedAlbum> = Vec::new();

        // 1. Spotify-native releases cached in SQLite (0 extra Spotify search quota)
        let rows = self
            .store
            .latest_artist_releases(limit.saturating_mul(6).max(40))?;
        let window_days = days.max(30);
        for row in rows {
            if row.album_id == EMPTY_ARTIST_RELEASE_SENTINEL_ID {
                continue;
            }
            let Ok(album) = serde_json::from_str::<SimpleAlbum>(&row.album_json) else {
                continue;
            };
            if album.id.is_empty() {
                continue;
            }
            if album
                .artists
                .iter()
                .any(|a| blocklist.blocks_candidate(&a.name))
            {
                continue;
            }
            for art in &album.artists {
                push_taste(&art.name);
            }
            let artist_credit_name = album
                .artists
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let cover = album.images.first().map(|i| i.url.as_str()).unwrap_or("");
            let _ = cover;
            let resolved = ResolvedAlbum {
                release: FreshRelease {
                    release_name: album.name.clone(),
                    artist_credit_name,
                    release_date: album.release_date.clone(),
                    release_mbid: format!("spotify:album:{}", album.id),
                    release_group_mbid: None,
                    caa_id: None,
                    listen_count: None,
                },
                spotify_album: Some(album.clone()),
            };
            if release_within_days(&album.release_date, window_days, now_secs) {
                if seen_album_ids.insert(album.id) {
                    out.push(resolved);
                }
            } else {
                fallback_native.push(resolved);
            }
        }

        // 2. ListenBrainz Fresh Releases filtered by user / taste graph (<= 8 Spotify searches)
        let lb_user = lb_username
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let lb_candidates = if let Some(user) = lb_user {
            let cache_key = format!("lb:user_fresh:{}:{days}", user.to_lowercase());
            if let Some(cached) = self.store.get_api_cache(&cache_key)?
                && cached.is_fresh
            {
                serde_json::from_str::<Vec<FreshRelease>>(&cached.payload_json).unwrap_or_default()
            } else {
                match self.lb.user_fresh_releases(user, days, "release_date").await {
                    Ok(fetched) => {
                        if let Ok(json) = serde_json::to_string(&fetched) {
                            let _ = self.store.set_api_cache(
                                &cache_key,
                                None,
                                &json,
                                FRESH_RELEASE_CACHE_TTL_SECS,
                            );
                        }
                        fetched
                    }
                    Err(err) => {
                        log::debug!("user fresh releases failed for {user}: {err}");
                        Vec::new()
                    }
                }
            }
        } else {
            let cache_key = format!("lb:fresh_releases:{days}");
            let global = if let Some(cached) = self.store.get_api_cache(&cache_key)?
                && cached.is_fresh
            {
                serde_json::from_str::<Vec<FreshRelease>>(&cached.payload_json).unwrap_or_default()
            } else {
                match self.lb.fresh_releases(days, "release_date").await {
                    Ok(fetched) => {
                        if let Ok(json) = serde_json::to_string(&fetched) {
                            let _ = self.store.set_api_cache(
                                &cache_key,
                                None,
                                &json,
                                FRESH_RELEASE_CACHE_TTL_SECS,
                            );
                        }
                        fetched
                    }
                    Err(err) => {
                        log::debug!("global fresh releases failed: {err}");
                        Vec::new()
                    }
                }
            };
            global
                .into_iter()
                .filter(|rel| artist_credit_in_taste(&rel.artist_credit_name, &taste_set))
                .collect()
        };

        let authenticated = self.api.auth().status().connected;
        let mut searches_remaining = if authenticated { 8_usize } else { 0_usize };
        for release in lb_candidates {
            if out.len() >= limit.saturating_mul(2) {
                break;
            }
            if blocklist.blocks_candidate(&release.artist_credit_name) {
                continue;
            }
            match self
                .resolve_album_budgeted(&release, authenticated, &mut searches_remaining)
                .await
            {
                Ok(Some(album)) => {
                    if !album.id.is_empty()
                        && !album
                            .artists
                            .iter()
                            .any(|a| blocklist.blocks_candidate(&a.name))
                        && seen_album_ids.insert(album.id.clone())
                    {
                        out.push(ResolvedAlbum {
                            release,
                            spotify_album: Some(album),
                        });
                    }
                }
                Ok(None) => {}
                Err(DiscoveryError::Spotify(
                    ApiError::QuotaExceeded { .. } | ApiError::RateLimited { .. },
                )) => break,
                Err(err) => {
                    log::debug!("fresh release resolve skipped: {err}");
                }
            }
        }

        if out.len() < limit {
            for item in fallback_native {
                if out.len() >= limit {
                    break;
                }
                if let Some(ref album) = item.spotify_album
                    && seen_album_ids.insert(album.id.clone())
                {
                    out.push(item);
                }
            }
        }

        out.sort_by(|a, b| {
            let da = a
                .spotify_album
                .as_ref()
                .map_or(a.release.release_date.as_str(), |al| al.release_date.as_str());
            let db = b
                .spotify_album
                .as_ref()
                .map_or(b.release.release_date.as_str(), |al| al.release_date.as_str());
            db.cmp(da)
                .then_with(|| a.release.release_name.cmp(&b.release.release_name))
        });
        out.truncate(limit);
        Ok(out)
    }

    /// Replacement for Spotify's removed `GET /artists/{id}/top-tracks`: queries
    /// ListenBrainz artist popularity (budgeted to <=3 Spotify search misses,
    /// SQLite cache hits free) and fills with at most 1 Spotify Search call.
    pub async fn artist_top_tracks(
        &self,
        artist_name: &str,
        limit: usize,
    ) -> Result<Vec<Track>, DiscoveryError> {
        let mut resolved = Vec::new();
        let mut seen_uris = HashSet::new();
        let authenticated = self.api.auth().status().connected;
        let mut lb_search_budget = if authenticated { 3_usize } else { 0_usize };

        if authenticated
            && let Ok(Some(mbid)) = self.find_artist_mbid_cached(artist_name, true).await
            && let Ok(top) = self.lb.artist_top_recordings(&mbid).await
        {
            for rec in top.into_iter().take(limit.saturating_mul(2)) {
                if resolved.len() >= limit {
                    break;
                }
                let artist = if rec.artist_name.is_empty() {
                    artist_name
                } else {
                    rec.artist_name.as_str()
                };
                if let Some(track) = self
                    .resolve_track_budgeted(
                        artist,
                        &rec.recording_name,
                        true,
                        &mut lb_search_budget,
                    )
                    .await?
                    && seen_uris.insert(track.uri.clone())
                {
                    resolved.push(track);
                }
            }
        }

        if resolved.len() < limit && authenticated {
            let clean_artist = sanitize_search_term(artist_name);
            if !clean_artist.is_empty() {
                let fallback_query = format!("artist:\"{clean_artist}\"");
                match self
                    .api
                    .search_tracks_paginated(&fallback_query, limit.min(10))
                    .await
                {
                    Ok(extra) => {
                        for track in extra {
                            if resolved.len() >= limit {
                                break;
                            }
                            if artist_matches(artist_name, &track.artists)
                                && seen_uris.insert(track.uri.clone())
                            {
                                resolved.push(track);
                            }
                        }
                    }
                    Err(err @ ApiError::QuotaExceeded { .. }) => return Err(err.into()),
                    Err(_) => {}
                }
            }
        }
        Ok(resolved)
    }

    /// Backward-compatible wrapper around [`DiscoveryEngine::build_radio`].
    pub async fn artist_radio(
        &self,
        artist_name: &str,
        limit: usize,
    ) -> Result<ArtistRadioResult, DiscoveryError> {
        let mix = self
            .build_radio(RadioOptions {
                seed: RadioSeed::Artist {
                    name: artist_name.to_owned(),
                },
                popularity: DiscoveryPopularity::Balanced,
                limit,
                exclude_uris: Vec::new(),
                lastfm_api_key: None,
                max_spotify_searches: 15,
                allow_network_resolve: true,
                include_seed_track: false,
            })
            .await?;
        Ok(ArtistRadioResult {
            seed_artist: artist_name.to_owned(),
            similar_artists: mix.similar_artists,
            tracks: mix.tracks,
        })
    }

    /// Builds a radio / autoplay mix combining ListenBrainz LB Radio, optional
    /// Last.fm similarity, SQLite `discovery_uri_map` caching, blocklist
    /// filtering, budgeted Spotify Search resolution, and local SQLite fallback.
    pub async fn build_radio(&self, opts: RadioOptions) -> Result<RadioMixResult, DiscoveryError> {
        self.build_radio_internal(opts, false).await
    }

    /// Zero-network Home shelf loader: reads only SQLite caches (`api_cache` +
    /// `discovery_uri_map`) and local history/playlists without issuing any HTTP
    /// calls.
    pub async fn cached_home_mix(
        &self,
        seed_artist: &str,
        popularity: DiscoveryPopularity,
        limit: usize,
        lastfm_api_key: Option<String>,
    ) -> Result<RadioMixResult, DiscoveryError> {
        self.build_radio_internal(
            RadioOptions {
                seed: RadioSeed::Artist {
                    name: seed_artist.to_owned(),
                },
                popularity,
                limit,
                exclude_uris: Vec::new(),
                lastfm_api_key,
                max_spotify_searches: 0,
                allow_network_resolve: false,
                include_seed_track: false,
            },
            true,
        )
        .await
    }

    async fn build_radio_internal(
        &self,
        opts: RadioOptions,
        cache_only_sources: bool,
    ) -> Result<RadioMixResult, DiscoveryError> {
        let seed_artist = opts.seed.seed_artist().to_owned();
        let seed_track_lower = opts.seed.seed_track().map(|s| s.to_lowercase());
        let seed_artist_lower = seed_artist.to_lowercase();
        let limit = opts.limit.max(1);
        let blocklist = BlocklistFilter::load(&self.store)?;

        let excluded_uris: HashSet<String> = opts
            .exclude_uris
            .iter()
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty())
            .collect();
        let lastfm_key = opts
            .lastfm_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_owned);

        let allow_upstream_http = !cache_only_sources && opts.allow_network_resolve;
        let (pop_begin, pop_end) = opts.popularity.pop_range();
        let lb_mode = opts.popularity.lb_mode();

        let mut artist_scores: BTreeMap<String, SimilarArtist> = BTreeMap::new();
        let mut lfm_candidates: Vec<(String, String)> = Vec::new();
        let mut lb_candidates: Vec<(String, String)> = Vec::new();

        // 1. Optional Last.fm track similarity (Track seed) & artist similarity
        if let Some(ref key) = lastfm_key {
            if let Some(seed_track) = opts.seed.seed_track()
                && !seed_artist.is_empty()
                && let Ok(sim_tracks) = self
                    .lastfm_track_similar_cached(key, &seed_artist, seed_track, allow_upstream_http)
                    .await
            {
                for hit in sim_tracks.into_iter().take(25) {
                    lfm_candidates.push((hit.artist, hit.name));
                }
            }

            if !seed_artist.is_empty()
                && let Ok(sim_artists) = self
                    .lastfm_artist_similar_cached(key, &seed_artist, allow_upstream_http)
                    .await
            {
                for hit in sim_artists.iter().take(12) {
                    let score = (hit.match_score * 100_000.0).max(1.0) as u64;
                    upsert_similar_artist(&mut artist_scores, "", &hit.name, score);
                }
                let fanout = if lfm_candidates.len() >= limit { 3 } else { 5 };
                for hit in sim_artists.into_iter().take(fanout) {
                    if blocklist.blocks_candidate(&hit.name) {
                        continue;
                    }
                    if let Ok(top) = self
                        .lastfm_artist_top_cached(key, &hit.name, allow_upstream_http)
                        .await
                    {
                        for t in top.into_iter().take(3) {
                            lfm_candidates.push((t.artist, t.name));
                        }
                    }
                }
            }
        }

        // 2. ListenBrainz Artist Radio (cached 24h in SQLite)
        if !seed_artist.is_empty()
            && let Ok(Some(mbid)) = self
                .find_artist_mbid_cached(&seed_artist, allow_upstream_http)
                .await
            && let Ok(Some((lb_artists, mut lb_tracks))) = self
                .lb_radio_cached(&mbid, lb_mode, pop_begin, pop_end, allow_upstream_http)
                .await
        {
            for art in &lb_artists {
                upsert_similar_artist(
                    &mut artist_scores,
                    &art.mbid,
                    &art.name,
                    art.total_listen_count,
                );
            }
            lb_tracks.sort_by_key(|t| std::cmp::Reverse(t.total_listen_count));

            let candidate_cap = limit.saturating_mul(3).max(18);
            if allow_upstream_http {
                let mut missing_mbids: Vec<String> = Vec::new();
                for item in lb_tracks.iter().take(candidate_cap) {
                    if item.recording_name.is_empty()
                        && !item.recording_mbid.is_empty()
                        && !missing_mbids.contains(&item.recording_mbid)
                    {
                        missing_mbids.push(item.recording_mbid.clone());
                    }
                }
                if !missing_mbids.is_empty() {
                    let refs: Vec<&str> = missing_mbids.iter().map(String::as_str).collect();
                    if let Ok(names) = self.lb.recording_names(&refs).await {
                        for item in &mut lb_tracks {
                            if item.recording_name.is_empty()
                                && let Some(name) = names.get(&item.recording_mbid)
                            {
                                item.recording_name = name.clone();
                            }
                        }
                        self.store_lb_radio_cache(
                            &mbid,
                            lb_mode,
                            pop_begin,
                            pop_end,
                            &lb_artists,
                            &lb_tracks,
                        );
                    }
                }
            }

            for item in lb_tracks {
                if !item.similar_artist_name.trim().is_empty()
                    && !item.recording_name.trim().is_empty()
                {
                    lb_candidates.push((item.similar_artist_name, item.recording_name));
                }
            }
        }

        // Sort & filter similar artists (excluding blocked artists)
        let mut similar_artists: Vec<SimilarArtist> = artist_scores
            .into_values()
            .filter(|a| !blocklist.blocks_candidate(&a.name))
            .collect();
        similar_artists.sort_by_key(|a| std::cmp::Reverse(a.total_listen_count));

        // 3. Interleave Last.fm & ListenBrainz candidates + filter seed/blocklist
        let used_lfm_source = !lfm_candidates.is_empty();
        let used_lb_source = !lb_candidates.is_empty();
        let candidates = interleave_candidates(lfm_candidates, lb_candidates);

        let authenticated = self.api.auth().status().connected;
        let allow_network = opts.allow_network_resolve && authenticated;
        let mut searches_remaining = if allow_network {
            opts.max_spotify_searches
        } else {
            0
        };
        let mut quota_limited = false;

        let mut tracks: Vec<Track> = Vec::new();
        let mut seen_uris: HashSet<String> = excluded_uris;

        // Spotify-style Song Radio: resolve and include the seed song at #1 unless
        // excluded (e.g., Autoplay passes include_seed_track = false & exclude_uris).
        let mut seed_included = false;
        if opts.include_seed_track
            && let Some(seed_track_name) = opts.seed.seed_track()
            && !seed_artist.is_empty()
        {
            match self
                .resolve_track_budgeted(
                    &seed_artist,
                    seed_track_name,
                    allow_network,
                    &mut searches_remaining,
                )
                .await
            {
                Ok(Some(seed_t)) => {
                    if !seed_t.uri.is_empty()
                        && !blocklist.blocks_track(&seed_t)
                        && seen_uris.insert(seed_t.uri.clone())
                    {
                        tracks.push(seed_t);
                        seed_included = true;
                    }
                }
                Ok(None) => {}
                Err(DiscoveryError::Spotify(
                    ApiError::QuotaExceeded { .. } | ApiError::RateLimited { .. },
                )) => {
                    quota_limited = true;
                }
                Err(err) => {
                    log::debug!(
                        "seed track resolve skipped for {seed_artist} — {seed_track_name}: {err}"
                    );
                }
            }
        }

        for cand in candidates {
            if tracks.len() >= limit {
                break;
            }
            if blocklist.blocks_candidate(&cand.artist) {
                continue;
            }
            if let Some(ref seed_t) = seed_track_lower
                && cand.artist.trim().to_lowercase() == seed_artist_lower
                && cand.track.trim().to_lowercase() == *seed_t
                && (!opts.include_seed_track || seed_included)
            {
                continue;
            }

            match self
                .resolve_track_budgeted(
                    &cand.artist,
                    &cand.track,
                    allow_network,
                    &mut searches_remaining,
                )
                .await
            {
                Ok(Some(track)) => {
                    if blocklist.blocks_track(&track) {
                        continue;
                    }
                    if !track.uri.is_empty() && seen_uris.insert(track.uri.clone()) {
                        tracks.push(track);
                    }
                }
                Ok(None) => {}
                Err(DiscoveryError::Spotify(
                    ApiError::QuotaExceeded { .. } | ApiError::RateLimited { .. },
                )) => {
                    quota_limited = true;
                    break;
                }
                Err(err) => {
                    log::debug!(
                        "radio resolve skipped for {} — {}: {err}",
                        cand.artist,
                        cand.track
                    );
                }
            }
        }

        // Weave up to 2 additional seed-artist cuts into Song Radio (around #4 & #9)
        // when interactive Song Radio is enabled, matching Spotify's Song Radio mix shape.
        if opts.include_seed_track
            && seed_track_lower.is_some()
            && !seed_artist.is_empty()
            && !blocklist.blocks_candidate(&seed_artist)
            && !quota_limited
        {
            let mut seed_artist_extras =
                self.local_artist_tracks(&seed_artist, &blocklist, &seen_uris, 2)?;
            if seed_artist_extras.len() < 2 && allow_network && searches_remaining > 0 {
                let clean_artist = sanitize_search_term(&seed_artist);
                if !clean_artist.is_empty() {
                    let query = format!("artist:\"{clean_artist}\"");
                    if let Ok(found) = self.api.search_tracks_paginated(&query, 5).await {
                        for t in found {
                            if seed_artist_extras.len() >= 2 {
                                break;
                            }
                            if !t.uri.is_empty()
                                && artist_matches(&seed_artist, &t.artists)
                                && !blocklist.blocks_track(&t)
                                && !seen_uris.contains(&t.uri)
                                && !seed_artist_extras.iter().any(|x| x.uri == t.uri)
                            {
                                seed_artist_extras.push(t);
                            }
                        }
                    }
                }
            }
            for (slot_idx, extra) in [3_usize, 8_usize].into_iter().zip(seed_artist_extras) {
                if seen_uris.insert(extra.uri.clone()) {
                    let insert_at = slot_idx.min(tracks.len());
                    tracks.insert(insert_at, extra);
                    if tracks.len() > limit {
                        tracks.truncate(limit);
                    }
                }
            }
        }

        // 4. Local SQLite fallback when quota-blocked, offline, or sparse matches
        let pre_fallback_len = tracks.len();
        if tracks.len() < limit {
            let local = self.local_fallback_tracks(
                &seed_artist,
                &similar_artists,
                &blocklist,
                &seen_uris,
                limit - tracks.len(),
            )?;
            for t in local {
                if tracks.len() >= limit {
                    break;
                }
                if seen_uris.insert(t.uri.clone()) {
                    tracks.push(t);
                }
            }
        }

        let source = if cache_only_sources {
            RadioSource::Cached
        } else if pre_fallback_len == 0 && !tracks.is_empty() {
            RadioSource::LocalFallback
        } else if used_lfm_source && used_lb_source {
            RadioSource::Hybrid
        } else if used_lfm_source {
            RadioSource::LastFm
        } else if used_lb_source {
            RadioSource::ListenBrainz
        } else if !tracks.is_empty() {
            RadioSource::LocalFallback
        } else {
            RadioSource::ListenBrainz
        };

        Ok(RadioMixResult {
            seed: opts.seed,
            popularity: opts.popularity,
            source,
            similar_artists,
            tracks,
            quota_limited,
        })
    }

    pub async fn genre_explore(
        &self,
        genre: &str,
        year: Option<u16>,
        limit: usize,
    ) -> Result<Vec<Track>, DiscoveryError> {
        let mut query = format!("genre:\"{}\"", sanitize_search_term(genre));
        if let Some(y) = year {
            query.push_str(&format!(" year:{y}"));
        }
        Ok(self.api.search_tracks_paginated(&query, limit).await?)
    }

    /// Builds local personalized "Made For You" mixes (Daylist, Daily Mix 1–3,
    /// On Repeat, Repeat Rewind, Weekly Discovery) using Spotify top/saved/recent
    /// items, SQLite `play_history` time-of-day buckets, and ListenBrainz / Last.fm
    /// without hitting removed Spotify endpoints.
    pub async fn build_made_for_you_mixes(
        &self,
        profile: &TasteProfile,
        lb_username: Option<&str>,
        lastfm_key: Option<&str>,
        allow_network: bool,
        force_refresh: bool,
    ) -> Result<Vec<MadeForYouMix>, DiscoveryError> {
        let (bucket_key, bucket_label, bucket_desc, accent) =
            time_bucket_for_hour(profile.local_hour);
        let cache_key = format!("spite:made_for_you:v1:{bucket_key}");
        if !force_refresh
            && let Some(cached) = self.store.get_api_cache(&cache_key)?
            && cached.is_fresh
            && let Ok(parsed) = serde_json::from_str::<Vec<MadeForYouMix>>(&cached.payload_json)
            && !parsed.is_empty()
        {
            return Ok(parsed);
        }

        let blocklist = BlocklistFilter::load(&self.store)?;
        let now_secs = now_epoch_secs();
        let history_rows = self.store.recent_history(400)?;
        let playlist_sample_raw = self.store.cached_playlist_tracks_sample(220)?;
        let playlist_sample: Vec<Track> = playlist_sample_raw
            .iter()
            .filter_map(|raw| hydrate_cached_track_json(raw))
            .collect();

        let mut mixes: Vec<MadeForYouMix> = Vec::new();

        // 1. spitefy Daylist — time-of-day listening profile from SQLite play_history
        {
            let mut bucket_scores: HashMap<String, (u32, i64, Track)> = HashMap::new();
            for row in &history_rows {
                let row_hour =
                    ((row.played_at + profile.utc_offset_secs).rem_euclid(86_400) / 3600) as u8;
                let (row_bucket, _, _, _) = time_bucket_for_hour(row_hour);
                if row_bucket != bucket_key {
                    continue;
                }
                let Some(track) = hydrate_cached_track_json(&row.track_json) else {
                    continue;
                };
                if !track.uri.starts_with("spotify:track:") || blocklist.blocks_track(&track) {
                    continue;
                }
                bucket_scores
                    .entry(track.uri.clone())
                    .and_modify(|(cnt, latest, _)| {
                        *cnt = cnt.saturating_add(1);
                        *latest = (*latest).max(row.played_at);
                    })
                    .or_insert((1, row.played_at, track));
            }
            let mut ranked_bucket: Vec<(u32, i64, Track)> = bucket_scores.into_values().collect();
            ranked_bucket.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

            let mut daylist_pool: Vec<Track> =
                ranked_bucket.into_iter().map(|(_, _, t)| t).collect();
            daylist_pool.extend(profile.recently_played.iter().cloned());
            daylist_pool.extend(profile.short_term_tracks.iter().cloned());

            let daylist_seed_artist = daylist_pool
                .first()
                .and_then(|t| t.artists.first())
                .map(|a| a.name.clone())
                .or_else(|| profile.top_artists.first().map(|a| a.name.clone()));
            if let Some(ref seed) = daylist_seed_artist {
                let extra_radio = if allow_network && daylist_pool.len() < 12 {
                    self.build_radio(RadioOptions {
                        seed: RadioSeed::Artist { name: seed.clone() },
                        popularity: DiscoveryPopularity::Balanced,
                        limit: 8,
                        exclude_uris: Vec::new(),
                        lastfm_api_key: lastfm_key.map(str::to_owned),
                        max_spotify_searches: 4,
                        allow_network_resolve: true,
                        include_seed_track: false,
                    })
                    .await
                    .ok()
                } else {
                    self.cached_home_mix(
                        seed,
                        DiscoveryPopularity::Balanced,
                        8,
                        lastfm_key.map(str::to_owned),
                    )
                    .await
                    .ok()
                };
                if let Some(mix) = extra_radio {
                    daylist_pool.extend(mix.tracks);
                }
            }

            let (tracks, cover_urls) = finalize_mix_tracks(daylist_pool, &blocklist, 24);
            if !tracks.is_empty() {
                let flavor = daylist_flavor(&tracks, &profile.top_artists);
                let title = match flavor {
                    Some(f) => format!("{bucket_label} {f} Daylist"),
                    None => format!("{bucket_label} Daylist"),
                };
                let subtitle = summarize_artists(&tracks, 3);
                mixes.push(MadeForYouMix {
                    id: "daylist".to_owned(),
                    kind: MadeForYouKind::Daylist,
                    title,
                    subtitle,
                    description: bucket_desc.to_owned(),
                    accent_hint: accent.to_owned(),
                    cover_urls,
                    tracks,
                    updated_at: now_secs,
                });
            }
        }

        // 2. Daily Mix 1–3 — genre/artist clusters from top artists + cached/radio cuts
        {
            let clusters = cluster_top_artists(&profile.top_artists, 3);
            let accents = ["#38BDF8", "#F97316", "#A855F7"];
            let mut combined_user_pool: Vec<Track> = Vec::new();
            combined_user_pool.extend(profile.short_term_tracks.iter().cloned());
            combined_user_pool.extend(profile.long_term_tracks.iter().cloned());
            combined_user_pool.extend(profile.saved_tracks.iter().cloned());
            combined_user_pool.extend(profile.recently_played.iter().cloned());
            combined_user_pool.extend(playlist_sample.iter().cloned());

            for (idx, (genre_label, cluster_artists)) in clusters.into_iter().enumerate() {
                let cluster_lower: HashSet<String> = cluster_artists
                    .iter()
                    .map(|a| a.to_lowercase())
                    .collect();
                let mut pool: Vec<Track> = combined_user_pool
                    .iter()
                    .filter(|t| {
                        t.artists
                            .iter()
                            .any(|a| cluster_lower.contains(&a.name.trim().to_lowercase()))
                    })
                    .cloned()
                    .collect();

                if let Some(anchor) = cluster_artists.first() {
                    let net_budget = if allow_network && pool.len() < 10 {
                        3
                    } else {
                        0
                    };
                    let mix_res = if net_budget > 0 {
                        self.build_radio(RadioOptions {
                            seed: RadioSeed::Artist {
                                name: anchor.clone(),
                            },
                            popularity: DiscoveryPopularity::Balanced,
                            limit: 12,
                            exclude_uris: Vec::new(),
                            lastfm_api_key: lastfm_key.map(str::to_owned),
                            max_spotify_searches: net_budget,
                            allow_network_resolve: true,
                            include_seed_track: false,
                        })
                        .await
                        .ok()
                    } else {
                        self.cached_home_mix(
                            anchor,
                            DiscoveryPopularity::Balanced,
                            12,
                            lastfm_key.map(str::to_owned),
                        )
                        .await
                        .ok()
                    };
                    if let Some(r) = mix_res {
                        pool.extend(r.tracks);
                    }
                }

                let (tracks, cover_urls) = finalize_mix_tracks(pool, &blocklist, 25);
                if !tracks.is_empty() {
                    let subtitle = if !cluster_artists.is_empty() {
                        format!("{} & more", cluster_artists.join(", "))
                    } else {
                        summarize_artists(&tracks, 3)
                    };
                    let description = if let Some(g) = genre_label {
                        format!("Tailored {g} mix anchored by {}.", cluster_artists.join(", "))
                    } else {
                        "Personalized daily blend from your top rotation and similar cuts."
                            .to_owned()
                    };
                    mixes.push(MadeForYouMix {
                        id: format!("daily_mix_{}", idx + 1),
                        kind: MadeForYouKind::DailyMix,
                        title: format!("Daily Mix {}", idx + 1),
                        subtitle,
                        description,
                        accent_hint: accents[idx % accents.len()].to_owned(),
                        cover_urls,
                        tracks,
                        updated_at: now_secs,
                    });
                }
            }
        }

        // 3. On Repeat — heavy 30-day rotation + ShortTerm top tracks
        {
            let cutoff_30d = now_secs.saturating_sub(30 * 86_400);
            let mut freq: HashMap<String, (u32, Track)> = HashMap::new();
            for row in &history_rows {
                if row.played_at < cutoff_30d {
                    continue;
                }
                let Some(track) = hydrate_cached_track_json(&row.track_json) else {
                    continue;
                };
                if !track.uri.starts_with("spotify:track:") || blocklist.blocks_track(&track) {
                    continue;
                }
                freq.entry(track.uri.clone())
                    .and_modify(|(c, _)| *c = c.saturating_add(2))
                    .or_insert((2, track));
            }
            for (rank, track) in profile.short_term_tracks.iter().enumerate() {
                if !track.uri.starts_with("spotify:track:") || blocklist.blocks_track(track) {
                    continue;
                }
                let weight = (30_usize.saturating_sub(rank)).max(1) as u32;
                freq.entry(track.uri.clone())
                    .and_modify(|(c, _)| *c = c.saturating_add(weight))
                    .or_insert_with(|| (weight, track.clone()));
            }
            let mut ranked: Vec<(u32, Track)> = freq.into_values().collect();
            ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
            let pool: Vec<Track> = ranked.into_iter().map(|(_, t)| t).collect();
            let (tracks, cover_urls) = finalize_mix_tracks(pool, &blocklist, 25);
            if !tracks.is_empty() {
                mixes.push(MadeForYouMix {
                    id: "on_repeat".to_owned(),
                    kind: MadeForYouKind::OnRepeat,
                    title: "On Repeat".to_owned(),
                    subtitle: "Songs you've had on heavy rotation".to_owned(),
                    description: "Ranked from your recent plays and current top tracks."
                        .to_owned(),
                    accent_hint: "#22C55E".to_owned(),
                    cover_urls,
                    tracks,
                    updated_at: now_secs,
                });
            }
        }

        // 4. Repeat Rewind — long-term favorites not recently played (last 14d)
        {
            let cutoff_14d = now_secs.saturating_sub(14 * 86_400);
            let mut recent_uris: HashSet<String> = profile
                .recently_played
                .iter()
                .map(|t| t.uri.clone())
                .collect();
            for row in &history_rows {
                if row.played_at >= cutoff_14d {
                    recent_uris.insert(row.uri.clone());
                }
            }
            let mut rewind_pool: Vec<Track> = Vec::new();
            for t in profile
                .long_term_tracks
                .iter()
                .chain(profile.saved_tracks.iter())
            {
                if !recent_uris.contains(&t.uri) {
                    rewind_pool.push(t.clone());
                }
            }
            if rewind_pool.is_empty() {
                rewind_pool.extend(profile.long_term_tracks.iter().cloned());
            }
            let (tracks, cover_urls) = finalize_mix_tracks(rewind_pool, &blocklist, 25);
            if !tracks.is_empty() {
                mixes.push(MadeForYouMix {
                    id: "repeat_rewind".to_owned(),
                    kind: MadeForYouKind::RepeatRewind,
                    title: "Repeat Rewind".to_owned(),
                    subtitle: "Past favorites worth revisiting".to_owned(),
                    description: "All-time favorites that haven't spun in the last couple weeks."
                        .to_owned(),
                    accent_hint: "#EC4899".to_owned(),
                    cover_urls,
                    tracks,
                    updated_at: now_secs,
                });
            }
        }

        // 5. Weekly Discovery — ListenBrainz Created For You or Deep Cuts radio
        {
            let mut known_uris: Vec<String> = Vec::new();
            let mut known_set = HashSet::new();
            for t in profile
                .short_term_tracks
                .iter()
                .chain(profile.long_term_tracks.iter())
                .chain(profile.recently_played.iter())
                .chain(profile.saved_tracks.iter())
            {
                if !t.uri.is_empty() && known_set.insert(t.uri.clone()) {
                    known_uris.push(t.uri.clone());
                }
            }

            let mut weekly_pool: Vec<Track> = Vec::new();
            if let Some(user) = lb_username.map(str::trim).filter(|s| !s.is_empty())
                && allow_network
                && let Ok(playlists) = self.listenbrainz_personal_playlists(user).await
                && let Some(weekly_pl) = playlists.into_iter().find(|p| {
                    let lower = p.title.to_lowercase();
                    lower.contains("weekly") || lower.contains("exploration")
                })
                && let Ok(resolved) = self
                    .resolve_listenbrainz_playlist(&weekly_pl.identifier, 20, 8)
                    .await
            {
                weekly_pool.extend(
                    resolved
                        .tracks
                        .into_iter()
                        .filter(|t| !known_set.contains(&t.uri)),
                );
            }

            if weekly_pool.len() < 12
                && let Some(seed_art) = profile
                    .top_artists
                    .first()
                    .map(|a| a.name.clone())
                    .or_else(|| {
                        profile
                            .short_term_tracks
                            .first()
                            .and_then(|t| t.artists.first())
                            .map(|a| a.name.clone())
                    })
                && let Ok(deep_mix) = self
                    .build_radio(RadioOptions {
                        seed: RadioSeed::Artist { name: seed_art },
                        popularity: DiscoveryPopularity::DeepCuts,
                        limit: 20,
                        exclude_uris: known_uris,
                        lastfm_api_key: lastfm_key.map(str::to_owned),
                        max_spotify_searches: if allow_network { 6 } else { 0 },
                        allow_network_resolve: allow_network,
                        include_seed_track: false,
                    })
                    .await
            {
                weekly_pool.extend(deep_mix.tracks);
            }

            let (tracks, cover_urls) = finalize_mix_tracks(weekly_pool, &blocklist, 20);
            if !tracks.is_empty() {
                mixes.push(MadeForYouMix {
                    id: "weekly_discovery".to_owned(),
                    kind: MadeForYouKind::WeeklyDiscovery,
                    title: "Weekly Discovery".to_owned(),
                    subtitle: "Fresh deep cuts outside your usual rotation".to_owned(),
                    description: "Curated deep cuts and ListenBrainz picks tuned to your taste."
                        .to_owned(),
                    accent_hint: "#14B8A6".to_owned(),
                    cover_urls,
                    tracks,
                    updated_at: now_secs,
                });
            }
        }

        if !mixes.is_empty()
            && let Ok(json) = serde_json::to_string(&mixes)
        {
            let _ = self.store.set_api_cache(
                &cache_key,
                None,
                &json,
                MADE_FOR_YOU_CACHE_TTL_SECS,
            );
        }

        Ok(mixes)
    }

    pub async fn listenbrainz_personal_playlists(
        &self,
        username: &str,
    ) -> Result<Vec<CreatedForPlaylist>, DiscoveryError> {
        let trimmed = username.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let cache_key = format!("lb:created_for:{}", trimmed.to_lowercase());
        if let Some(cached) = self.store.get_api_cache(&cache_key)?
            && cached.is_fresh
            && let Ok(parsed) =
                serde_json::from_str::<Vec<CreatedForPlaylist>>(&cached.payload_json)
        {
            return Ok(parsed);
        }
        let fetched = self.lb.user_created_for_playlists(trimmed).await?;
        if let Ok(json) = serde_json::to_string(&fetched) {
            let _ = self
                .store
                .set_api_cache(&cache_key, None, &json, CREATED_FOR_CACHE_TTL_SECS);
        }
        Ok(fetched)
    }

    /// Fetches a ListenBrainz JSPF playlist (cached 12h in SQLite) and resolves
    /// tracks to playable Spotify URIs within `max_spotify_searches`.
    pub async fn resolve_listenbrainz_playlist(
        &self,
        identifier_or_mbid: &str,
        limit: usize,
        max_spotify_searches: usize,
    ) -> Result<ResolvedLbPlaylist, DiscoveryError> {
        let Some(mbid) = extract_playlist_mbid(identifier_or_mbid).map(str::to_owned) else {
            return Ok(ResolvedLbPlaylist::default());
        };
        let cache_key = format!("lb:jspf:{mbid}");
        let raw_tracks = if let Some(cached) = self.store.get_api_cache(&cache_key)?
            && cached.is_fresh
            && let Ok(parsed) = serde_json::from_str::<Vec<CreatedForTrack>>(&cached.payload_json)
        {
            parsed
        } else {
            let fetched = self.lb.playlist_tracks(&mbid).await?;
            if let Ok(json) = serde_json::to_string(&fetched) {
                let _ = self
                    .store
                    .set_api_cache(&cache_key, None, &json, JSPF_CACHE_TTL_SECS);
            }
            fetched
        };

        let blocklist = BlocklistFilter::load(&self.store)?;
        let allow_network = self.api.auth().status().connected;
        let mut remaining = if allow_network {
            max_spotify_searches
        } else {
            0
        };
        let mut quota_limited = false;
        let mut tracks = Vec::new();
        let mut seen = HashSet::new();

        for item in raw_tracks.iter().take(limit.saturating_mul(2)) {
            if tracks.len() >= limit {
                break;
            }
            if blocklist.blocks_candidate(&item.artist) {
                continue;
            }
            match self
                .resolve_track_budgeted(&item.artist, &item.title, allow_network, &mut remaining)
                .await
            {
                Ok(Some(t)) => {
                    if !blocklist.blocks_track(&t) && seen.insert(t.uri.clone()) {
                        tracks.push(t);
                    }
                }
                Ok(None) => {}
                Err(DiscoveryError::Spotify(
                    ApiError::QuotaExceeded { .. } | ApiError::RateLimited { .. },
                )) => {
                    quota_limited = true;
                    break;
                }
                Err(err) => {
                    log::debug!("JSPF resolve error for {} — {}: {err}", item.artist, item.title);
                }
            }
        }

        Ok(ResolvedLbPlaylist {
            mbid,
            raw_tracks,
            tracks,
            quota_limited,
        })
    }

    /// Resolves a ListenBrainz album entry using SQLite cache first (with shorter
    /// 24h TTL on negative hits), validating candidate matches against artist
    /// and album tokens before caching.
    pub async fn resolve_album(
        &self,
        release: &FreshRelease,
        allow_network: bool,
    ) -> Result<Option<SimpleAlbum>, DiscoveryError> {
        let key = format!(
            "album:{}::{}",
            release.artist_credit_name.to_lowercase(),
            release.release_name.to_lowercase()
        );
        if let Some(cached) = self.store.get_discovery_mapping(&key, URI_MAPPING_TTL_SECS)? {
            let expired_negative = cached.spotify_uri.is_none()
                && now_epoch_secs() >= cached.resolved_at.saturating_add(NEGATIVE_URI_MAPPING_TTL_SECS);
            if !expired_negative {
                return Ok(cached
                    .payload_json
                    .and_then(|json| serde_json::from_str::<SimpleAlbum>(&json).ok()));
            }
        }
        let clean_album = sanitize_search_term(&release.release_name);
        let clean_artist = sanitize_search_term(&release.artist_credit_name);
        if !allow_network || clean_album.is_empty() || clean_artist.is_empty() {
            return Ok(None);
        }
        let query = format!("album:\"{clean_album}\" artist:\"{clean_artist}\"");
        let search = self
            .api
            .search(&query, &[SearchType::Album], 3, 0)
            .await?;
        let matched = search.albums.and_then(|p| {
            p.items
                .into_iter()
                .find(|a| album_matches_query(&release.artist_credit_name, &release.release_name, a))
        });
        let json = matched
            .as_ref()
            .and_then(|a| serde_json::to_string(a).ok());
        self.store.set_discovery_mapping(
            &key,
            matched.as_ref().map(|a| a.uri.as_str()),
            json.as_deref(),
        )?;
        Ok(matched)
    }

    async fn resolve_album_budgeted(
        &self,
        release: &FreshRelease,
        allow_network: bool,
        searches_remaining: &mut usize,
    ) -> Result<Option<SimpleAlbum>, DiscoveryError> {
        if release.release_name.trim().is_empty() || release.artist_credit_name.trim().is_empty() {
            return Ok(None);
        }
        let key = format!(
            "album:{}::{}",
            release.artist_credit_name.to_lowercase(),
            release.release_name.to_lowercase()
        );
        if let Some(cached) = self.store.get_discovery_mapping(&key, URI_MAPPING_TTL_SECS)? {
            let expired_negative = cached.spotify_uri.is_none()
                && now_epoch_secs() >= cached.resolved_at.saturating_add(NEGATIVE_URI_MAPPING_TTL_SECS);
            if !expired_negative {
                return Ok(cached
                    .payload_json
                    .and_then(|json| serde_json::from_str::<SimpleAlbum>(&json).ok()));
            }
        }
        if !allow_network || *searches_remaining == 0 {
            return Ok(None);
        }
        *searches_remaining -= 1;
        self.resolve_album(release, true).await
    }

    /// Resolves an artist + track title using SQLite cache first (with 24h TTL
    /// on negative hits), validating candidate matches against artist & title.
    pub async fn resolve_track(
        &self,
        artist_name: &str,
        track_name: &str,
        allow_network: bool,
    ) -> Result<Option<Track>, DiscoveryError> {
        let key = format!(
            "track:{}::{}",
            artist_name.trim().to_lowercase(),
            track_name.trim().to_lowercase()
        );
        if let Some(cached) = self.store.get_discovery_mapping(&key, URI_MAPPING_TTL_SECS)? {
            let expired_negative = cached.spotify_uri.is_none()
                && now_epoch_secs() >= cached.resolved_at.saturating_add(NEGATIVE_URI_MAPPING_TTL_SECS);
            if !expired_negative {
                return Ok(cached
                    .payload_json
                    .and_then(|json| serde_json::from_str::<Track>(&json).ok()));
            }
        }
        let clean_track = sanitize_search_term(track_name);
        let clean_artist = sanitize_search_term(artist_name);
        if !allow_network || clean_artist.is_empty() || clean_track.is_empty() {
            return Ok(None);
        }
        let query = format!("track:\"{clean_track}\" artist:\"{clean_artist}\"");
        let search = self
            .api
            .search(&query, &[SearchType::Track], 3, 0)
            .await?;
        let matched = search.tracks.and_then(|p| {
            p.items
                .into_iter()
                .find(|t| track_matches_query(artist_name, track_name, t))
        });
        let json = matched
            .as_ref()
            .and_then(|t| serde_json::to_string(t).ok());
        self.store.set_discovery_mapping(
            &key,
            matched.as_ref().map(|t| t.uri.as_str()),
            json.as_deref(),
        )?;
        Ok(matched)
    }

    /// Budgeted variant of [`DiscoveryEngine::resolve_track`]: SQLite cache hits
    /// cost 0 search budget, while cache misses decrement `*searches_remaining`.
    async fn resolve_track_budgeted(
        &self,
        artist_name: &str,
        track_name: &str,
        allow_network: bool,
        searches_remaining: &mut usize,
    ) -> Result<Option<Track>, DiscoveryError> {
        if artist_name.trim().is_empty() || track_name.trim().is_empty() {
            return Ok(None);
        }
        let key = format!(
            "track:{}::{}",
            artist_name.trim().to_lowercase(),
            track_name.trim().to_lowercase()
        );
        if let Some(cached) = self.store.get_discovery_mapping(&key, URI_MAPPING_TTL_SECS)? {
            let expired_negative = cached.spotify_uri.is_none()
                && now_epoch_secs() >= cached.resolved_at.saturating_add(NEGATIVE_URI_MAPPING_TTL_SECS);
            if !expired_negative {
                return Ok(cached
                    .payload_json
                    .and_then(|json| serde_json::from_str::<Track>(&json).ok()));
            }
        }
        if !allow_network || *searches_remaining == 0 {
            return Ok(None);
        }
        *searches_remaining -= 1;
        self.resolve_track(artist_name, track_name, true).await
    }

    async fn find_artist_mbid_cached(
        &self,
        artist_name: &str,
        allow_network: bool,
    ) -> Result<Option<String>, DiscoveryError> {
        let trimmed = artist_name.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let cache_key = format!("lb:mbid:{}", trimmed.to_lowercase());
        if let Some(cached) = self.store.get_api_cache(&cache_key)?
            && cached.is_fresh
            && let Ok(opt) = serde_json::from_str::<Option<String>>(&cached.payload_json)
        {
            return Ok(opt);
        }
        if !allow_network {
            return Ok(None);
        }
        let found = self.lb.find_artist_mbid(trimmed).await?;
        if let Ok(json) = serde_json::to_string(&found) {
            let _ = self
                .store
                .set_api_cache(&cache_key, None, &json, MBID_CACHE_TTL_SECS);
        }
        Ok(found)
    }

    async fn lb_radio_cached(
        &self,
        mbid: &str,
        mode: &str,
        pop_begin: u8,
        pop_end: u8,
        allow_network: bool,
    ) -> Result<Option<(Vec<SimilarArtist>, Vec<LbRadioTrack>)>, DiscoveryError> {
        let cache_key = format!("lb:radio:{mbid}:{mode}:{pop_begin}:{pop_end}");
        if let Some(cached) = self.store.get_api_cache(&cache_key)?
            && cached.is_fresh
            && let Ok(parsed) =
                serde_json::from_str::<(Vec<SimilarArtist>, Vec<LbRadioTrack>)>(&cached.payload_json)
        {
            return Ok(Some(parsed));
        }
        if !allow_network {
            return Ok(None);
        }
        let fetched = self
            .lb
            .artist_radio_with_popularity(mbid, mode, 10, pop_begin, pop_end)
            .await?;
        if let Ok(json) = serde_json::to_string(&fetched) {
            let _ = self
                .store
                .set_api_cache(&cache_key, None, &json, RADIO_CACHE_TTL_SECS);
        }
        Ok(Some(fetched))
    }

    fn store_lb_radio_cache(
        &self,
        mbid: &str,
        mode: &str,
        pop_begin: u8,
        pop_end: u8,
        artists: &[SimilarArtist],
        tracks: &[LbRadioTrack],
    ) {
        let cache_key = format!("lb:radio:{mbid}:{mode}:{pop_begin}:{pop_end}");
        if let Ok(json) = serde_json::to_string(&(artists, tracks)) {
            let _ = self
                .store
                .set_api_cache(&cache_key, None, &json, RADIO_CACHE_TTL_SECS);
        }
    }

    async fn lastfm_track_similar_cached(
        &self,
        api_key: &str,
        artist: &str,
        track: &str,
        allow_network: bool,
    ) -> Result<Vec<crate::lastfm::SimilarTrackHit>, DiscoveryError> {
        let cache_key = format!(
            "lfm:track_sim:{}::{}",
            artist.trim().to_lowercase(),
            track.trim().to_lowercase()
        );
        if let Some(cached) = self.store.get_api_cache(&cache_key)?
            && cached.is_fresh
            && let Ok(parsed) = serde_json::from_str(&cached.payload_json)
        {
            return Ok(parsed);
        }
        if !allow_network {
            return Ok(Vec::new());
        }
        match self.lastfm.track_similar(api_key, artist, track, 25).await {
            Ok(list) => {
                if let Ok(json) = serde_json::to_string(&list) {
                    let _ = self
                        .store
                        .set_api_cache(&cache_key, None, &json, RADIO_CACHE_TTL_SECS);
                }
                Ok(list)
            }
            Err(err) => {
                log::debug!("Last.fm track.getSimilar failed: {err}");
                Ok(Vec::new())
            }
        }
    }

    async fn lastfm_artist_similar_cached(
        &self,
        api_key: &str,
        artist: &str,
        allow_network: bool,
    ) -> Result<Vec<crate::lastfm::SimilarArtistHit>, DiscoveryError> {
        let cache_key = format!("lfm:artist_sim:{}", artist.trim().to_lowercase());
        if let Some(cached) = self.store.get_api_cache(&cache_key)?
            && cached.is_fresh
            && let Ok(parsed) = serde_json::from_str(&cached.payload_json)
        {
            return Ok(parsed);
        }
        if !allow_network {
            return Ok(Vec::new());
        }
        match self.lastfm.artist_similar(api_key, artist, 12).await {
            Ok(list) => {
                if let Ok(json) = serde_json::to_string(&list) {
                    let _ = self
                        .store
                        .set_api_cache(&cache_key, None, &json, RADIO_CACHE_TTL_SECS);
                }
                Ok(list)
            }
            Err(err) => {
                log::debug!("Last.fm artist.getSimilar failed: {err}");
                Ok(Vec::new())
            }
        }
    }

    async fn lastfm_artist_top_cached(
        &self,
        api_key: &str,
        artist: &str,
        allow_network: bool,
    ) -> Result<Vec<crate::lastfm::LastFmTopTrack>, DiscoveryError> {
        let cache_key = format!("lfm:artist_top:{}", artist.trim().to_lowercase());
        if let Some(cached) = self.store.get_api_cache(&cache_key)?
            && cached.is_fresh
            && let Ok(parsed) = serde_json::from_str(&cached.payload_json)
        {
            return Ok(parsed);
        }
        if !allow_network {
            return Ok(Vec::new());
        }
        match self.lastfm.artist_top_tracks(api_key, artist, 6).await {
            Ok(list) => {
                if let Ok(json) = serde_json::to_string(&list) {
                    let _ = self
                        .store
                        .set_api_cache(&cache_key, None, &json, RADIO_CACHE_TTL_SECS);
                }
                Ok(list)
            }
            Err(err) => {
                log::debug!("Last.fm artist.getTopTracks failed: {err}");
                Ok(Vec::new())
            }
        }
    }

    fn local_artist_tracks(
        &self,
        seed_artist: &str,
        blocklist: &BlocklistFilter,
        excluded: &HashSet<String>,
        limit: usize,
    ) -> Result<Vec<Track>, DiscoveryError> {
        if limit == 0 || seed_artist.trim().is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let mut seen = excluded.clone();
        let mut try_push = |raw: &str| {
            if out.len() >= limit {
                return;
            }
            let Some(track) = hydrate_cached_track_json(raw) else {
                return;
            };
            if track.uri.starts_with("spotify:track:")
                && !track.name.trim().is_empty()
                && artist_matches(seed_artist, &track.artists)
                && !blocklist.blocks_track(&track)
                && seen.insert(track.uri.clone())
            {
                out.push(track);
            }
        };
        for row in self.store.recent_history(120)? {
            try_push(&row.track_json);
        }
        for raw in self.store.cached_playlist_tracks_sample(160)? {
            try_push(&raw);
        }
        Ok(out)
    }

    fn local_fallback_tracks(
        &self,
        seed_artist: &str,
        similar_artists: &[SimilarArtist],
        blocklist: &BlocklistFilter,
        excluded: &HashSet<String>,
        needed: usize,
    ) -> Result<Vec<Track>, DiscoveryError> {
        if needed == 0 {
            return Ok(Vec::new());
        }
        let seed_lower = seed_artist.trim().to_lowercase();
        let sim_lower: HashSet<String> = similar_artists
            .iter()
            .map(|a| a.name.trim().to_lowercase())
            .collect();

        let mut pool: Vec<(u8, Track)> = Vec::new();
        let mut seen = excluded.clone();

        let mut push_json = |raw: &str| {
            let Some(track) = hydrate_cached_track_json(raw) else {
                return;
            };
            if !track.uri.starts_with("spotify:track:")
                || track.name.trim().is_empty()
                || blocklist.blocks_track(&track)
                || !seen.insert(track.uri.clone())
            {
                return;
            }
            let tier = if track
                .artists
                .iter()
                .any(|a| sim_lower.contains(&a.name.trim().to_lowercase()))
            {
                0
            } else if !seed_lower.is_empty()
                && track
                    .artists
                    .iter()
                    .any(|a| a.name.trim().to_lowercase() == seed_lower)
            {
                1
            } else {
                2
            };
            pool.push((tier, track));
        };

        for row in self.store.recent_history(120)? {
            push_json(&row.track_json);
        }
        for raw in self.store.cached_playlist_tracks_sample(160)? {
            push_json(&raw);
        }

        pool.sort_by_key(|(tier, _)| *tier);
        Ok(pool.into_iter().take(needed).map(|(_, t)| t).collect())
    }
}

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn sanitize_search_term(raw: &str) -> String {
    raw.replace('"', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn strip_bracketed_suffixes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut paren_depth = 0_usize;
    let mut bracket_depth = 0_usize;
    for ch in raw.chars() {
        match ch {
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ if paren_depth == 0 && bracket_depth == 0 => out.push(ch),
            _ => {}
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        raw.trim().to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn normalized_tokens(raw: &str) -> Vec<String> {
    let stripped = strip_bracketed_suffixes(raw).to_lowercase();
    let mut tokens = Vec::new();
    for part in stripped.split(|c: char| !c.is_alphanumeric()) {
        if !part.is_empty() && !tokens.iter().any(|t| t == part) {
            tokens.push(part.to_owned());
        }
    }
    tokens
}

fn artist_matches(expected_artist: &str, candidate_artists: &[SimpleArtist]) -> bool {
    let exp_tokens = normalized_tokens(expected_artist);
    if exp_tokens.is_empty() {
        return true;
    }
    let exp_norm = exp_tokens.join(" ");
    candidate_artists.iter().any(|cand| {
        let cand_tokens = normalized_tokens(&cand.name);
        if cand_tokens.is_empty() {
            return false;
        }
        let cand_norm = cand_tokens.join(" ");
        if cand_norm == exp_norm || cand_norm.contains(&exp_norm) || exp_norm.contains(&cand_norm) {
            return true;
        }
        exp_tokens
            .iter()
            .filter(|t| t.len() >= 2 || exp_tokens.len() == 1)
            .any(|t| cand_tokens.contains(t))
    })
}

fn title_tokens_match(expected: &str, candidate: &str) -> bool {
    let exp_tokens = normalized_tokens(expected);
    if exp_tokens.is_empty() {
        return true;
    }
    let cand_tokens = normalized_tokens(candidate);
    if cand_tokens.is_empty() {
        return false;
    }
    let exp_norm = exp_tokens.join(" ");
    let cand_norm = cand_tokens.join(" ");
    if cand_norm == exp_norm || cand_norm.contains(&exp_norm) || exp_norm.contains(&cand_norm) {
        return true;
    }
    let overlap = exp_tokens
        .iter()
        .filter(|t| cand_tokens.contains(t))
        .count();
    let required = if exp_tokens.len() <= 2 {
        1
    } else {
        exp_tokens.len().div_ceil(2)
    };
    overlap >= required
}

fn track_matches_query(expected_artist: &str, expected_title: &str, candidate: &Track) -> bool {
    artist_matches(expected_artist, &candidate.artists)
        && title_tokens_match(expected_title, &candidate.name)
}

fn album_matches_query(
    expected_artist: &str,
    expected_album: &str,
    candidate: &SimpleAlbum,
) -> bool {
    artist_matches(expected_artist, &candidate.artists)
        && title_tokens_match(expected_album, &candidate.name)
}

fn artist_credit_in_taste(credit: &str, taste_set: &HashSet<String>) -> bool {
    let lower = credit.trim().to_lowercase();
    if lower.is_empty() || taste_set.is_empty() {
        return false;
    }
    if taste_set.contains(&lower) {
        return true;
    }
    let credit_tokens = normalized_tokens(credit);
    if credit_tokens.is_empty() {
        return false;
    }
    let credit_norm = credit_tokens.join(" ");
    taste_set.iter().any(|taste| {
        let taste_tokens = normalized_tokens(taste);
        if taste_tokens.is_empty() {
            return false;
        }
        let taste_norm = taste_tokens.join(" ");
        credit_norm == taste_norm
            || credit_norm.contains(&taste_norm)
            || (credit_tokens.len() == taste_tokens.len()
                && credit_tokens.iter().all(|t| taste_tokens.contains(t)))
    })
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn release_within_days(release_date: &str, days: u16, now_secs: i64) -> bool {
    let trimmed = release_date.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut parts = trimmed.split('-');
    let Some(year) = parts.next().and_then(|s| s.parse::<i64>().ok()) else {
        return false;
    };
    let month = parts
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(6)
        .clamp(1, 12);
    let day = parts
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(15)
        .clamp(1, 31);
    let rel_days = days_from_civil(year, month, day);
    let today_days = now_secs.div_euclid(86_400);
    today_days - rel_days <= i64::from(days)
}

fn time_bucket_for_hour(hour: u8) -> (&'static str, &'static str, &'static str, &'static str) {
    match hour {
        5..12 => (
            "morning",
            "Morning",
            "Fresh morning picks tuned to your AM listening.",
            "#F59E0B",
        ),
        12..17 => (
            "afternoon",
            "Afternoon",
            "Afternoon momentum blended from your favorite rotations.",
            "#38BDF8",
        ),
        17..22 => (
            "evening",
            "Evening",
            "Golden-hour and evening grooves from your history and mixes.",
            "#A855F7",
        ),
        _ => (
            "late_night",
            "Late Night",
            "After-hours favorites and mellow nocturnal cuts.",
            "#6366F1",
        ),
    }
}

fn finalize_mix_tracks(
    pool: Vec<Track>,
    blocklist: &BlocklistFilter,
    max_tracks: usize,
) -> (Vec<Track>, Vec<String>) {
    let mut seen_uris = HashSet::new();
    let mut tracks = Vec::new();
    let mut cover_urls = Vec::new();
    let mut seen_covers = HashSet::new();
    for track in pool {
        if tracks.len() >= max_tracks {
            break;
        }
        if !track.uri.starts_with("spotify:track:")
            || track.name.trim().is_empty()
            || blocklist.blocks_track(&track)
            || !seen_uris.insert(track.uri.clone())
        {
            continue;
        }
        if cover_urls.len() < 4
            && let Some(img) = track.album.images.first()
            && !img.url.trim().is_empty()
            && seen_covers.insert(img.url.clone())
        {
            cover_urls.push(img.url.clone());
        }
        tracks.push(track);
    }
    (tracks, cover_urls)
}

fn summarize_artists(tracks: &[Track], max_names: usize) -> String {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    for t in tracks {
        for a in &t.artists {
            let clean = a.name.trim();
            if !clean.is_empty() && seen.insert(clean.to_lowercase()) {
                names.push(clean.to_owned());
                if names.len() >= max_names {
                    return format!("{} & more", names.join(", "));
                }
            }
        }
    }
    if names.is_empty() {
        "Personalized mix".to_owned()
    } else {
        names.join(", ")
    }
}

fn title_case_phrase(raw: &str) -> String {
    raw.split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn daylist_flavor(tracks: &[Track], top_artists: &[Artist]) -> Option<String> {
    let track_artists: HashSet<String> = tracks
        .iter()
        .flat_map(|t| t.artists.iter().map(|a| a.name.trim().to_lowercase()))
        .collect();
    let mut genre_counts: HashMap<String, usize> = HashMap::new();
    for art in top_artists {
        if track_artists.contains(&art.name.trim().to_lowercase()) {
            for g in &art.genres {
                let clean = g.trim().to_lowercase();
                if !clean.is_empty() {
                    *genre_counts.entry(clean).or_insert(0) += 1;
                }
            }
        }
    }
    if let Some((best_genre, _)) = genre_counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
    {
        return Some(title_case_phrase(&best_genre));
    }
    tracks
        .first()
        .and_then(|t| t.artists.first())
        .map(|a| a.name.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn primary_genre_bucket(genres: &[String]) -> Option<String> {
    for raw in genres {
        let lower = raw.trim().to_lowercase();
        for family in [
            "rock",
            "indie",
            "electronic",
            "hip hop",
            "rap",
            "pop",
            "jazz",
            "metal",
            "folk",
            "ambient",
            "soul",
            "r&b",
            "punk",
        ] {
            if lower.contains(family) {
                return Some(title_case_phrase(family));
            }
        }
        if !lower.is_empty() {
            return Some(title_case_phrase(&lower));
        }
    }
    None
}

fn cluster_top_artists(top_artists: &[Artist], max_clusters: usize) -> Vec<(Option<String>, Vec<String>)> {
    let mut clusters: Vec<(Option<String>, Vec<String>)> = Vec::new();
    for art in top_artists {
        let name = art.name.trim();
        if name.is_empty() {
            continue;
        }
        let bucket = primary_genre_bucket(&art.genres);
        if let Some(ref b) = bucket
            && let Some((_, members)) = clusters.iter_mut().find(|(g, _)| g.as_ref() == Some(b))
        {
            if members.len() < 4 && !members.iter().any(|m| m.eq_ignore_ascii_case(name)) {
                members.push(name.to_owned());
            }
            continue;
        }
        if clusters.len() < max_clusters {
            clusters.push((bucket, vec![name.to_owned()]));
        } else if bucket.is_none()
            && let Some((_, members)) = clusters.iter_mut().min_by_key(|(_, m)| m.len())
            && members.len() < 4
        {
            members.push(name.to_owned());
        }
    }
    clusters
}

fn upsert_similar_artist(
    map: &mut BTreeMap<String, SimilarArtist>,
    mbid: &str,
    name: &str,
    score: u64,
) {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return;
    }
    let key = trimmed.to_lowercase();
    map.entry(key)
        .and_modify(|a| {
            if a.mbid.is_empty() && !mbid.is_empty() {
                a.mbid = mbid.to_owned();
            }
            a.total_listen_count = a.total_listen_count.max(score);
        })
        .or_insert_with(|| SimilarArtist {
            mbid: mbid.to_owned(),
            name: trimmed.to_owned(),
            total_listen_count: score,
        });
}

fn interleave_candidates(
    lfm: Vec<(String, String)>,
    lb: Vec<(String, String)>,
) -> Vec<RadioCandidate> {
    let mut out = Vec::with_capacity(lfm.len() + lb.len());
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let max_len = lfm.len().max(lb.len());
    for idx in 0..max_len {
        if let Some((artist, track)) = lfm.get(idx) {
            let key = (artist.trim().to_lowercase(), track.trim().to_lowercase());
            if !key.0.is_empty() && !key.1.is_empty() && seen.insert(key) {
                out.push(RadioCandidate {
                    artist: artist.trim().to_owned(),
                    track: track.trim().to_owned(),
                });
            }
        }
        if let Some((artist, track)) = lb.get(idx) {
            let key = (artist.trim().to_lowercase(), track.trim().to_lowercase());
            if !key.0.is_empty() && !key.1.is_empty() && seen.insert(key) {
                out.push(RadioCandidate {
                    artist: artist.trim().to_owned(),
                    track: track.trim().to_owned(),
                });
            }
        }
    }
    out
}

#[derive(Deserialize)]
struct TrackRefJson {
    #[serde(default)]
    id: String,
    #[serde(default)]
    uri: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    artists: Vec<String>,
    #[serde(default)]
    artist_ids: Vec<String>,
    #[serde(default)]
    album_id: String,
    #[serde(default)]
    album_name: String,
    #[serde(default)]
    cover_url: String,
    #[serde(default)]
    duration_ms: u32,
    #[serde(default)]
    explicit: bool,
}

pub(crate) fn hydrate_cached_track_json(raw: &str) -> Option<Track> {
    let value: Value = serde_json::from_str(raw).ok()?;
    let artists_are_objects = value
        .get("artists")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .is_some_and(Value::is_object);
    if artists_are_objects || value.get("album").is_some() {
        let track = serde_json::from_value::<Track>(value).ok()?;
        return (!track.uri.is_empty() && !track.name.is_empty()).then_some(track);
    }

    let tr = serde_json::from_value::<TrackRefJson>(value).ok()?;
    if tr.uri.trim().is_empty() || tr.name.trim().is_empty() {
        return None;
    }
    let artists = tr
        .artists
        .into_iter()
        .enumerate()
        .map(|(idx, name)| {
            let aid = tr.artist_ids.get(idx).cloned().unwrap_or_default();
            let auri = if aid.is_empty() {
                String::new()
            } else {
                format!("spotify:artist:{aid}")
            };
            SimpleArtist {
                id: aid,
                uri: auri,
                name,
            }
        })
        .collect();
    let album_uri = if tr.album_id.is_empty() {
        String::new()
    } else {
        format!("spotify:album:{}", tr.album_id)
    };
    let images = if tr.cover_url.is_empty() {
        Vec::new()
    } else {
        vec![Image {
            url: tr.cover_url,
            width: None,
            height: None,
        }]
    };
    Some(Track {
        id: tr.id,
        uri: tr.uri,
        name: tr.name,
        item_type: "track".to_owned(),
        duration_ms: tr.duration_ms,
        explicit: tr.explicit,
        artists,
        album: SimpleAlbum {
            id: tr.album_id,
            uri: album_uri,
            name: tr.album_name,
            images,
            ..SimpleAlbum::default()
        },
        ..Track::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listenbrainz::LbRadioTrack;
    use spite_api::SpotifyAuth;

    #[test]
    fn merges_deduplicates_and_sorts_releases_newest_first() {
        let albums = vec![
            SimpleAlbum {
                id: "a1".into(),
                name: "Old".into(),
                release_date: "2024-05-01".into(),
                ..SimpleAlbum::default()
            },
            SimpleAlbum {
                id: "a2".into(),
                name: "New".into(),
                release_date: "2026-12-01".into(),
                ..SimpleAlbum::default()
            },
            SimpleAlbum {
                id: "a2".into(),
                name: "New Duplicate".into(),
                release_date: "2026-12-01".into(),
                ..SimpleAlbum::default()
            },
        ];
        let out = merge_and_sort_releases(albums, 10);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].id, "a2");
        assert_eq!(out[1].id, "a1");
    }

    #[tokio::test]
    async fn resolve_track_uses_sqlite_cache_before_network() {
        let store = Store::open_in_memory().unwrap();
        let cached_track = Track {
            id: "t1".into(),
            uri: "spotify:track:t1".into(),
            name: "Teardrop".into(),
            duration_ms: 330_000,
            ..Track::default()
        };
        store
            .set_discovery_mapping(
                "track:massive attack::teardrop",
                Some("spotify:track:t1"),
                Some(&serde_json::to_string(&cached_track).unwrap()),
            )
            .unwrap();

        let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
        let api = SpotifyApiClient::new(auth);
        let engine = DiscoveryEngine::new(api, store);

        let resolved = engine
            .resolve_track("Massive Attack", "Teardrop", false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(resolved.uri, "spotify:track:t1");
        assert_eq!(resolved.name, "Teardrop");
    }

    #[tokio::test]
    async fn cached_home_mix_works_offline_and_filters_blocklist() {
        let store = Store::open_in_memory().unwrap();
        store
            .set_api_cache(
                "lb:mbid:massive attack",
                None,
                &serde_json::to_string(&Some("mbid-ma".to_owned())).unwrap(),
                3600,
            )
            .unwrap();
        let sim = vec![
            SimilarArtist {
                mbid: "mbid-p".into(),
                name: "Portishead".into(),
                total_listen_count: 90_000,
            },
            SimilarArtist {
                mbid: "mbid-b".into(),
                name: "Blocked Artist".into(),
                total_listen_count: 80_000,
            },
        ];
        let radio = vec![
            LbRadioTrack {
                recording_mbid: "r1".into(),
                recording_name: "Glory Box".into(),
                similar_artist_mbid: "mbid-p".into(),
                similar_artist_name: "Portishead".into(),
                total_listen_count: 90_000,
            },
            LbRadioTrack {
                recording_mbid: "r2".into(),
                recording_name: "Skipped Song".into(),
                similar_artist_mbid: "mbid-b".into(),
                similar_artist_name: "Blocked Artist".into(),
                total_listen_count: 80_000,
            },
        ];
        store
            .set_api_cache(
                "lb:radio:mbid-ma:medium:0:100",
                None,
                &serde_json::to_string(&(sim, radio)).unwrap(),
                3600,
            )
            .unwrap();

        let glory = Track {
            id: "gb1".into(),
            uri: "spotify:track:gb1".into(),
            name: "Glory Box".into(),
            artists: vec![SimpleArtist {
                id: "artp".into(),
                uri: "spotify:artist:artp".into(),
                name: "Portishead".into(),
            }],
            ..Track::default()
        };
        let blocked = Track {
            id: "bl1".into(),
            uri: "spotify:track:bl1".into(),
            name: "Skipped Song".into(),
            artists: vec![SimpleArtist {
                id: "artb".into(),
                uri: "spotify:artist:artb".into(),
                name: "Blocked Artist".into(),
            }],
            ..Track::default()
        };
        store
            .set_discovery_mapping(
                "track:portishead::glory box",
                Some("spotify:track:gb1"),
                Some(&serde_json::to_string(&glory).unwrap()),
            )
            .unwrap();
        store
            .set_discovery_mapping(
                "track:blocked artist::skipped song",
                Some("spotify:track:bl1"),
                Some(&serde_json::to_string(&blocked).unwrap()),
            )
            .unwrap();
        store
            .add_blocklist_entry("artist", "Blocked Artist", "Blocked Artist")
            .unwrap();

        let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
        let api = SpotifyApiClient::new(auth);
        let engine = DiscoveryEngine::new(api, store);

        let mix = engine
            .cached_home_mix("Massive Attack", DiscoveryPopularity::Balanced, 10, None)
            .await
            .unwrap();
        assert_eq!(mix.source, RadioSource::Cached);
        assert_eq!(mix.tracks.len(), 1);
        assert_eq!(mix.tracks[0].uri, "spotify:track:gb1");
        assert_eq!(mix.similar_artists.len(), 1);
    }

    #[tokio::test]
    async fn local_fallback_hydrates_trackref_and_filters_blocklist() {
        let store = Store::open_in_memory().unwrap();
        let tr1 = r#"{"id":"h1","uri":"spotify:track:h1","name":"Keep Track","artists":["Artist One"],"artist_ids":["a1"],"album_id":"al1","album_name":"Alb","cover_url":"","duration_ms":180000,"explicit":false,"source":"Spotify"}"#;
        let tr2 = r#"{"id":"h2","uri":"spotify:track:h2","name":"Blocked Track","artists":["Artist Two"],"artist_ids":["a2"],"album_id":"al2","album_name":"Alb2","cover_url":"","duration_ms":190000,"explicit":false,"source":"Spotify"}"#;
        store
            .record_play_at("spotify:track:h1", tr1, None, 100)
            .unwrap();
        store
            .record_play_at("spotify:track:h2", tr2, None, 200)
            .unwrap();
        store
            .add_blocklist_entry("track", "spotify:track:h2", "Blocked Track")
            .unwrap();

        let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
        let api = SpotifyApiClient::new(auth);
        let engine = DiscoveryEngine::new(api, store);

        let mix = engine
            .build_radio(RadioOptions {
                seed: RadioSeed::Artist {
                    name: "Unrelated Offline Artist".into(),
                },
                popularity: DiscoveryPopularity::Balanced,
                limit: 5,
                exclude_uris: Vec::new(),
                lastfm_api_key: None,
                max_spotify_searches: 0,
                allow_network_resolve: false,
                include_seed_track: false,
            })
            .await
            .unwrap();
        assert_eq!(mix.source, RadioSource::LocalFallback);
        assert_eq!(mix.tracks.len(), 1);
        assert_eq!(mix.tracks[0].uri, "spotify:track:h1");
        assert_eq!(mix.tracks[0].artists[0].name, "Artist One");
    }

    #[tokio::test]
    async fn song_radio_includes_seed_track_first_when_enabled_and_excludes_for_autoplay() {
        let store = Store::open_in_memory().unwrap();
        store
            .set_api_cache(
                "lb:mbid:twenty one pilots",
                None,
                &serde_json::to_string(&Some("mbid-top".to_owned())).unwrap(),
                3600,
            )
            .unwrap();

        let sim = vec![SimilarArtist {
            mbid: "mbid-gd".into(),
            name: "Green Day".into(),
            total_listen_count: 90_000,
        }];
        let radio = vec![LbRadioTrack {
            recording_mbid: "r1".into(),
            recording_name: "Boulevard of Broken Dreams".into(),
            similar_artist_mbid: "mbid-gd".into(),
            similar_artist_name: "Green Day".into(),
            total_listen_count: 85_000,
        }];
        store
            .set_api_cache(
                "lb:radio:mbid-top:medium:0:100",
                None,
                &serde_json::to_string(&(sim, radio)).unwrap(),
                3600,
            )
            .unwrap();

        let seed_track = Track {
            id: "seed1".into(),
            uri: "spotify:track:seed1".into(),
            name: "Redecorate".into(),
            artists: vec![SimpleArtist {
                id: "top".into(),
                uri: "spotify:artist:top".into(),
                name: "Twenty One Pilots".into(),
            }],
            ..Track::default()
        };
        let extra_seed_artist = Track {
            id: "top2".into(),
            uri: "spotify:track:top2".into(),
            name: "Car Radio".into(),
            artists: vec![SimpleArtist {
                id: "top".into(),
                uri: "spotify:artist:top".into(),
                name: "Twenty One Pilots".into(),
            }],
            ..Track::default()
        };
        let sim_track = Track {
            id: "gd1".into(),
            uri: "spotify:track:gd1".into(),
            name: "Boulevard of Broken Dreams".into(),
            artists: vec![SimpleArtist {
                id: "gd".into(),
                uri: "spotify:artist:gd".into(),
                name: "Green Day".into(),
            }],
            ..Track::default()
        };
        store
            .set_discovery_mapping(
                "track:twenty one pilots::redecorate",
                Some("spotify:track:seed1"),
                Some(&serde_json::to_string(&seed_track).unwrap()),
            )
            .unwrap();
        store
            .set_discovery_mapping(
                "track:green day::boulevard of broken dreams",
                Some("spotify:track:gd1"),
                Some(&serde_json::to_string(&sim_track).unwrap()),
            )
            .unwrap();
        store
            .record_play_at(
                "spotify:track:top2",
                &serde_json::to_string(&extra_seed_artist).unwrap(),
                None,
                1_700_000_000,
            )
            .unwrap();

        let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
        let api = SpotifyApiClient::new(auth);
        let engine = DiscoveryEngine::new(api, store);

        // Interactive Song Radio: seed song at #1 + similar track + seed-artist cut woven in.
        let interactive = engine
            .build_radio(RadioOptions {
                seed: RadioSeed::Track {
                    name: "Redecorate".into(),
                    artist: "Twenty One Pilots".into(),
                },
                popularity: DiscoveryPopularity::Balanced,
                limit: 10,
                exclude_uris: Vec::new(),
                lastfm_api_key: None,
                max_spotify_searches: 0,
                allow_network_resolve: true,
                include_seed_track: true,
            })
            .await
            .unwrap();
        assert_eq!(interactive.tracks[0].uri, "spotify:track:seed1");
        assert!(interactive.tracks.iter().any(|t| t.uri == "spotify:track:gd1"));
        assert!(interactive.tracks.iter().any(|t| t.uri == "spotify:track:top2"));

        // Autoplay mode: seed song excluded when include_seed_track = false & in exclude_uris.
        let autoplay = engine
            .build_radio(RadioOptions {
                seed: RadioSeed::Track {
                    name: "Redecorate".into(),
                    artist: "Twenty One Pilots".into(),
                },
                popularity: DiscoveryPopularity::Balanced,
                limit: 10,
                exclude_uris: vec!["spotify:track:seed1".into()],
                lastfm_api_key: None,
                max_spotify_searches: 0,
                allow_network_resolve: true,
                include_seed_track: false,
            })
            .await
            .unwrap();
        assert!(!autoplay.tracks.iter().any(|t| t.uri == "spotify:track:seed1"));
        assert!(autoplay.tracks.iter().any(|t| t.uri == "spotify:track:gd1"));
    }

    #[test]
    fn resolver_sanitizes_quotes_and_rejects_unrelated_search_hits() {
        assert_eq!(sanitize_search_term(r#"  "Burden"   of Being  "#), "Burden of Being");

        let right_track = Track {
            id: "1".into(),
            uri: "spotify:track:1".into(),
            name: "Let It Happen (Soulwax Remix)".into(),
            artists: vec![SimpleArtist {
                id: "a1".into(),
                uri: "spotify:artist:a1".into(),
                name: "Tame Impala".into(),
            }],
            ..Track::default()
        };
        let wrong_track = Track {
            id: "2".into(),
            uri: "spotify:track:2".into(),
            name: "Totally Different".into(),
            artists: vec![SimpleArtist {
                id: "a2".into(),
                uri: "spotify:artist:a2".into(),
                name: "Random Band".into(),
            }],
            ..Track::default()
        };
        assert!(track_matches_query("Tame Impala", "Let It Happen", &right_track));
        assert!(!track_matches_query("Tame Impala", "Let It Happen", &wrong_track));

        let right_album = SimpleAlbum {
            id: "al1".into(),
            uri: "spotify:album:al1".into(),
            name: "Currents (Collector's Edition)".into(),
            artists: vec![SimpleArtist {
                id: "a1".into(),
                uri: "spotify:artist:a1".into(),
                name: "Tame Impala".into(),
            }],
            ..SimpleAlbum::default()
        };
        assert!(album_matches_query("Tame Impala", "Currents", &right_album));
        assert!(!album_matches_query("Linkin Park", "Currents", &right_album));
    }

    #[test]
    fn empty_sentinel_rows_do_not_break_release_filtering() {
        let store = Store::open_in_memory().unwrap();
        store
            .upsert_artist_releases("art_empty", &[(EMPTY_ARTIST_RELEASE_SENTINEL_ID, "", "{}")])
            .unwrap();
        assert!(!store.artist_releases_stale("art_empty", 3600).unwrap());
        let rows = store.latest_artist_releases(10).unwrap();
        let albums: Vec<SimpleAlbum> = rows
            .into_iter()
            .filter(|r| r.album_id != EMPTY_ARTIST_RELEASE_SENTINEL_ID)
            .filter_map(|r| serde_json::from_str::<SimpleAlbum>(&r.album_json).ok())
            .collect();
        assert!(albums.is_empty());
    }

    #[tokio::test]
    async fn personalized_fresh_releases_filters_to_spotify_playable_taste_matches() {
        let store = Store::open_in_memory().unwrap();
        let lb_global = vec![
            FreshRelease {
                release_name: "Unrelated K-Pop Single".into(),
                artist_credit_name: "Random Unknown Artist".into(),
                release_date: "2026-12-16".into(),
                release_mbid: "rel-unrelated".into(),
                ..FreshRelease::default()
            },
            FreshRelease {
                release_name: "From Zero (Deluxe)".into(),
                artist_credit_name: "Linkin Park".into(),
                release_date: "2026-12-15".into(),
                release_mbid: "rel-lp".into(),
                ..FreshRelease::default()
            },
        ];
        store
            .set_api_cache(
                "lb:fresh_releases:14",
                None,
                &serde_json::to_string(&lb_global).unwrap(),
                3600,
            )
            .unwrap();
        let lp_album = SimpleAlbum {
            id: "lp1".into(),
            uri: "spotify:album:lp1".into(),
            name: "From Zero (Deluxe)".into(),
            release_date: "2026-12-15".into(),
            artists: vec![SimpleArtist {
                id: "lp".into(),
                uri: "spotify:artist:lp".into(),
                name: "Linkin Park".into(),
            }],
            ..SimpleAlbum::default()
        };
        store
            .set_discovery_mapping(
                "album:linkin park::from zero (deluxe)",
                Some("spotify:album:lp1"),
                Some(&serde_json::to_string(&lp_album).unwrap()),
            )
            .unwrap();

        let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
        let api = SpotifyApiClient::new(auth);
        let engine = DiscoveryEngine::new(api, store);

        let res = engine
            .personalized_fresh_releases(14, 10, None, &["Linkin Park".to_owned()])
            .await
            .unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].release.artist_credit_name, "Linkin Park");
        assert_eq!(
            res[0].spotify_album.as_ref().map(|a| a.uri.as_str()),
            Some("spotify:album:lp1")
        );
    }

    #[tokio::test]
    async fn made_for_you_generates_daylist_daily_mixes_on_repeat_and_repeat_rewind_offline() {
        let store = Store::open_in_memory().unwrap();
        let mk_track = |id: &str, name: &str, artist: &str| Track {
            id: id.into(),
            uri: format!("spotify:track:{id}"),
            name: name.into(),
            artists: vec![SimpleArtist {
                id: artist.to_lowercase(),
                uri: format!("spotify:artist:{}", artist.to_lowercase()),
                name: artist.into(),
            }],
            album: SimpleAlbum {
                id: format!("alb_{id}"),
                uri: format!("spotify:album:alb_{id}"),
                name: format!("Album {id}"),
                images: vec![Image {
                    url: format!("https://example.com/{id}.jpg"),
                    width: None,
                    height: None,
                }],
                ..SimpleAlbum::default()
            },
            ..Track::default()
        };

        let t1 = mk_track("t1", "Bandito", "Twenty One Pilots");
        let t2 = mk_track("t2", "Faint", "Linkin Park");
        let t3 = mk_track("t3", "Let It Happen", "Tame Impala");
        let t4 = mk_track("t4", "In The End", "Linkin Park");

        let now = now_epoch_secs();
        // Record plays in the evening window (19:00 UTC when offset=0)
        let evening_ts = (now / 86_400) * 86_400 + 19 * 3600;
        store
            .record_play_at(&t1.uri, &serde_json::to_string(&t1).unwrap(), None, evening_ts)
            .unwrap();
        store
            .record_play_at(
                &t1.uri,
                &serde_json::to_string(&t1).unwrap(),
                None,
                evening_ts + 120,
            )
            .unwrap();

        let profile = TasteProfile {
            short_term_tracks: vec![t1.clone(), t2.clone()],
            long_term_tracks: vec![t4.clone(), t3.clone()],
            top_artists: vec![
                Artist {
                    id: "a1".into(),
                    uri: "spotify:artist:a1".into(),
                    name: "Twenty One Pilots".into(),
                    genres: vec!["alternative rock".into()],
                    ..Artist::default()
                },
                Artist {
                    id: "a2".into(),
                    uri: "spotify:artist:a2".into(),
                    name: "Tame Impala".into(),
                    genres: vec!["psychedelic pop".into()],
                    ..Artist::default()
                },
            ],
            recently_played: vec![t1.clone()],
            saved_tracks: vec![t3.clone(), t4.clone()],
            local_hour: 19,
            utc_offset_secs: 0,
        };

        let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
        let api = SpotifyApiClient::new(auth);
        let engine = DiscoveryEngine::new(api, store);

        let mixes = engine
            .build_made_for_you_mixes(&profile, None, None, false, true)
            .await
            .unwrap();
        assert!(mixes.iter().any(|m| m.kind == MadeForYouKind::Daylist));
        assert!(mixes.iter().any(|m| m.kind == MadeForYouKind::DailyMix));
        assert!(mixes.iter().any(|m| m.kind == MadeForYouKind::OnRepeat));
        let rewind = mixes
            .iter()
            .find(|m| m.kind == MadeForYouKind::RepeatRewind)
            .unwrap();
        assert!(!rewind.tracks.iter().any(|t| t.uri == "spotify:track:t1"));
        assert!(rewind.tracks.iter().any(|t| t.uri == "spotify:track:t4"));
    }
}
