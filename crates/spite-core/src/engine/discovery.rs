use std::sync::Arc;
use std::time::Duration;

use spite_api::{Artist, TimeRange, Track as ApiTrack};
use spite_discovery::{
    DiscoveryEngine, DiscoveryPopularity, FlowMode, RadioMixResult, RadioOptions, RadioSeed,
    RecencyWindow, ResolvedLbPlaylist, TasteProfile,
};
use spite_store::BlocklistEntry;

use super::catalog::read_cached_json;
use super::{AppEngine, AppError};
use crate::autoplay::MANUAL_PLAY_DEBOUNCE;
use crate::model::{
    AlbumSummary, DiscoverFeed, HomeDiscoveryMix, PersonalMix, PlaylistSummary, TrackRef,
    TrackSource,
};

impl AppEngine {
    pub async fn load_discover(&self, fresh_days: u16) -> Result<DiscoverFeed, AppError> {
        let lb_user = self.settings.lock().listenbrainz_username.trim().to_owned();
        let lb_opt = (!lb_user.is_empty()).then_some(lb_user.as_str());
        let connected = self.auth.status().connected;

        let radar = if connected {
            self.discovery
                .release_radar(20, 8)
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let mut taste_artists: Vec<String> = Vec::new();
        for a in &radar {
            for art in &a.artists {
                if !art.name.trim().is_empty() {
                    taste_artists.push(art.name.clone());
                }
            }
        }
        if let Some(cached_top) =
            read_cached_json::<Vec<Artist>>(&self.store, "spotify:top_artists:short_term")
        {
            for art in cached_top {
                if !art.name.trim().is_empty() {
                    taste_artists.push(art.name);
                }
            }
        }

        let (fresh, created_for_playlists, made_for_you) = tokio::join!(
            self.discovery
                .personalized_fresh_releases(fresh_days, 16, lb_opt, &taste_artists),
            self.discovery.listenbrainz_personal_playlists(&lb_user),
            self.load_made_for_you_mixes(false),
        );
        Ok(DiscoverFeed {
            release_radar: radar.iter().map(AlbumSummary::from).collect(),
            fresh_releases: fresh.unwrap_or_default(),
            genre_shelves: DiscoveryEngine::curated_genres(),
            created_for_playlists: created_for_playlists.unwrap_or_default(),
            made_for_you: made_for_you.unwrap_or_default(),
        })
    }

    pub async fn load_made_for_you_mixes(
        &self,
        force_refresh: bool,
    ) -> Result<Vec<PersonalMix>, AppError> {
        let connected = self.auth.status().connected;
        let (local_hour, utc_offset_secs) = local_hour_and_utc_offset();

        let short_term_tracks =
            match read_cached_json::<Vec<ApiTrack>>(&self.store, "spotify:top_tracks:short_term") {
                Some(v) => v,
                None if connected => match self.api.top_tracks(TimeRange::ShortTerm, 30, 0).await {
                    Ok(p) => {
                        if let Ok(json) = serde_json::to_string(&p.items) {
                            let _ = self.store.set_api_cache(
                                "spotify:top_tracks:short_term",
                                None,
                                &json,
                                6 * 3600,
                            );
                        }
                        p.items
                    }
                    Err(_) => Vec::new(),
                },
                None => Vec::new(),
            };

        let long_term_tracks =
            match read_cached_json::<Vec<ApiTrack>>(&self.store, "spotify:top_tracks:long_term") {
                Some(v) => v,
                None if connected => match self.api.top_tracks(TimeRange::LongTerm, 30, 0).await {
                    Ok(p) => {
                        if let Ok(json) = serde_json::to_string(&p.items) {
                            let _ = self.store.set_api_cache(
                                "spotify:top_tracks:long_term",
                                None,
                                &json,
                                24 * 3600,
                            );
                        }
                        p.items
                    }
                    Err(_) => Vec::new(),
                },
                None => Vec::new(),
            };

        let top_artists =
            match read_cached_json::<Vec<Artist>>(&self.store, "spotify:top_artists:short_term") {
                Some(v) => v,
                None if connected => {
                    match self.api.top_artists(TimeRange::ShortTerm, 15, 0).await {
                        Ok(p) => {
                            if let Ok(json) = serde_json::to_string(&p.items) {
                                let _ = self.store.set_api_cache(
                                    "spotify:top_artists:short_term",
                                    None,
                                    &json,
                                    6 * 3600,
                                );
                            }
                            p.items
                        }
                        Err(_) => Vec::new(),
                    }
                }
                None => Vec::new(),
            };

        let saved_tracks =
            match read_cached_json::<Vec<ApiTrack>>(&self.store, "spotify:saved_tracks:30") {
                Some(v) => v,
                None if connected => match self.api.saved_tracks(30, 0).await {
                    Ok(p) => {
                        let tracks: Vec<ApiTrack> = p.items.into_iter().map(|s| s.track).collect();
                        if let Ok(json) = serde_json::to_string(&tracks) {
                            let _ = self.store.set_api_cache(
                                "spotify:saved_tracks:30",
                                None,
                                &json,
                                6 * 3600,
                            );
                        }
                        tracks
                    }
                    Err(_) => Vec::new(),
                },
                None => Vec::new(),
            };

        let recently_played =
            match read_cached_json::<Vec<ApiTrack>>(&self.store, "spotify:recently_played:30") {
                Some(v) => v,
                None if connected => match self.api.recently_played(30).await {
                    Ok(p) => {
                        let tracks: Vec<ApiTrack> = p.items.into_iter().map(|i| i.track).collect();
                        if let Ok(json) = serde_json::to_string(&tracks) {
                            let _ = self.store.set_api_cache(
                                "spotify:recently_played:30",
                                None,
                                &json,
                                900,
                            );
                        }
                        tracks
                    }
                    Err(_) => Vec::new(),
                },
                None => Vec::new(),
            };

        let (lb_user, lastfm_key, recency_window, allow_explicit) = {
            let s = self.settings.lock();
            let lb = s.listenbrainz_username.trim().to_owned();
            let lfm = s.lastfm_api_key.trim().to_owned();
            let rw = RecencyWindow::from_key(&s.discovery_recency_window);
            (
                (!lb.is_empty()).then_some(lb),
                (!lfm.is_empty()).then_some(lfm),
                rw,
                s.allow_explicit,
            )
        };

        let profile = TasteProfile {
            short_term_tracks,
            long_term_tracks,
            top_artists,
            recently_played,
            saved_tracks,
            local_hour,
            utc_offset_secs,
            recency_window,
        };

        let mut raw = self
            .discovery
            .build_made_for_you_mixes(
                &profile,
                lb_user.as_deref(),
                lastfm_key.as_deref(),
                connected,
                force_refresh,
            )
            .await?;
        if !allow_explicit {
            for mix in &mut raw {
                mix.tracks.retain(|t| !t.explicit);
            }
        }
        Ok(raw.iter().map(PersonalMix::from).collect())
    }

    pub async fn set_autoplay_enabled(self: &Arc<Self>, enabled: bool) -> Result<(), AppError> {
        self.save_settings(|s| s.autoplay_enabled = enabled)?;
        self.autoplay.set_enabled(enabled);
        if !enabled {
            self.playback.set_autoplay_uris(Vec::new());
        }
        self.sync_state();
        if enabled {
            self.spawn_autoplay_check();
        }
        Ok(())
    }

    pub fn set_autoplay_suppressed(self: &Arc<Self>, suppressed: bool) {
        self.autoplay.set_suppressed(suppressed);
        self.sync_state();
        if !suppressed {
            self.spawn_autoplay_check();
        }
    }

    pub async fn set_discovery_popularity(
        &self,
        popularity: DiscoveryPopularity,
    ) -> Result<(), AppError> {
        self.save_settings(|s| s.discovery_popularity = popularity.key().to_owned())?;
        Ok(())
    }

    pub async fn set_discovery_recency_window(
        &self,
        window: RecencyWindow,
    ) -> Result<(), AppError> {
        self.save_settings(|s| s.discovery_recency_window = window.key().to_owned())?;
        Ok(())
    }

    pub async fn set_reccobeats_enabled(&self, enabled: bool) -> Result<(), AppError> {
        self.save_settings(|s| s.reccobeats_enabled = enabled)?;
        Ok(())
    }

    pub async fn build_radio(
        &self,
        seed: RadioSeed,
        popularity: DiscoveryPopularity,
        limit: usize,
    ) -> Result<RadioMixResult, AppError> {
        self.build_radio_with_flow(seed, popularity, limit, FlowMode::Default, None, None, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn build_radio_with_flow(
        &self,
        seed: RadioSeed,
        popularity: DiscoveryPopularity,
        limit: usize,
        flow_mode: FlowMode,
        target_energy: Option<f32>,
        target_valence: Option<f32>,
        target_bpm: Option<f32>,
    ) -> Result<RadioMixResult, AppError> {
        let (key, reccobeats_enabled, allow_explicit) = {
            let s = self.settings.lock();
            let trimmed = s.lastfm_api_key.trim();
            (
                (!trimmed.is_empty()).then(|| trimmed.to_owned()),
                s.reccobeats_enabled,
                s.allow_explicit,
            )
        };
        let mut mix = self
            .discovery
            .build_radio(RadioOptions {
                seed: seed.clone(),
                popularity,
                limit,
                exclude_uris: Vec::new(),
                lastfm_api_key: key,
                max_spotify_searches: 15,
                allow_network_resolve: true,
                include_seed_track: true,
            })
            .await?;
        if reccobeats_enabled
            && (target_energy.is_some() || target_valence.is_some() || target_bpm.is_some())
        {
            let preserve_seed = matches!(seed, RadioSeed::Track { .. });
            mix = self
                .discovery
                .enrich_radio_with_acoustic_dials_filtered(
                    mix,
                    target_energy,
                    target_valence,
                    target_bpm,
                    popularity,
                    limit,
                    &[],
                    preserve_seed,
                )
                .await;
        }
        if !allow_explicit {
            mix.tracks.retain(|t| !t.explicit);
        }
        let mix = self
            .discovery
            .sequence_radio_mix(mix, flow_mode, reccobeats_enabled)
            .await;
        Ok(mix)
    }

    pub async fn save_radio_as_playlist(
        &self,
        name: &str,
        description: Option<&str>,
        track_uris: &[String],
    ) -> Result<PlaylistSummary, AppError> {
        let mut created = self.create_playlist(name, description, false).await?;
        let valid_uris: Vec<&str> = track_uris
            .iter()
            .map(|u| u.trim())
            .filter(|u| u.starts_with("spotify:track:"))
            .collect();
        let mut added = 0u32;
        for chunk in valid_uris.chunks(100) {
            let resp = self
                .api
                .add_playlist_items(&created.id, chunk, None)
                .await?;
            created.snapshot_id = resp.snapshot_id;
            added = added.saturating_add(chunk.len() as u32);
        }
        created.track_count = created.track_count.max(added);
        Ok(created)
    }

    pub async fn load_listenbrainz_playlist_tracks(
        &self,
        identifier_or_mbid: &str,
        limit: usize,
    ) -> Result<ResolvedLbPlaylist, AppError> {
        let allow_explicit = self.settings.lock().allow_explicit;
        let mut resolved = self
            .discovery
            .resolve_listenbrainz_playlist(identifier_or_mbid, limit, 15)
            .await?;
        if !allow_explicit {
            resolved.tracks.retain(|t| !t.explicit);
        }
        Ok(resolved)
    }

    pub async fn load_home_discovery_mix(
        &self,
        allow_network: bool,
    ) -> Result<Option<HomeDiscoveryMix>, AppError> {
        self.load_home_discovery_mix_internal(allow_network, None)
            .await
    }

    pub(super) async fn load_home_discovery_mix_internal(
        &self,
        allow_network: bool,
        seed_hint: Option<&str>,
    ) -> Result<Option<HomeDiscoveryMix>, AppError> {
        let _guard = self.home_mix_lock.lock().await;

        let mut seed_artist = self
            .playback
            .snapshot()
            .current_track
            .filter(|t| matches!(t.source, TrackSource::Spotify))
            .and_then(|t| t.artists.into_iter().next())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        if seed_artist.is_none()
            && let Ok(history) = self.store.recent_history(10)
        {
            for row in history {
                if let Ok(tr) = serde_json::from_str::<TrackRef>(&row.track_json)
                    && matches!(tr.source, TrackSource::Spotify)
                    && let Some(art) = tr.artists.into_iter().next()
                    && !art.trim().is_empty()
                {
                    seed_artist = Some(art.trim().to_owned());
                    break;
                }
            }
        }

        if seed_artist.is_none()
            && let Ok(cached_tracks) = self.store.cached_playlist_tracks_sample(10)
        {
            for json in cached_tracks {
                if let Ok(tr) = serde_json::from_str::<TrackRef>(&json)
                    && matches!(tr.source, TrackSource::Spotify)
                    && let Some(art) = tr.artists.into_iter().next()
                    && !art.trim().is_empty()
                {
                    seed_artist = Some(art.trim().to_owned());
                    break;
                }
            }
        }

        if seed_artist.is_none()
            && let Some(hint) = seed_hint.map(str::trim).filter(|s| !s.is_empty())
        {
            seed_artist = Some(hint.to_owned());
        }

        if seed_artist.is_none()
            && allow_network
            && self.auth.status().connected
            && let Ok(top) = self.api.top_artists(TimeRange::ShortTerm, 5, 0).await
            && let Some(first) = top.items.into_iter().next()
            && !first.name.trim().is_empty()
        {
            seed_artist = Some(first.name.trim().to_owned());
        }

        let Some(seed) = seed_artist else {
            return Ok(None);
        };

        let (popularity, lastfm_key, allow_explicit) = {
            let s = self.settings.lock();
            let pop = DiscoveryPopularity::from_key(&s.discovery_popularity);
            let k = s.lastfm_api_key.trim();
            (pop, (!k.is_empty()).then(|| k.to_owned()), s.allow_explicit)
        };

        let mut mix = if allow_network {
            self.discovery
                .build_radio(RadioOptions {
                    seed: RadioSeed::Artist { name: seed.clone() },
                    popularity,
                    limit: 12,
                    exclude_uris: Vec::new(),
                    lastfm_api_key: lastfm_key,
                    max_spotify_searches: 8,
                    allow_network_resolve: true,
                    include_seed_track: false,
                })
                .await?
        } else {
            self.discovery
                .cached_home_mix(&seed, popularity, 12, lastfm_key)
                .await?
        };
        if !allow_explicit {
            mix.tracks.retain(|t| !t.explicit);
        }

        Ok(Some(HomeDiscoveryMix {
            seed_artist: seed,
            source: mix.source,
            tracks: mix.tracks.iter().map(TrackRef::from_api_track).collect(),
            cached_only: !allow_network,
            quota_limited: mix.quota_limited,
        }))
    }

    pub fn list_blocklist(&self) -> Result<Vec<BlocklistEntry>, AppError> {
        Ok(self.store.list_blocklist()?)
    }

    pub fn block_track(&self, uri_or_id: &str, display_name: &str) -> Result<(), AppError> {
        self.store
            .add_blocklist_entry("track", uri_or_id, display_name)?;
        let _ = self.store.invalidate_discovery_caches();
        self.refresh_stats_now();
        self.sync_state();
        Ok(())
    }

    pub fn block_artist(&self, artist_name: &str) -> Result<(), AppError> {
        self.store
            .add_blocklist_entry("artist", artist_name, artist_name)?;
        let _ = self.store.invalidate_discovery_caches();
        self.refresh_stats_now();
        self.sync_state();
        Ok(())
    }

    pub fn unblock_entry(&self, kind: &str, target_key: &str) -> Result<(), AppError> {
        let _ = self.store.remove_blocklist_entry(kind, target_key)?;
        let _ = self.store.invalidate_discovery_caches();
        self.refresh_stats_now();
        self.sync_state();
        Ok(())
    }

    pub fn clear_blocklist(&self) -> Result<(), AppError> {
        self.store.clear_blocklist()?;
        let _ = self.store.invalidate_discovery_caches();
        self.refresh_stats_now();
        self.sync_state();
        Ok(())
    }

    pub(super) fn on_manual_play_reset(self: &Arc<Self>) {
        self.autoplay.on_manual_playback_start();
        self.playback.set_autoplay_uris(Vec::new());
        self.sync_state();
        // Soloist's events for this play arrive inside the debounce window. Without a later
        // check, a single track would end in silence although Autoplay is on.
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(MANUAL_PLAY_DEBOUNCE + Duration::from_millis(500)).await;
            engine.trigger_autoplay_check().await;
        });
    }

    pub(super) fn reconcile_autoplay_queue(&self, upcoming_authoritative: bool) {
        let snap = self.playback.snapshot();
        self.autoplay.observe_playback_feedback(&snap, &self.store);
        let cur_uri = snap.current_track.map(|t| t.uri);
        let q = self.playback.queue();
        let active = self.autoplay.prune_with_upcoming(
            cur_uri.as_deref(),
            &q.upcoming,
            upcoming_authoritative,
        );
        self.playback.set_autoplay_uris(active.clone());
        self.jam.reconcile_queue(
            cur_uri.as_deref(),
            &q.upcoming,
            &q.local_queued_uris,
            &active,
        );
    }

    pub(super) fn spawn_autoplay_check(self: &Arc<Self>) {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            engine.trigger_autoplay_check().await;
        });
    }

    pub async fn trigger_autoplay_check(self: &Arc<Self>) -> bool {
        let snapshot = self.playback.snapshot();
        let queue = self.playback.queue();
        let connected = self.auth.status().connected;
        let (popularity, lastfm_key, reccobeats_enabled, allow_explicit) = {
            let s = self.settings.lock();
            let pop = DiscoveryPopularity::from_key(&s.discovery_popularity);
            let k = s.lastfm_api_key.trim();
            (
                pop,
                (!k.is_empty()).then(|| k.to_owned()),
                s.reccobeats_enabled,
                s.allow_explicit,
            )
        };
        let added = self
            .autoplay
            .maybe_refill(
                &self.discovery,
                &self.playback,
                &self.store,
                &snapshot,
                &queue.upcoming,
                connected,
                popularity,
                lastfm_key,
                reccobeats_enabled,
                allow_explicit,
                || self.sync_state(),
            )
            .await;
        self.sync_state();
        added
    }
}

