mod mixes;
mod radio;
mod releases;
mod resolver;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use spite_api::{ApiError, Artist, SimpleAlbum, SpotifyApiClient, Track};
use spite_store::Store;
use thiserror::Error;

use crate::lastfm::LastFmClient;
use crate::listenbrainz::{
    CreatedForTrack, FreshRelease, ListenBrainzClient, ListenBrainzError, SimilarArtist,
};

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
        track
            .artists
            .iter()
            .any(|a| self.blocks_candidate(&a.name))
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
        Ok(self.api.search_tracks_paginated(&query, limit).await?)
    }
}
