use std::collections::HashSet;

use spite_api::{ApiError, SimpleAlbum, TimeRange};

use super::resolver::{hydrate_cached_track_json, normalized_tokens, now_epoch_secs};
use super::{
    ARTIST_RELEASE_TTL_SECS, BlocklistFilter, DiscoveryEngine, DiscoveryError,
    EMPTY_ARTIST_RELEASE_SENTINEL_ID, FRESH_RELEASE_CACHE_TTL_SECS, ResolvedAlbum,
};
use crate::listenbrainz::FreshRelease;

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

impl DiscoveryEngine {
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

        let blocklist = BlocklistFilter::load(&self.store)?;
        let rows = self.store.latest_artist_releases(limit.saturating_mul(3))?;
        let albums: Vec<SimpleAlbum> = rows
            .into_iter()
            .filter(|row| row.album_id != EMPTY_ARTIST_RELEASE_SENTINEL_ID)
            .filter_map(|row| serde_json::from_str::<SimpleAlbum>(&row.album_json).ok())
            .filter(|alb| {
                !alb.artists
                    .iter()
                    .any(|a| blocklist.blocks_candidate(&a.name))
            })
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
                let _ =
                    self.store
                        .set_api_cache(&cache_key, None, &json, FRESH_RELEASE_CACHE_TTL_SECS);
            }
            fetched
        };

        let blocklist = BlocklistFilter::load(&self.store)?;
        let authenticated = self.api.auth().status().connected;
        let mut out = Vec::with_capacity(resolve_limit.min(releases.len()));
        for release in releases.into_iter().take(resolve_limit) {
            if blocklist.blocks_candidate(&release.artist_credit_name) {
                continue;
            }
            let spotify_album = self.resolve_album(&release, authenticated).await?;
            if let Some(ref alb) = spotify_album
                && alb
                    .artists
                    .iter()
                    .any(|a| blocklist.blocks_candidate(&a.name))
            {
                continue;
            }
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
        if let Ok(history) = self.store.recent_spotify_history(80) {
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
        let lb_user = lb_username.map(str::trim).filter(|s| !s.is_empty());
        let lb_candidates = if let Some(user) = lb_user {
            let cache_key = format!("lb:user_fresh:{}:{days}", user.to_lowercase());
            if let Some(cached) = self.store.get_api_cache(&cache_key)?
                && cached.is_fresh
            {
                serde_json::from_str::<Vec<FreshRelease>>(&cached.payload_json).unwrap_or_default()
            } else {
                match self
                    .lb
                    .user_fresh_releases(user, days, "release_date")
                    .await
                {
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
                .map_or(a.release.release_date.as_str(), |al| {
                    al.release_date.as_str()
                });
            let db = b
                .spotify_album
                .as_ref()
                .map_or(b.release.release_date.as_str(), |al| {
                    al.release_date.as_str()
                });
            db.cmp(da)
                .then_with(|| a.release.release_name.cmp(&b.release.release_name))
        });
        out.truncate(limit);
        Ok(out)
    }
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

fn release_within_days(release_date: &str, days: u16, now_secs: i64) -> bool {
    let trimmed = release_date.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut parts = trimmed.split('-');
    let Some(year) = parts.next().and_then(|s| s.parse::<i64>().ok()) else {
        return false;
    };
    let month_opt = parts.next().and_then(|s| s.parse::<i64>().ok());
    let day_opt = parts.next().and_then(|s| s.parse::<i64>().ok());
    let today_days = now_secs.div_euclid(86_400);

    match (month_opt, day_opt) {
        (Some(m), Some(d)) => {
            let rel_days = spite_store::days_from_civil(year, m.clamp(1, 12), d.clamp(1, 31));
            let delta = today_days - rel_days;
            delta >= 0 && delta <= i64::from(days)
        }
        (Some(m), None) => {
            // Year-month precision: accept if any day in that month falls within `[today - days, today]`.
            let start = spite_store::days_from_civil(year, m.clamp(1, 12), 1);
            let end = spite_store::days_from_civil(
                if m == 12 { year + 1 } else { year },
                if m == 12 { 1 } else { m.clamp(1, 12) + 1 },
                1,
            ) - 1;
            let earliest = today_days - i64::from(days);
            start <= today_days && end >= earliest
        }
        (None, _) => {
            // Year-only precision: accept only if that year overlaps `[today - days, today]`.
            let start = spite_store::days_from_civil(year, 1, 1);
            let end = spite_store::days_from_civil(year + 1, 1, 1) - 1;
            let earliest = today_days - i64::from(days);
            start <= today_days && end >= earliest
        }
    }
}
