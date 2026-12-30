use std::collections::{BTreeMap, HashSet};

use spite_api::{ApiError, Track};

use super::resolver::{artist_matches, hydrate_cached_track_json, sanitize_search_term};
use super::{
    ArtistRadioResult, BlocklistFilter, DiscoveryEngine, DiscoveryError, DiscoveryPopularity,
    RadioMixResult, RadioOptions, RadioSeed, RadioSource,
};
use crate::listenbrainz::SimilarArtist;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RadioCandidate {
    pub(super) artist: String,
    pub(super) track: String,
}

struct GatheredCandidates {
    similar_artists: Vec<SimilarArtist>,
    candidates: Vec<RadioCandidate>,
    used_lfm_source: bool,
    used_lb_source: bool,
}

impl DiscoveryEngine {
    /// Replacement for Spotify's removed `GET /artists/{id}/top-tracks`: queries
    /// ListenBrainz artist popularity (budgeted to <=3 Spotify search misses,
    /// SQLite cache hits free) and fills with at most 1 Spotify Search call.
    pub async fn artist_top_tracks(
        &self,
        artist_name: &str,
        limit: usize,
    ) -> Result<Vec<Track>, DiscoveryError> {
        let blocklist = BlocklistFilter::load(&self.store).unwrap_or_default();
        if blocklist.blocks_candidate(artist_name) {
            return Ok(Vec::new());
        }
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
                    && !blocklist.blocks_track(&track)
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
                                && !blocklist.blocks_track(&track)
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
        let limit = opts.limit.max(1);
        let blocklist = BlocklistFilter::load(&self.store)?;
        let lastfm_key = opts
            .lastfm_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty());

        let allow_upstream_http = !cache_only_sources && opts.allow_network_resolve;
        let gathered = self
            .gather_radio_candidates(
                &opts.seed,
                opts.popularity,
                limit,
                lastfm_key,
                allow_upstream_http,
                &blocklist,
            )
            .await;

