use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use spite_api::{
    ApiError, Image, SearchType, SimpleAlbum, SimpleArtist, SpotifyApiClient, TimeRange, Track,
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
const MBID_CACHE_TTL_SECS: i64 = 30 * 24 * 3600;
const RADIO_CACHE_TTL_SECS: i64 = 24 * 3600;
const CREATED_FOR_CACHE_TTL_SECS: i64 = 6 * 3600;
const JSPF_CACHE_TTL_SECS: i64 = 12 * 3600;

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

    /// Personalized Release Radar from followed artists (falling back to top
    /// artists if the user hasn't followed anyone yet), incrementally refreshed
    /// against SQLite TTLs to avoid hitting Spotify rate limits.
    pub async fn release_radar(
        &self,
        limit: usize,
        max_artists_to_refresh: usize,
    ) -> Result<Vec<SimpleAlbum>, DiscoveryError> {
        let followed = self.api.followed_artists(None, 25).await?;
        let mut artist_ids: Vec<String> = followed.items.into_iter().map(|a| a.id).collect();
        if artist_ids.is_empty() {
            let top = self.api.top_artists(TimeRange::ShortTerm, 15, 0).await?;
            artist_ids = top.items.into_iter().map(|a| a.id).collect();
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
                    if !refs.is_empty() {
                        self.store.upsert_artist_releases(artist_id, &refs)?;
                    }
                }
                Err(ApiError::RateLimited { .. } | ApiError::QuotaExceeded { .. }) => break,
                Err(err) => {
                    log::debug!("skipping artist {artist_id} release refresh: {err}");
                }
            }
        }

        let rows = self.store.latest_artist_releases(limit.saturating_mul(2))?;
        let albums: Vec<SimpleAlbum> = rows
            .into_iter()
            .filter_map(|row| serde_json::from_str::<SimpleAlbum>(&row.album_json).ok())
            .collect();
        Ok(merge_and_sort_releases(albums, limit))
    }

    /// ListenBrainz public Fresh Releases cached in SQLite, resolving the top
    /// `resolve_limit` albums into playable Spotify URIs (cached per album).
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
            out.push(ResolvedAlbum {
                release,
                spotify_album,
            });
        }
        Ok(out)
    }

    /// Replacement for Spotify's removed `GET /artists/{id}/top-tracks`: queries
    /// ListenBrainz artist popularity (resolved to Spotify tracks) and falls back
    /// to Spotify Search (`artist:"..."`).
    pub async fn artist_top_tracks(
        &self,
        artist_name: &str,
        limit: usize,
    ) -> Result<Vec<Track>, DiscoveryError> {
        let mut resolved = Vec::new();
        let mut seen_uris = HashSet::new();
        let authenticated = self.api.auth().status().connected;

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
                    .resolve_track(artist, &rec.recording_name, true)
                    .await?
                    && seen_uris.insert(track.uri.clone())
                {
                    resolved.push(track);
                }
            }
        }

        if resolved.len() < limit && authenticated {
            let fallback_query = format!("artist:\"{}\"", artist_name.trim());
            match self
                .api
                .search_tracks_paginated(&fallback_query, limit)
                .await
            {
                Ok(extra) => {
                    for track in extra {
                        if resolved.len() >= limit {
                            break;
                        }
                        if seen_uris.insert(track.uri.clone()) {
                            resolved.push(track);
                        }
                    }
                }
                Err(err @ ApiError::QuotaExceeded { .. }) => return Err(err.into()),
                Err(_) => {}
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
        let mut query = format!("genre:\"{}\"", genre.trim());
        if let Some(y) = year {
            query.push_str(&format!(" year:{y}"));
        }
        Ok(self.api.search_tracks_paginated(&query, limit).await?)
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

    /// Resolves a ListenBrainz album entry using SQLite cache first, querying
    /// Spotify Web API only on cache miss when `allow_network` is true.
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
            return Ok(cached
                .payload_json
                .and_then(|json| serde_json::from_str::<SimpleAlbum>(&json).ok()));
        }
        if !allow_network
            || release.release_name.trim().is_empty()
            || release.artist_credit_name.trim().is_empty()
        {
            return Ok(None);
        }
        let query = format!(
            "album:\"{}\" artist:\"{}\"",
            release.release_name.trim(),
            release.artist_credit_name.trim()
        );
        let search = self
            .api
            .search(&query, &[SearchType::Album], 3, 0)
            .await?;
        let matched = search
            .albums
            .and_then(|p| p.items.into_iter().next());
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

    /// Resolves an artist + track title using SQLite cache first, querying
    /// Spotify Web API only on cache miss when `allow_network` is true.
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
            return Ok(cached
                .payload_json
                .and_then(|json| serde_json::from_str::<Track>(&json).ok()));
        }
        if !allow_network || artist_name.trim().is_empty() || track_name.trim().is_empty() {
            return Ok(None);
        }
        let query = format!(
            "track:\"{}\" artist:\"{}\"",
            track_name.trim(),
            artist_name.trim()
        );
        let search = self
            .api
            .search(&query, &[SearchType::Track], 3, 0)
            .await?;
        let matched = search
            .tracks
            .and_then(|p| p.items.into_iter().next());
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
            return Ok(cached
                .payload_json
                .and_then(|json| serde_json::from_str::<Track>(&json).ok()));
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
            })
            .await
            .unwrap();
        assert_eq!(mix.source, RadioSource::LocalFallback);
        assert_eq!(mix.tracks.len(), 1);
        assert_eq!(mix.tracks[0].uri, "spotify:track:h1");
        assert_eq!(mix.tracks[0].artists[0].name, "Artist One");
    }
}
