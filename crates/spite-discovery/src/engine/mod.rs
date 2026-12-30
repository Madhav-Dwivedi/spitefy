mod mixes;
mod radio;
mod releases;
mod resolver;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use spite_api::{ApiError, Artist, SimpleAlbum, SpotifyApiClient, Track};
use spite_store::Store;
use thiserror::Error;

use crate::lastfm::LastFmClient;
use crate::listenbrainz::{
    CreatedForTrack, FreshRelease, ListenBrainzClient, ListenBrainzError, SimilarArtist,
};
use crate::reccobeats::{ReccoBeatsClient, ReccoBeatsRecParams, extract_spotify_id_from_uri};
use crate::sequencing::{FlowMode, TrackAudioBadge, sequence_tracks};
use crate::taste::RecencyWindow;

pub use releases::merge_and_sort_releases;

pub(super) const ARTIST_RELEASE_TTL_SECS: i64 = 12 * 3600;
pub(super) const FRESH_RELEASE_CACHE_TTL_SECS: i64 = 6 * 3600;
pub(super) const URI_MAPPING_TTL_SECS: i64 = 14 * 24 * 3600;
pub(super) const NEGATIVE_URI_MAPPING_TTL_SECS: i64 = 24 * 3600;
pub(super) const MBID_CACHE_TTL_SECS: i64 = 30 * 24 * 3600;
pub(super) const RADIO_CACHE_TTL_SECS: i64 = 24 * 3600;
pub(super) const CREATED_FOR_CACHE_TTL_SECS: i64 = 6 * 3600;
pub(super) const JSPF_CACHE_TTL_SECS: i64 = 12 * 3600;
pub(super) const MADE_FOR_YOU_CACHE_TTL_SECS: i64 = 3 * 3600;
pub(super) const EMPTY_ARTIST_RELEASE_SENTINEL_ID: &str = "__empty__";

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
    ReccoBeats,
    #[default]
    ListenBrainz,
    LastFm,
    LocalFallback,
    Cached,
}

impl RadioSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hybrid => "Hybrid",
            Self::ReccoBeats => "ReccoBeats",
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
    #[serde(default)]
    pub flow_mode: FlowMode,
    #[serde(default)]
    pub audio_badges: HashMap<String, TrackAudioBadge>,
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
    #[serde(default)]
    pub recency_window: RecencyWindow,
}

#[derive(Default)]
pub(super) struct BlocklistFilter {
    pub(super) track_keys: HashSet<String>,
    pub(super) artists: HashSet<String>,
}

impl BlocklistFilter {
    pub(super) fn load(store: &Store) -> Result<Self, DiscoveryError> {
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

    pub(super) fn blocks_candidate(&self, artist: &str) -> bool {
        let lower = artist.trim().to_lowercase();
        !lower.is_empty() && self.artists.contains(&lower)
    }

    pub(super) fn blocks_track(&self, track: &Track) -> bool {
        if !track.uri.is_empty() && self.track_keys.contains(track.uri.as_str()) {
            return true;
        }
        if !track.id.is_empty() && self.track_keys.contains(track.id.as_str()) {
            return true;
        }
        track.artists.iter().any(|a| self.blocks_candidate(&a.name))
    }
}

/// Hybrid discovery coordinator combining Spotify Web API personal context,
/// public ListenBrainz discovery feeds, optional Last.fm similarity, and
/// persistent SQLite caching.
pub struct DiscoveryEngine {
    pub(super) api: Arc<SpotifyApiClient>,
    pub(super) store: Arc<Store>,
    pub(super) lb: ListenBrainzClient,
    pub(super) lastfm: LastFmClient,
    pub(super) reccobeats: ReccoBeatsClient,
}

impl DiscoveryEngine {
    pub fn new(api: Arc<SpotifyApiClient>, store: Arc<Store>) -> Arc<Self> {
        Self::new_with_proxy(api, store, "system", "")
    }