        let authenticated = self.api.auth().status().connected;
        let allow_network = opts.allow_network_resolve && authenticated;
        let mut searches_remaining = if allow_network {
            opts.max_spotify_searches
        } else {
            0
        };
        let mut quota_limited = false;
        let mut seen_uris: HashSet<String> = opts
            .exclude_uris
            .iter()
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty())
            .collect();
        let mut tracks: Vec<Track> = Vec::new();

        // Spotify-style Song Radio: resolve and include the seed song at #1 unless
        // excluded (e.g., Autoplay passes include_seed_track = false & exclude_uris).
        let seed_included = self
            .resolve_song_radio_seed(
                &opts,
                &seed_artist,
                allow_network,
                &mut searches_remaining,
                &mut quota_limited,
                &blocklist,
                &mut seen_uris,
                &mut tracks,
            )
            .await;

        let pre_fallback_len = self
            .resolve_and_weave_candidates(
                &opts,
                &seed_artist,
                seed_included,
                &gathered,
                limit,
                allow_network,
                &mut searches_remaining,
                &mut quota_limited,
                &blocklist,
                &mut seen_uris,
                &mut tracks,
            )
            .await?;

        let source = if cache_only_sources {
            RadioSource::Cached
        } else if pre_fallback_len == 0 && !tracks.is_empty() {
            RadioSource::LocalFallback
        } else if gathered.used_lfm_source && gathered.used_lb_source {
            RadioSource::Hybrid
        } else if gathered.used_lfm_source {
            RadioSource::LastFm
        } else if gathered.used_lb_source {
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
            similar_artists: gathered.similar_artists,
            tracks,
            quota_limited,
            ..RadioMixResult::default()
        })
    }

    async fn gather_radio_candidates(
        &self,
        seed: &RadioSeed,
        popularity: DiscoveryPopularity,
        limit: usize,
        lastfm_key: Option<&str>,
        allow_upstream_http: bool,
        blocklist: &BlocklistFilter,
    ) -> GatheredCandidates {
        let seed_artist = seed.seed_artist();
        let (pop_begin, pop_end) = popularity.pop_range();
        let lb_mode = popularity.lb_mode();

        let mut artist_scores: BTreeMap<String, SimilarArtist> = BTreeMap::new();
        let mut lfm_candidates: Vec<(String, String)> = Vec::new();
        let mut lb_candidates: Vec<(String, String)> = Vec::new();

        // 1. Optional Last.fm track similarity (Track seed) & artist similarity
        if let Some(key) = lastfm_key {
            if let Some(seed_track) = seed.seed_track()
                && !seed_artist.is_empty()
                && let Ok(sim_tracks) = self
                    .lastfm_track_similar_cached(key, seed_artist, seed_track, allow_upstream_http)
                    .await
            {
                for hit in sim_tracks.into_iter().take(25) {
                    lfm_candidates.push((hit.artist, hit.name));
                }
            }

            if !seed_artist.is_empty()
                && let Ok(sim_artists) = self
                    .lastfm_artist_similar_cached(key, seed_artist, allow_upstream_http)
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
                .find_artist_mbid_cached(seed_artist, allow_upstream_http)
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

        let used_lfm_source = !lfm_candidates.is_empty();
        let used_lb_source = !lb_candidates.is_empty();
        let candidates = interleave_candidates(lfm_candidates, lb_candidates);

        GatheredCandidates {
            similar_artists,
            candidates,
            used_lfm_source,
            used_lb_source,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve_song_radio_seed(
        &self,
        opts: &RadioOptions,
        seed_artist: &str,
        allow_network: bool,
        searches_remaining: &mut usize,
        quota_limited: &mut bool,
        blocklist: &BlocklistFilter,
        seen_uris: &mut HashSet<String>,
        tracks: &mut Vec<Track>,
    ) -> bool {
        if !opts.include_seed_track || seed_artist.is_empty() {
            return false;
        }
        let Some(seed_track_name) = opts.seed.seed_track() else {
            return false;
        };
        match self
            .resolve_track_budgeted(
                seed_artist,
                seed_track_name,
                allow_network,
                searches_remaining,
            )
            .await
        {
            Ok(Some(seed_t)) => {
                if !seed_t.uri.is_empty()
                    && !blocklist.blocks_track(&seed_t)
                    && seen_uris.insert(seed_t.uri.clone())
                {
                    tracks.push(seed_t);
                    return true;
                }
            }
            Ok(None) => {}
            Err(DiscoveryError::Spotify(
                ApiError::QuotaExceeded { .. } | ApiError::RateLimited { .. },
            )) => {
                *quota_limited = true;
            }
            Err(err) => {
                log::debug!(
                    "seed track resolve skipped for {seed_artist} — {seed_track_name}: {err}"
                );
            }
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve_and_weave_candidates(
        &self,
        opts: &RadioOptions,
        seed_artist: &str,
        seed_included: bool,
        gathered: &GatheredCandidates,
        limit: usize,
        allow_network: bool,
        searches_remaining: &mut usize,
        quota_limited: &mut bool,
        blocklist: &BlocklistFilter,
        seen_uris: &mut HashSet<String>,
        tracks: &mut Vec<Track>,
    ) -> Result<usize, DiscoveryError> {
        let seed_track_lower = opts.seed.seed_track().map(|s| s.to_lowercase());
        let seed_artist_lower = seed_artist.to_lowercase();

        for cand in &gathered.candidates {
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
                    searches_remaining,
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
                    *quota_limited = true;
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
            && !blocklist.blocks_candidate(seed_artist)
            && !*quota_limited
        {
            let mut seed_artist_extras =
                self.local_artist_tracks(seed_artist, blocklist, seen_uris, 2)?;
            if seed_artist_extras.len() < 2 && allow_network && *searches_remaining > 0 {
                let clean_artist = sanitize_search_term(seed_artist);
                if !clean_artist.is_empty() {
                    let query = format!("artist:\"{clean_artist}\"");
                    if let Ok(found) = self.api.search_tracks_paginated(&query, 5).await {
                        for t in found {
                            if seed_artist_extras.len() >= 2 {
                                break;
                            }
                            if !t.uri.is_empty()
                                && artist_matches(seed_artist, &t.artists)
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

        // Local SQLite fallback when quota-blocked, offline, or sparse matches
        let pre_fallback_len = tracks.len();
        if tracks.len() < limit {
            let local = self.local_fallback_tracks(
                seed_artist,
                &gathered.similar_artists,
                blocklist,
                seen_uris,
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

        Ok(pre_fallback_len)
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
        for row in self.store.recent_spotify_history(120)? {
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

        for row in self.store.recent_spotify_history(120)? {
            push_json(&row.track_json);
        }
        for raw in self.store.cached_playlist_tracks_sample(160)? {
            push_json(&raw);
        }

        pool.sort_by_key(|(tier, _)| *tier);
        Ok(pool.into_iter().take(needed).map(|(_, t)| t).collect())
    }
}

pub(super) fn upsert_similar_artist(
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

pub(super) fn interleave_candidates(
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
