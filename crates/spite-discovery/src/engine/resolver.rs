use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::Value;
use spite_api::{ApiError, Image, SearchType, SimpleAlbum, SimpleArtist, Track};

use super::{
    BlocklistFilter, CREATED_FOR_CACHE_TTL_SECS, DiscoveryEngine, DiscoveryError,
    JSPF_CACHE_TTL_SECS, MBID_CACHE_TTL_SECS, NEGATIVE_URI_MAPPING_TTL_SECS,
    RADIO_CACHE_TTL_SECS, ResolvedLbPlaylist, URI_MAPPING_TTL_SECS,
};
use crate::listenbrainz::{
    CreatedForPlaylist, CreatedForTrack, FreshRelease, LbRadioTrack, SimilarArtist,
    extract_playlist_mbid,
};

impl DiscoveryEngine {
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
                    log::debug!(
                        "JSPF resolve error for {} — {}: {err}",
                        item.artist,
                        item.title
                    );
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
        if let Some(cached) = self
            .store
            .get_discovery_mapping(&key, URI_MAPPING_TTL_SECS)?
        {
            let expired_negative = cached.spotify_uri.is_none()
                && now_epoch_secs()
                    >= cached
                        .resolved_at
                        .saturating_add(NEGATIVE_URI_MAPPING_TTL_SECS);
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

    pub(super) async fn resolve_album_budgeted(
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
        if let Some(cached) = self
            .store
            .get_discovery_mapping(&key, URI_MAPPING_TTL_SECS)?
        {
            let expired_negative = cached.spotify_uri.is_none()
                && now_epoch_secs()
                    >= cached
                        .resolved_at
                        .saturating_add(NEGATIVE_URI_MAPPING_TTL_SECS);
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
        if let Some(cached) = self
            .store
            .get_discovery_mapping(&key, URI_MAPPING_TTL_SECS)?
        {
            let expired_negative = cached.spotify_uri.is_none()
                && now_epoch_secs()
                    >= cached
                        .resolved_at
                        .saturating_add(NEGATIVE_URI_MAPPING_TTL_SECS);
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
    pub(super) async fn resolve_track_budgeted(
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
        if let Some(cached) = self
            .store
            .get_discovery_mapping(&key, URI_MAPPING_TTL_SECS)?
        {
            let expired_negative = cached.spotify_uri.is_none()
                && now_epoch_secs()
                    >= cached
                        .resolved_at
                        .saturating_add(NEGATIVE_URI_MAPPING_TTL_SECS);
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

    pub(super) async fn find_artist_mbid_cached(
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

    pub(super) async fn lb_radio_cached(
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
            && let Ok(parsed) = serde_json::from_str::<(Vec<SimilarArtist>, Vec<LbRadioTrack>)>(
                &cached.payload_json,
            )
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

    pub(super) fn store_lb_radio_cache(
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

    pub(super) async fn lastfm_track_similar_cached(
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

    pub(super) async fn lastfm_artist_similar_cached(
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

    pub(super) async fn lastfm_artist_top_cached(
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
}

pub(super) fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(super) fn sanitize_search_term(raw: &str) -> String {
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

pub(super) fn normalized_tokens(raw: &str) -> Vec<String> {
    let stripped = strip_bracketed_suffixes(raw).to_lowercase();
    let mut tokens = Vec::new();
    for part in stripped.split(|c: char| !c.is_alphanumeric()) {
        if !part.is_empty() && !tokens.iter().any(|t| t == part) {
            tokens.push(part.to_owned());
        }
    }
    tokens
}

pub(super) fn artist_matches(expected_artist: &str, candidate_artists: &[SimpleArtist]) -> bool {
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

pub(super) fn track_matches_query(
    expected_artist: &str,
    expected_title: &str,
    candidate: &Track,
) -> bool {
    artist_matches(expected_artist, &candidate.artists)
        && title_tokens_match(expected_title, &candidate.name)
}

pub(super) fn album_matches_query(
    expected_artist: &str,
    expected_album: &str,
    candidate: &SimpleAlbum,
) -> bool {
    artist_matches(expected_artist, &candidate.artists)
        && title_tokens_match(expected_album, &candidate.name)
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