    pub fn new_with_proxy(
        api: Arc<SpotifyApiClient>,
        store: Arc<Store>,
        proxy_mode: &str,
        proxy_url: &str,
    ) -> Arc<Self> {
        Arc::new(Self {
            api,
            store,
            lb: ListenBrainzClient::new_with_proxy(proxy_mode, proxy_url),
            lastfm: LastFmClient::new_with_proxy(proxy_mode, proxy_url),
            reccobeats: ReccoBeatsClient::new_with_proxy(proxy_mode, proxy_url),
        })
    }

    pub fn reccobeats(&self) -> &ReccoBeatsClient {
        &self.reccobeats
    }

    /// Multi-seed Spotify-ID recommendations via ReccoBeats, hydrated via a single
    /// batch `GET /tracks` call (zero Spotify Search quota burn).
    pub async fn recommend_from_seeds(
        &self,
        seed_uris_or_ids: &[String],
        negative_uris_or_ids: &[String],
        popularity: DiscoveryPopularity,
        limit: usize,
        exclude_uris: &[String],
    ) -> Result<Vec<Track>, DiscoveryError> {
        if limit == 0 || !self.api.auth().status().connected {
            return Ok(Vec::new());
        }
        let seeds: Vec<String> = seed_uris_or_ids
            .iter()
            .filter_map(|s| extract_spotify_id_from_uri(s))
            .take(5)
            .collect();
        if seeds.is_empty() {
            return Ok(Vec::new());
        }
        let neg_seeds: Vec<String> = negative_uris_or_ids
            .iter()
            .filter_map(|s| extract_spotify_id_from_uri(s))
            .filter(|id| !seeds.contains(id))
            .take(5)
            .collect();

        let pop_target = match popularity {
            DiscoveryPopularity::Mainstream => Some(75),
            DiscoveryPopularity::Balanced => None,
            DiscoveryPopularity::DeepCuts => Some(35),
        };
        let recs = match self
            .reccobeats
            .recommend(&ReccoBeatsRecParams {
                seeds,
                negative_seeds: neg_seeds,
                size: (limit * 3).clamp(12, 40),
                popularity: pop_target,
                ..ReccoBeatsRecParams::default()
            })
            .await
        {
            Ok(v) => v,
            Err(err) => {
                log::debug!("ReccoBeats recommend_from_seeds failed: {err}");
                return Ok(Vec::new());
            }
        };

        let blocklist = BlocklistFilter::load(&self.store)?;
        let excluded: HashSet<&str> = exclude_uris.iter().map(String::as_str).collect();
        let ids_to_hydrate: Vec<String> = recs
            .into_iter()
            .filter(|r| {
                !excluded.contains(r.uri.as_str()) && !excluded.contains(r.spotify_id.as_str())
            })
            .filter(|r| !r.artists.iter().any(|a| blocklist.blocks_candidate(a)))
            .map(|r| r.spotify_id)
            .take((limit * 2).min(50))
            .collect();

        if ids_to_hydrate.is_empty() {
            return Ok(Vec::new());
        }

        let id_refs: Vec<&str> = ids_to_hydrate.iter().map(String::as_str).collect();
        let hydrated = self.api.tracks(&id_refs).await?;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for track in hydrated.into_iter().flatten() {
            if out.len() >= limit {
                break;
            }
            if track.uri.starts_with("spotify:track:")
                && !excluded.contains(track.uri.as_str())
                && !blocklist.blocks_track(&track)
                && seen.insert(track.uri.clone())
            {
                out.push(track);
            }
        }
        Ok(out)
    }

