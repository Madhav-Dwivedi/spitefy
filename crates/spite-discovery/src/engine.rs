use std::collections::HashSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use spite_api::{ApiError, SearchType, SimpleAlbum, SpotifyApiClient, TimeRange, Track};
use spite_store::Store;
use thiserror::Error;

use crate::listenbrainz::{
    CreatedForPlaylist, FreshRelease, ListenBrainzClient, ListenBrainzError, SimilarArtist,
};

const ARTIST_RELEASE_TTL_SECS: i64 = 12 * 3600;
const FRESH_RELEASE_CACHE_TTL_SECS: i64 = 6 * 3600;
const URI_MAPPING_TTL_SECS: i64 = 14 * 24 * 3600;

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenreShelf {
    pub label: String,
    pub query: String,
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
/// public ListenBrainz discovery feeds, and persistent SQLite caching.
pub struct DiscoveryEngine {
    api: Arc<SpotifyApiClient>,
    store: Arc<Store>,
    lb: ListenBrainzClient,
}

impl DiscoveryEngine {
    pub fn new(api: Arc<SpotifyApiClient>, store: Arc<Store>) -> Arc<Self> {
        Arc::new(Self {
            api,
            store,
            lb: ListenBrainzClient::new(),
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
            && let Ok(Some(mbid)) = self.lb.find_artist_mbid(artist_name).await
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

    /// Builds a radio queue & similar artists list via ListenBrainz LB Radio,
    /// resolved to playable Spotify URIs and cached in SQLite.
    pub async fn artist_radio(
        &self,
        artist_name: &str,
        limit: usize,
    ) -> Result<ArtistRadioResult, DiscoveryError> {
        let mbid = self
            .lb
            .find_artist_mbid(artist_name)
            .await?
            .unwrap_or_default();
        if mbid.is_empty() {
            return Ok(ArtistRadioResult {
                seed_artist: artist_name.to_owned(),
                similar_artists: Vec::new(),
                tracks: Vec::new(),
            });
        }
        let (similar_artists, mut lb_tracks) = self.lb.artist_radio(&mbid, "medium", 10).await?;
        lb_tracks.sort_by_key(|t| std::cmp::Reverse(t.total_listen_count));

        let candidate_cap = limit.saturating_mul(3).max(15);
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
            match self.lb.recording_names(&refs).await {
                Ok(names) => {
                    for item in &mut lb_tracks {
                        if item.recording_name.is_empty()
                            && let Some(name) = names.get(&item.recording_mbid)
                        {
                            item.recording_name = name.clone();
                        }
                    }
                }
                Err(err) => {
                    log::debug!("failed to enrich ListenBrainz radio recording names: {err}");
                }
            }
        }

        let authenticated = self.api.auth().status().connected;
        let mut tracks = Vec::new();
        let mut seen = HashSet::new();
        for item in lb_tracks {
            if tracks.len() >= limit {
                break;
            }
            if item.recording_name.is_empty() {
                continue;
            }
            match self
                .resolve_track(&item.similar_artist_name, &item.recording_name, authenticated)
                .await
            {
                Ok(Some(track)) => {
                    if seen.insert(track.uri.clone()) {
                        tracks.push(track);
                    }
                }
                Ok(None) => {}
                Err(DiscoveryError::Spotify(ApiError::QuotaExceeded { .. })) => break,
                Err(err) => return Err(err),
            }
        }
        Ok(ArtistRadioResult {
            seed_artist: artist_name.to_owned(),
            similar_artists,
            tracks,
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
        Ok(self.lb.user_created_for_playlists(username).await?)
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
}

#[cfg(test)]
mod tests {
    use super::*;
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

        // Even with allow_network = false, cached resolution succeeds immediately.
        let resolved = engine
            .resolve_track("Massive Attack", "Teardrop", false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(resolved.uri, "spotify:track:t1");
        assert_eq!(resolved.name, "Teardrop");
    }
}