#[cfg(windows)]
pub(super) fn local_hour_and_utc_offset() -> (u8, i64) {
    #[repr(C)]
    struct SystemTimeWin {
        w_year: u16,
        w_month: u16,
        w_day_of_week: u16,
        w_day: u16,
        w_hour: u16,
        w_minute: u16,
        w_second: u16,
        w_milliseconds: u16,
    }
    unsafe extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
    }
    let mut local = SystemTimeWin {
        w_year: 0,
        w_month: 0,
        w_day_of_week: 0,
        w_day: 0,
        w_hour: 0,
        w_minute: 0,
        w_second: 0,
        w_milliseconds: 0,
    };
    unsafe { GetLocalTime(&mut local) };
    let local_hour = (local.w_hour % 24) as u8;
    let now_utc = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let local_days = spite_store::days_from_civil(
        i64::from(local.w_year),
        i64::from(local.w_month.clamp(1, 12)),
        i64::from(local.w_day.clamp(1, 31)),
    );
    let local_secs = local_days * 86_400
        + i64::from(local.w_hour) * 3600
        + i64::from(local.w_minute) * 60
        + i64::from(local.w_second);
    let raw_diff = local_secs - now_utc;
    let rounded = ((raw_diff + if raw_diff >= 0 { 450 } else { -450 }) / 900) * 900;
    (local_hour, rounded.clamp(-12 * 3600, 14 * 3600))
}

#[cfg(not(windows))]
pub(super) fn local_hour_and_utc_offset() -> (u8, i64) {
    let now_utc = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Use TZ / libc localtime offset on Unix where available; otherwise UTC.
    let offset_secs = unix_utc_offset_secs(now_utc);
    let local_ts = now_utc.saturating_add(offset_secs);
    (((local_ts.rem_euclid(86_400)) / 3600) as u8, offset_secs)
}

#[cfg(not(windows))]
fn unix_utc_offset_secs(_now_utc: i64) -> i64 {
    0
}