    /// Fetches/reads cached ReccoBeats audio features for a radio mix, applies `flow_mode`
    /// sequencing, and populates per-track BPM/Camelot badges.
    pub async fn sequence_radio_mix(
        &self,
        mut mix: RadioMixResult,
        flow_mode: FlowMode,
        fetch_audio_features: bool,
    ) -> RadioMixResult {
        let ids: Vec<String> = mix
            .tracks
            .iter()
            .filter_map(|t| {
                extract_spotify_id_from_uri(&t.id).or_else(|| extract_spotify_id_from_uri(&t.uri))
            })
            .collect();
        let features = if fetch_audio_features && !ids.is_empty() {
            self.reccobeats
                .fetch_audio_features(&self.store, &ids)
                .await
        } else if !ids.is_empty() {
            self.store
                .get_audio_features_batch(&ids)
                .unwrap_or_default()
                .into_iter()
                .filter(|(_, row)| row.has_real_features())
                .collect()
        } else {
            HashMap::new()
        };

        mix.flow_mode = flow_mode;
        // Preserve Song Radio's seed track at index 0 when flow-sequencing.
        if matches!(mix.seed, RadioSeed::Track { .. }) && mix.tracks.len() > 1 {
            let seed_track = mix.tracks.remove(0);
            let rest = sequence_tracks(mix.tracks, &features, flow_mode);
            let mut out = Vec::with_capacity(rest.len() + 1);
            out.push(seed_track);
            out.extend(rest);
            mix.tracks = out;
        } else {
            mix.tracks = sequence_tracks(mix.tracks, &features, flow_mode);
        }
        mix.audio_badges = features
            .iter()
            .filter_map(|(id, row)| TrackAudioBadge::from_row(row).map(|b| (id.clone(), b)))
            .collect();
        mix
    }

    /// Blends acoustic-targeted ReccoBeats recommendations into an existing radio mix
    /// when acoustic vibe dials (energy/valence/BPM) are requested.
    #[allow(clippy::too_many_arguments)]
    pub async fn enrich_radio_with_acoustic_dials(
        &self,
        mut mix: RadioMixResult,
        target_energy: Option<f32>,
        target_valence: Option<f32>,
        target_bpm: Option<f32>,
        popularity: DiscoveryPopularity,
        limit: usize,
    ) -> RadioMixResult {
        if limit == 0 {
            mix.tracks.clear();
            return mix;
        }
        self.enrich_radio_with_acoustic_dials_filtered(
            mix,
            target_energy,
            target_valence,
            target_bpm,
            popularity,
            limit,
            &[],
            true,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn enrich_radio_with_acoustic_dials_filtered(
        &self,
        mut mix: RadioMixResult,
        target_energy: Option<f32>,
        target_valence: Option<f32>,
        target_bpm: Option<f32>,
        popularity: DiscoveryPopularity,
        limit: usize,
        exclude_uris: &[String],
        preserve_seed: bool,
    ) -> RadioMixResult {
        if limit == 0 {
            mix.tracks.clear();
            return mix;
        }
        if (target_energy.is_none() && target_valence.is_none() && target_bpm.is_none())
            || !self.api.auth().status().connected
        {
            return mix;
        }
        let seed_ids: Vec<String> = mix
            .tracks
            .iter()
            .filter_map(|t| {
                extract_spotify_id_from_uri(&t.id).or_else(|| extract_spotify_id_from_uri(&t.uri))
            })
            .take(5)
            .collect();
        if seed_ids.is_empty() {
            return mix;
        }
        let pop_target = match popularity {
            DiscoveryPopularity::Mainstream => Some(75),
            DiscoveryPopularity::Balanced => None,
            DiscoveryPopularity::DeepCuts => Some(35),
        };
        let recs = match self
            .reccobeats
            .recommend(&ReccoBeatsRecParams {
                seeds: seed_ids,
                negative_seeds: Vec::new(),
                size: (limit * 2).clamp(12, 40),
                popularity: pop_target,
                target_bpm,
                target_energy,
                target_valence,
                ..ReccoBeatsRecParams::default()
            })
            .await
        {
            Ok(v) => v,
            Err(_) => return mix,
        };
        let excluded: HashSet<&str> = exclude_uris.iter().map(String::as_str).collect();
        let ids: Vec<String> = recs
            .into_iter()
            .filter(|r| {
                !excluded.contains(r.uri.as_str()) && !excluded.contains(r.spotify_id.as_str())
            })
            .map(|r| r.spotify_id)
            .take(limit.min(50))
            .collect();
        if ids.is_empty() {
            return mix;
        }
        let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        if let Ok(hydrated) = self.api.tracks(&id_refs).await {
            let blocklist = BlocklistFilter::load(&self.store).unwrap_or_default();
            let mut merged = Vec::new();
            let mut seen = HashSet::new();
            // Keep seed track first only when requested (e.g. Song Radio).
            if preserve_seed
                && matches!(mix.seed, RadioSeed::Track { .. })
                && let Some(first) = mix.tracks.first().cloned()
                && seen.insert(first.uri.clone())
            {
                merged.push(first);
            }
            for tr in hydrated.into_iter().flatten() {
                if merged.len() >= limit {
                    break;
                }
                if tr.uri.starts_with("spotify:track:")
                    && !excluded.contains(tr.uri.as_str())
                    && !blocklist.blocks_track(&tr)
                    && seen.insert(tr.uri.clone())
                {
                    merged.push(tr);
                }
            }
            for tr in mix.tracks {
                if merged.len() >= limit {
                    break;
                }
                if !excluded.contains(tr.uri.as_str())
                    && !blocklist.blocks_track(&tr)
                    && seen.insert(tr.uri.clone())
                {
                    merged.push(tr);
                }
            }
            mix.tracks = merged;
            mix.source = RadioSource::Hybrid;
        }
        mix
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

    pub async fn genre_explore(
        &self,
        genre: &str,
        year: Option<u16>,
        limit: usize,
    ) -> Result<Vec<Track>, DiscoveryError> {
        let mut query = format!("genre:\"{}\"", resolver::sanitize_search_term(genre));
        if let Some(y) = year {
            query.push_str(&format!(" year:{y}"));
        }
        let blocklist = BlocklistFilter::load(&self.store).unwrap_or_default();
        let tracks = self.api.search_tracks_paginated(&query, limit).await?;
        Ok(tracks
            .into_iter()
            .filter(|t| !blocklist.blocks_track(t))
            .collect())
    }

    /// Resolves "Fans Also Like" similar artists using Last.fm `artist.getSimilar`
    /// and Spotify catalog resolution, cached for 7 days in `similar_artists_cache`.
    pub async fn similar_artists(
        &self,
        artist_id: &str,
        artist_name: &str,
        lastfm_api_key: &str,
        limit: usize,
    ) -> Vec<Artist> {
        const TTL_7D: i64 = 7 * 24 * 3600;
        let max_items = limit.clamp(1, 12);
        let blocklist = BlocklistFilter::load(&self.store).unwrap_or_default();
        if let Ok(Some(cached_json)) = self.store.get_similar_artists_cache(artist_id, TTL_7D)
            && let Ok(artists) = serde_json::from_str::<Vec<Artist>>(&cached_json)
            && !artists.is_empty()
        {
            return artists
                .into_iter()
                .filter(|a| !blocklist.blocks_candidate(&a.name))
                .take(max_items)
                .collect();
        }

        let mut candidate_names: Vec<String> = Vec::new();
        if !lastfm_api_key.trim().is_empty()
            && let Ok(hits) = self
                .lastfm
                .artist_similar(lastfm_api_key, artist_name, max_items + 4)
                .await
        {
            for h in hits {
                if !h.name.trim().is_empty() && !h.name.eq_ignore_ascii_case(artist_name) {
                    candidate_names.push(h.name);
                }
            }
        }

        let mut resolved: Vec<Artist> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        seen_ids.insert(artist_id.to_owned());

        for name in candidate_names.into_iter().take(max_items + 2) {
            if resolved.len() >= max_items {
                break;
            }
            if let Ok(res) = self
                .api
                .search(&name, &[spite_api::SearchType::Artist], 3, 0)
                .await
                && let Some(paging) = res.artists
                && let Some(matched) = paging.items.into_iter().find(|a| {
                    !a.id.is_empty()
                        && !seen_ids.contains(&a.id)
                        && (a.name.eq_ignore_ascii_case(&name)
                            || a.name
                                .to_ascii_lowercase()
                                .contains(&name.to_ascii_lowercase()))
                })
            {
                seen_ids.insert(matched.id.clone());
                resolved.push(matched);
            }
        }

        if !resolved.is_empty()
            && let Ok(json) = serde_json::to_string(&resolved)
        {
            let _ = self.store.put_similar_artists_cache(artist_id, &json);
        }
        resolved
    }

    /// Loads (or builds & caches for 24h) a playable Genre/Mood mix for a curated browse card.
    pub async fn load_genre_mix(
        &self,
        slug: &str,
        lastfm_api_key: &str,
        force_refresh: bool,
    ) -> Result<MadeForYouMix, DiscoveryError> {
        const TTL_24H: i64 = 24 * 3600;
        let card =
            crate::genres::find_genre_card(slug).unwrap_or(&crate::genres::GENRE_BROWSE_CARDS[0]);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        if !force_refresh
            && let Ok(Some((_, cached_json))) = self.store.get_genre_mix_cache(card.slug, TTL_24H)
            && let Ok(tracks) = serde_json::from_str::<Vec<Track>>(&cached_json)
            && !tracks.is_empty()
        {
            let blocklist = BlocklistFilter::load(&self.store).unwrap_or_default();
            let tracks: Vec<Track> = tracks
                .into_iter()
                .filter(|t| !blocklist.blocks_track(t))
                .collect();
            let cover_urls: Vec<String> = tracks
                .iter()
                .filter_map(|t| t.album.images.first().map(|i| i.url.clone()))
                .take(4)
                .collect();
            return Ok(MadeForYouMix {
                id: format!("genre:{}", card.slug),
                kind: MadeForYouKind::DailyMix,
                title: card.title.to_owned(),
                subtitle: card.subtitle.to_owned(),
                description: format!("Curated {} tracks.", card.title),
                accent_hint: format!(
                    "#{:02x}{:02x}{:02x}",
                    card.accent_rgb[0], card.accent_rgb[1], card.accent_rgb[2]
                ),
                cover_urls,
                tracks,
                updated_at: now,
            });
        }

        let blocklist = BlocklistFilter::load(&self.store).unwrap_or_default();
        let mut tracks: Vec<Track> = Vec::new();
        let mut seen_uris: HashSet<String> = HashSet::new();

        // 1. Try Last.fm tag.getTopTracks when configured and resolve via cached URI map.
        if !lastfm_api_key.trim().is_empty()
            && let Ok(hits) = self
                .lastfm
                .tag_top_tracks(lastfm_api_key, card.tag, 18)
                .await
        {
            for hit in hits {
                if tracks.len() >= 20 {
                    break;
                }
                if blocklist.blocks_candidate(&hit.artist) {
                    continue;
                }
                if let Ok(Some(t)) = self.resolve_track(&hit.artist, &hit.name, true).await
                    && !t.uri.is_empty()
                    && !blocklist.blocks_track(&t)
                    && seen_uris.insert(t.uri.clone())
                {
                    tracks.push(t);
                }
            }
        }

        // 2. Top up via Spotify Personal-tier search (`genre:"..."`).
        if tracks.len() < 15
            && let Ok(sp_tracks) = self.genre_explore(card.tag, None, 20).await
        {
            for t in sp_tracks {
                if tracks.len() >= 25 {
                    break;
                }
                if !t.uri.is_empty() && seen_uris.insert(t.uri.clone()) {
                    tracks.push(t);
                }
            }
        }

        if !tracks.is_empty()
            && let Ok(json) = serde_json::to_string(&tracks)
        {
            let _ = self.store.put_genre_mix_cache(card.slug, card.title, &json);
        }

        let cover_urls: Vec<String> = tracks
            .iter()
            .filter_map(|t| t.album.images.first().map(|i| i.url.clone()))
            .take(4)
            .collect();

        Ok(MadeForYouMix {
            id: format!("genre:{}", card.slug),
            kind: MadeForYouKind::DailyMix,
            title: card.title.to_owned(),
            subtitle: card.subtitle.to_owned(),
            description: format!("Curated {} tracks.", card.title),
            accent_hint: format!(
                "#{:02x}{:02x}{:02x}",
                card.accent_rgb[0], card.accent_rgb[1], card.accent_rgb[2]
            ),
            cover_urls,
            tracks,
            updated_at: now,
        })
    }
}
