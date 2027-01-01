use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use spite_api::ApiError;
use spite_discovery::{
    DiscoveryEngine, DiscoveryError, DiscoveryPopularity, RadioOptions, RadioSeed,
    extract_spotify_id_from_uri,
};
use spite_soloist::RepeatMode;
use spite_store::Store;

use crate::model::{
    AutoplayState, AutoplayStatus, PlaybackSnapshot, PlaybackStatus, PlaybackTarget, TrackRef,
    TrackSource,
};
use crate::playback::{PlaybackController, PlaybackError};

pub(crate) const MANUAL_PLAY_DEBOUNCE: Duration = Duration::from_millis(2500);
const BURST_COOLDOWN: Duration = Duration::from_secs(12);
const QUOTA_COOLDOWN: Duration = Duration::from_secs(300);
const RECENT_URI_CAP: usize = 60;
const RECENT_SEED_CAP: usize = 5;
const TARGET_AUTOPLAY_BUFFER: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoplayDecision {
    Trigger,
    SkipDisabled,
    SkipSuppressed,
    SkipInFlight,
    SkipOffline,
    SkipNotSoloist,
    SkipNotPlaying,
    SkipRepeatEnabled,
    SkipNonSpotifyTrack,
    SkipAlbumContext,
    SkipQueueSufficient,
    SkipDebounce,
}

#[derive(Clone, Debug)]
pub struct AutoplayTriggerContext {
    pub enabled: bool,
    pub suppressed: bool,
    pub in_flight: bool,
    pub connected: bool,
    pub target_is_soloist: bool,
    pub is_album_context: bool,
    pub status: PlaybackStatus,
    pub repeat: RepeatMode,
    pub has_current_spotify_track: bool,
    pub upcoming_len: usize,
    pub since_manual_play: Duration,
    pub since_last_burst: Duration,
    pub quota_paused: bool,
}

/// Pure trigger evaluation enforcing all Autoplay safety & quota guards.
pub fn should_trigger_autoplay(ctx: &AutoplayTriggerContext) -> AutoplayDecision {
    if !ctx.enabled {
        return AutoplayDecision::SkipDisabled;
    }
    if ctx.suppressed {
        return AutoplayDecision::SkipSuppressed;
    }
    if ctx.in_flight {
        return AutoplayDecision::SkipInFlight;
    }
    if !ctx.connected {
        return AutoplayDecision::SkipOffline;
    }
    if !ctx.target_is_soloist {
        return AutoplayDecision::SkipNotSoloist;
    }
    if ctx.status != PlaybackStatus::Playing {
        return AutoplayDecision::SkipNotPlaying;
    }
    if ctx.repeat != RepeatMode::Off {
        return AutoplayDecision::SkipRepeatEnabled;
    }
    if !ctx.has_current_spotify_track {
        return AutoplayDecision::SkipNonSpotifyTrack;
    }
    if ctx.is_album_context && ctx.upcoming_len > 0 {
        return AutoplayDecision::SkipAlbumContext;
    }
    if ctx.upcoming_len > 1 {
        return AutoplayDecision::SkipQueueSufficient;
    }
    if ctx.quota_paused
        || ctx.since_manual_play < MANUAL_PLAY_DEBOUNCE
        || ctx.since_last_burst < BURST_COOLDOWN
    {
        return AutoplayDecision::SkipDebounce;
    }
    AutoplayDecision::Trigger
}

#[derive(Debug)]
struct AutoplayInner {
    enabled: bool,
    sleep_suppressed: bool,
    jam_suppressed: bool,
    in_flight: bool,
    status: AutoplayStatus,
    last_manual_play: Instant,
    last_burst: Option<Instant>,
    quota_limited_until: Option<Instant>,
    queued_uris: Vec<(String, Instant)>,
    recent_uris: VecDeque<String>,
    recent_seed_ids: VecDeque<String>,
    last_observed: Option<ObservedTrack>,
    last_seed: Option<String>,
    last_error: Option<String>,
}

#[derive(Clone, Debug)]
struct ObservedTrack {
    uri: String,
    max_pos_ms: u32,
    duration_ms: u32,
    completed_recorded: bool,
}

impl AutoplayInner {
    fn new(enabled: bool) -> Self {
        let now = Instant::now();
        Self {
            enabled,
            sleep_suppressed: false,
            jam_suppressed: false,
            in_flight: false,
            status: if enabled {
                AutoplayStatus::Idle
            } else {
                AutoplayStatus::Disabled
            },
            // The clock starts at boot, so this can underflow when spitefy autostarts.
            last_manual_play: now.checked_sub(Duration::from_secs(60)).unwrap_or(now),
            last_burst: None,
            quota_limited_until: None,
            queued_uris: Vec::new(),
            recent_uris: VecDeque::with_capacity(RECENT_URI_CAP),
            recent_seed_ids: VecDeque::with_capacity(RECENT_SEED_CAP),
            last_observed: None,
            last_seed: None,
            last_error: None,
        }
    }

    fn effective_idle_status(&self) -> AutoplayStatus {
        if !self.enabled {
            AutoplayStatus::Disabled
        } else if self.jam_suppressed {
            AutoplayStatus::JamPaused
        } else if self.sleep_suppressed {
            AutoplayStatus::Suppressed
        } else if self
            .quota_limited_until
            .is_some_and(|until| Instant::now() < until)
        {
            AutoplayStatus::QuotaLimited
        } else {
            AutoplayStatus::Idle
        }
    }

    fn snapshot_state(&self) -> AutoplayState {
        AutoplayState {
            enabled: self.enabled,
            status: if self.in_flight {
                AutoplayStatus::Buffering
            } else {
                self.effective_idle_status()
            },
            queued_count: self.queued_uris.len(),
            last_seed: self.last_seed.clone(),
            last_error: self.last_error.clone(),
        }
    }

    fn push_recent(&mut self, uri: &str) {
        if uri.is_empty() {
            return;
        }
        if self.recent_uris.iter().any(|u| u == uri) {
            return;
        }
        if self.recent_uris.len() >= RECENT_URI_CAP {
            self.recent_uris.pop_front();
        }
        self.recent_uris.push_back(uri.to_owned());
    }

    fn push_session_seed(&mut self, uri: &str) {
        let Some(id) = extract_spotify_id_from_uri(uri) else {
            return;
        };
        if let Some(pos) = self.recent_seed_ids.iter().position(|s| s == &id) {
            self.recent_seed_ids.remove(pos);
        }
        if self.recent_seed_ids.len() >= RECENT_SEED_CAP {
            self.recent_seed_ids.pop_back();
        }
        self.recent_seed_ids.push_front(id);
    }
}

struct InFlightGuard<'a> {
    inner: &'a Mutex<AutoplayInner>,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        let mut inner = self.inner.lock();
        inner.in_flight = false;
        inner.status = inner.effective_idle_status();
    }
}

pub struct AutoplayCoordinator {
    inner: Mutex<AutoplayInner>,
}

impl AutoplayCoordinator {
    pub fn new(enabled: bool) -> Self {
        Self {
            inner: Mutex::new(AutoplayInner::new(enabled)),
        }
    }

    pub fn state(&self) -> AutoplayState {
        self.inner.lock().snapshot_state()
    }

    pub fn set_enabled(&self, enabled: bool) -> AutoplayState {
        let mut inner = self.inner.lock();
        inner.enabled = enabled;
        if !enabled {
            inner.queued_uris.clear();
            inner.last_error = None;
        }
        if !inner.in_flight {
            inner.status = inner.effective_idle_status();
        }
        inner.snapshot_state()
    }

    pub fn set_suppressed(&self, suppressed: bool) -> AutoplayState {
        let mut inner = self.inner.lock();
        inner.sleep_suppressed = suppressed;
        if !inner.in_flight {
            inner.status = inner.effective_idle_status();
        }
        inner.snapshot_state()
    }

    pub fn set_jam_suppressed(&self, suppressed: bool) -> AutoplayState {
        let mut inner = self.inner.lock();
        if inner.jam_suppressed == suppressed {
            return inner.snapshot_state();
        }
        inner.jam_suppressed = suppressed;
        if !inner.in_flight {
            inner.status = inner.effective_idle_status();
        }
        inner.snapshot_state()
    }

    pub fn on_manual_playback_start(&self) -> AutoplayState {
        let mut inner = self.inner.lock();
        inner.last_manual_play = Instant::now();
        inner.queued_uris.clear();
        inner.last_error = None;
        if !inner.in_flight {
            inner.status = inner.effective_idle_status();
        }
        inner.snapshot_state()
    }

    /// Reconciles locally tracked autoplay URIs against the current playing track
    /// and reported upcoming queue, returning the active autoplay URIs.
    pub fn prune_with_upcoming(
        &self,
        current_uri: Option<&str>,
        upcoming: &[TrackRef],
        upcoming_authoritative: bool,
    ) -> Vec<String> {
        let mut inner = self.inner.lock();
        let now = Instant::now();
        if let Some(cur) = current_uri
            && !cur.is_empty()
        {
            inner.push_recent(cur);
        }
        inner.queued_uris.retain(|(uri, queued_at)| {
            if Some(uri.as_str()) == current_uri {
                return false;
            }
            if upcoming_authoritative {
                // Keep newly queued items for a brief grace window while Soloist/Connect
                // settles its next queue snapshot.
                let within_grace = now.duration_since(*queued_at) < Duration::from_secs(4);
                upcoming.iter().any(|t| t.uri == *uri) || within_grace
            } else {
                true
            }
        });
        inner
            .queued_uris
            .iter()
            .map(|(uri, _)| uri.clone())
            .collect()
    }

    /// Observes playback state transitions to record implicit completion (`>= 50%`)
    /// vs. early skip (`< 30s` on tracks `>= 60s`) feedback in SQLite and maintain
    /// a rolling window of up to 5 recent session seed track IDs.
    pub fn observe_playback_feedback(&self, snapshot: &PlaybackSnapshot, store: &Store) {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let cur = snapshot.current_track.as_ref().filter(|t| {
            matches!(t.source, TrackSource::Spotify) && t.uri.starts_with("spotify:track:")
        });
        let pos_ms = snapshot
            .position
            .projected_now(snapshot.status == PlaybackStatus::Playing);

        let mut skipped_uri: Option<String> = None;
        let mut completed_uri: Option<String> = None;

        {
            let mut inner = self.inner.lock();
            match cur {
                Some(track) => {
                    let same_track = inner
                        .last_observed
                        .as_ref()
                        .is_some_and(|obs| obs.uri == track.uri);
                    if !same_track {
                        if let Some(prev) = inner.last_observed.take()
                            && !prev.completed_recorded
                            && prev.duration_ms >= 60_000
                            && prev.max_pos_ms > 2_000
                            && prev.max_pos_ms < 30_000
                        {
                            skipped_uri = Some(prev.uri);
                        }
                        inner.last_observed = Some(ObservedTrack {
                            uri: track.uri.clone(),
                            max_pos_ms: pos_ms,
                            duration_ms: track.duration_ms,
                            completed_recorded: false,
                        });
                    } else if let Some(obs) = inner.last_observed.as_mut() {
                        obs.max_pos_ms = obs.max_pos_ms.max(pos_ms);
                        if obs.duration_ms == 0 {
                            obs.duration_ms = track.duration_ms;
                        }
                        if !obs.completed_recorded
                            && obs.duration_ms >= 30_000
                            && u64::from(obs.max_pos_ms) * 2 >= u64::from(obs.duration_ms)
                        {
                            obs.completed_recorded = true;
                            let uri = obs.uri.clone();
                            inner.push_session_seed(&uri);
                            completed_uri = Some(uri);
                        }
                    }
                }
                None => {
                    if let Some(prev) = inner.last_observed.take()
                        && !prev.completed_recorded
                        && prev.duration_ms >= 60_000
                        && prev.max_pos_ms > 2_000
                        && prev.max_pos_ms < 30_000
                    {
                        skipped_uri = Some(prev.uri);
                    }
                }
            }
        }

        if let Some(uri) = skipped_uri {
            let _ = store.record_track_skip(&uri, now_secs);
        }
        if let Some(uri) = completed_uri {
            let _ = store.record_track_completion(&uri, now_secs);
        }
    }

    fn plan_refill(
        &self,
        snapshot: &PlaybackSnapshot,
        upcoming: &[TrackRef],
        connected: bool,
        seed_uri: &str,
    ) -> Option<(Vec<String>, Vec<String>, usize)> {
        let mut inner = self.inner.lock();
        let now = Instant::now();
        let quota_paused = inner.quota_limited_until.is_some_and(|until| now < until);
        if !quota_paused {
            inner.quota_limited_until = None;
        }
        let ctx = AutoplayTriggerContext {
            enabled: inner.enabled,
            suppressed: inner.sleep_suppressed || inner.jam_suppressed,
            in_flight: inner.in_flight,
            connected,
            target_is_soloist: matches!(snapshot.target, PlaybackTarget::Soloist),
            is_album_context: snapshot
                .context_uri
                .as_deref()
                .is_some_and(|u| u.starts_with("spotify:album:")),
            status: snapshot.status,
            repeat: snapshot.repeat,
            has_current_spotify_track: true,
            upcoming_len: upcoming.len(),
            since_manual_play: now.duration_since(inner.last_manual_play),
            since_last_burst: inner
                .last_burst
                .map_or(Duration::from_secs(600), |t| now.duration_since(t)),
            quota_paused,
        };
        if should_trigger_autoplay(&ctx) != AutoplayDecision::Trigger {
            return None;
        }

        inner.in_flight = true;
        // Also starts the cooldown when nothing is found. Otherwise every playback event would
        // repeat the searches and use up the Spotify quota.
        inner.last_burst = Some(now);
        inner.status = AutoplayStatus::Buffering;
        inner.last_error = None;
        inner.push_recent(seed_uri);

        let mut seen = HashSet::new();
        let mut excludes = Vec::new();
        let mut push_ex = |u: &str| {
            if !u.is_empty() && seen.insert(u.to_owned()) {
                excludes.push(u.to_owned());
            }
        };
        push_ex(seed_uri);
        for u in upcoming {
            push_ex(&u.uri);
        }
        for (u, _) in &inner.queued_uris {
            push_ex(u);
        }
        for u in &inner.recent_uris {
            push_ex(u);
        }

        let mut seeds = Vec::with_capacity(RECENT_SEED_CAP);
        if let Some(cur_id) = extract_spotify_id_from_uri(seed_uri) {
            seeds.push(cur_id);
        }
        for sid in &inner.recent_seed_ids {
            if seeds.len() >= RECENT_SEED_CAP {
                break;
            }
            if !seeds.contains(sid) {
                seeds.push(sid.clone());
            }
        }

        let target_count = TARGET_AUTOPLAY_BUFFER.saturating_sub(upcoming.len()).max(1);
        Some((excludes, seeds, target_count))
    }

    fn record_quota_pause(&self) {
        let mut inner = self.inner.lock();
        inner.quota_limited_until = Some(Instant::now() + QUOTA_COOLDOWN);
        inner.status = AutoplayStatus::QuotaLimited;
        inner.last_error = Some("Spotify quota exceeded — Autoplay paused.".to_owned());
    }

    #[allow(clippy::too_many_arguments)]
    async fn fetch_candidates(
        &self,
        discovery: &Arc<DiscoveryEngine>,
        store: &Arc<Store>,
        seed: RadioSeed,
        session_seeds: &[String],
        exclude_uris: Vec<String>,
        needed: usize,
        popularity: DiscoveryPopularity,
        lastfm_api_key: Option<String>,
        reccobeats_enabled: bool,
        allow_explicit: bool,
    ) -> Option<(Vec<spite_api::Track>, bool)> {
        let mut candidate_tracks = Vec::new();
        let mut hit_quota = false;

        if reccobeats_enabled && !session_seeds.is_empty() {
            let mut negative_seeds = store.recent_skipped_uris(5).unwrap_or_default();
            if let Ok(bl) = store.list_blocklist() {
                for entry in bl {
                    if entry.kind == "track" && negative_seeds.len() < 5 {
                        negative_seeds.push(entry.target_key);
                    }
                }
            }
            match discovery
                .recommend_from_seeds(
                    session_seeds,
                    &negative_seeds,
                    popularity,
                    needed.max(TARGET_AUTOPLAY_BUFFER),
                    &exclude_uris,
                )
                .await
            {
                Ok(tracks) => candidate_tracks = tracks,
                Err(DiscoveryError::Spotify(
                    ApiError::QuotaExceeded { .. } | ApiError::RateLimited { .. },
                )) => {
                    self.record_quota_pause();
                    return None;
                }
                Err(err) => {
                    log::debug!("ReccoBeats autoplay fallback to radio: {err}");
                }
            }
        }

        // Filter before the fallback check so explicit tracks don't prematurely satisfy `needed`.
        if !allow_explicit {
            candidate_tracks.retain(|t| !t.explicit);
        }

        if candidate_tracks.len() < needed {
            let mut fallback_excludes = exclude_uris;
            for t in &candidate_tracks {
                fallback_excludes.push(t.uri.clone());
            }
            match discovery
                .build_radio(RadioOptions {
                    seed,
                    popularity,
                    limit: needed.max(TARGET_AUTOPLAY_BUFFER),
                    exclude_uris: fallback_excludes,
                    lastfm_api_key,
                    max_spotify_searches: 8,
                    allow_network_resolve: true,
                    include_seed_track: false,
                })
                .await
            {
                Ok(m) => {
                    hit_quota |= m.quota_limited;
                    for t in m.tracks {
                        if !candidate_tracks
                            .iter()
                            .any(|existing| existing.uri == t.uri)
                        {
                            candidate_tracks.push(t);
                        }
                    }
                }
                Err(DiscoveryError::Spotify(
                    ApiError::QuotaExceeded { .. } | ApiError::RateLimited { .. },
                )) if candidate_tracks.is_empty() => {
                    self.record_quota_pause();
                    return None;
                }
                Err(err) if candidate_tracks.is_empty() => {
                    let mut inner = self.inner.lock();
                    inner.last_error = Some(err.to_string());
                    return None;
                }
                Err(_) => {}
            }
        }

        if !allow_explicit {
            candidate_tracks.retain(|t| !t.explicit);
        }

        Some((candidate_tracks, hit_quota))
    }

    async fn enqueue_candidates(
        &self,
        playback: &Arc<PlaybackController>,
        candidate_tracks: Vec<spite_api::Track>,
        needed: usize,
        seed_uri: &str,
        seed_label: &str,
        mut hit_quota: bool,
    ) -> bool {
        let mut added_count = 0_usize;
        for track in candidate_tracks.into_iter().take(needed) {
            {
                let inner = self.inner.lock();
                if !inner.enabled || inner.sleep_suppressed || inner.jam_suppressed {
                    break;
                }
            }
            let current_snap = playback.snapshot();
            if current_snap.status != PlaybackStatus::Playing
                || current_snap.repeat != RepeatMode::Off
                || !matches!(current_snap.target, PlaybackTarget::Soloist)
                || current_snap.current_track.as_ref().map(|t| t.uri.as_str()) != Some(seed_uri)
            {
                break;
            }

            match playback.add_autoplay_to_queue(&track.uri).await {
                Ok(()) => {
                    added_count += 1;
                    let uris_for_queue = {
                        let mut inner = self.inner.lock();
                        if !inner.queued_uris.iter().any(|(u, _)| u == &track.uri) {
                            inner.queued_uris.push((track.uri.clone(), Instant::now()));
                        }
                        inner.push_recent(&track.uri);
                        inner.last_seed = Some(seed_label.to_owned());
                        inner
                            .queued_uris
                            .iter()
                            .map(|(u, _)| u.clone())
                            .collect::<Vec<_>>()
                    };
                    playback.set_autoplay_uris(uris_for_queue);
                }
                Err(PlaybackError::SpotifyApi(
                    ApiError::QuotaExceeded { .. } | ApiError::RateLimited { .. },
                )) => {
                    hit_quota = true;
                    break;
                }
                Err(err) => {
                    let mut inner = self.inner.lock();
                    inner.last_error = Some(err.to_string());
                    break;
                }
            }
        }

        let added_any = added_count > 0;
        {
            let mut inner = self.inner.lock();
            if added_any {
                inner.last_burst = Some(Instant::now());
                inner.last_seed = Some(seed_label.to_owned());
            }
            if hit_quota {
                inner.quota_limited_until = Some(Instant::now() + QUOTA_COOLDOWN);
                inner.status = AutoplayStatus::QuotaLimited;
                if !added_any {
                    inner.last_error = Some("Spotify quota exceeded — Autoplay paused.".to_owned());
                }
            }
        }

        added_any
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn maybe_refill(
        &self,
        discovery: &Arc<DiscoveryEngine>,
        playback: &Arc<PlaybackController>,
        store: &Arc<Store>,
        snapshot: &PlaybackSnapshot,
        upcoming: &[TrackRef],
        connected: bool,
        popularity: DiscoveryPopularity,
        lastfm_api_key: Option<String>,
        reccobeats_enabled: bool,
        allow_explicit: bool,
        on_state_change: impl Fn(),
    ) -> bool {
        let seed_track = match snapshot.current_track.as_ref() {
            Some(t)
                if matches!(t.source, TrackSource::Spotify)
                    && !t.uri.is_empty()
                    && !t.name.trim().is_empty() =>
            {
                t.clone()
            }
            _ => return false,
        };

        let Some((exclude_uris, session_seeds, needed)) =
            self.plan_refill(snapshot, upcoming, connected, &seed_track.uri)
        else {
            return false;
        };

        let _guard = InFlightGuard { inner: &self.inner };
        on_state_change();

        let primary_artist = seed_track
            .artists
            .first()
            .map(String::as_str)
            .unwrap_or_default()
            .to_owned();
        let seed = RadioSeed::Track {
            name: seed_track.name.clone(),
            artist: primary_artist,
        };
        let seed_label = seed.label();

        let Some((candidate_tracks, hit_quota)) = self
            .fetch_candidates(
                discovery,
                store,
                seed,
                &session_seeds,
                exclude_uris,
                needed,
                popularity,
                lastfm_api_key,
                reccobeats_enabled,
                allow_explicit,
            )
            .await
        else {
            return false;
        };

        self.enqueue_candidates(
            playback,
            candidate_tracks,
            needed,
            &seed_track.uri,
            &seed_label,
            hit_quota,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_ctx() -> AutoplayTriggerContext {
        AutoplayTriggerContext {
            enabled: true,
            suppressed: false,
            in_flight: false,
            connected: true,
            target_is_soloist: true,
            is_album_context: false,
            status: PlaybackStatus::Playing,
            repeat: RepeatMode::Off,
            has_current_spotify_track: true,
            upcoming_len: 1,
            since_manual_play: Duration::from_secs(5),
            since_last_burst: Duration::from_secs(20),
            quota_paused: false,
        }
    }

    #[test]
    fn guards_block_invalid_conditions_and_allow_valid_trigger() {
        assert_eq!(
            should_trigger_autoplay(&valid_ctx()),
            AutoplayDecision::Trigger
        );

        let mut c = valid_ctx();
        c.target_is_soloist = false;
        assert_eq!(
            should_trigger_autoplay(&c),
            AutoplayDecision::SkipNotSoloist
        );

        let mut c = valid_ctx();
        c.is_album_context = true;
        c.upcoming_len = 1;
        assert_eq!(
            should_trigger_autoplay(&c),
            AutoplayDecision::SkipAlbumContext
        );

        // Last track of album (upcoming_len == 0) is allowed to trigger Autoplay.
        let mut c = valid_ctx();
        c.is_album_context = true;
        c.upcoming_len = 0;
        assert_eq!(should_trigger_autoplay(&c), AutoplayDecision::Trigger);

        let mut c = valid_ctx();
        c.enabled = false;
        assert_eq!(should_trigger_autoplay(&c), AutoplayDecision::SkipDisabled);

        let mut c = valid_ctx();
        c.suppressed = true;
        assert_eq!(
            should_trigger_autoplay(&c),
            AutoplayDecision::SkipSuppressed
        );

        let mut c = valid_ctx();
        c.in_flight = true;
        assert_eq!(should_trigger_autoplay(&c), AutoplayDecision::SkipInFlight);

        let mut c = valid_ctx();
        c.connected = false;
        assert_eq!(should_trigger_autoplay(&c), AutoplayDecision::SkipOffline);

        let mut c = valid_ctx();
        c.status = PlaybackStatus::Paused;
        assert_eq!(
            should_trigger_autoplay(&c),
            AutoplayDecision::SkipNotPlaying
        );

        let mut c = valid_ctx();
        c.repeat = RepeatMode::Track;
        assert_eq!(
            should_trigger_autoplay(&c),
            AutoplayDecision::SkipRepeatEnabled
        );

        let mut c = valid_ctx();
        c.has_current_spotify_track = false;
        assert_eq!(
            should_trigger_autoplay(&c),
            AutoplayDecision::SkipNonSpotifyTrack
        );

        let mut c = valid_ctx();
        c.upcoming_len = 2;
        assert_eq!(
            should_trigger_autoplay(&c),
            AutoplayDecision::SkipQueueSufficient
        );

        let mut c = valid_ctx();
        c.since_manual_play = Duration::from_millis(1200);
        assert_eq!(should_trigger_autoplay(&c), AutoplayDecision::SkipDebounce);

        let mut c = valid_ctx();
        c.since_last_burst = Duration::from_secs(6);
        assert_eq!(should_trigger_autoplay(&c), AutoplayDecision::SkipDebounce);

        let mut c = valid_ctx();
        c.quota_paused = true;
        assert_eq!(should_trigger_autoplay(&c), AutoplayDecision::SkipDebounce);
    }

    #[test]
    fn coordinator_tracks_enable_suppress_and_manual_reset() {
        let coord = AutoplayCoordinator::new(false);
        assert_eq!(coord.state().status, AutoplayStatus::Disabled);

        let s = coord.set_enabled(true);
        assert!(s.enabled);
        assert_eq!(s.status, AutoplayStatus::Idle);

        let s = coord.set_suppressed(true);
        assert_eq!(s.status, AutoplayStatus::Suppressed);

        let s = coord.set_suppressed(false);
        assert_eq!(s.status, AutoplayStatus::Idle);

        {
            let mut inner = coord.inner.lock();
            inner.queued_uris.push((
                "spotify:track:auto1".to_owned(),
                Instant::now() - Duration::from_secs(10),
            ));
        }
        assert_eq!(coord.state().queued_count, 1);

        let up = vec![TrackRef {
            uri: "spotify:track:auto1".to_owned(),
            ..TrackRef::default()
        }];
        let active = coord.prune_with_upcoming(Some("spotify:track:cur"), &up, true);
        assert_eq!(active, vec!["spotify:track:auto1".to_owned()]);

        // Track becomes currently playing -> pruned from queued_uris
        let active = coord.prune_with_upcoming(Some("spotify:track:auto1"), &[], true);
        assert!(active.is_empty());

        // Manual playback resets queued URIs
        {
            let mut inner = coord.inner.lock();
            inner
                .queued_uris
                .push(("spotify:track:auto2".to_owned(), Instant::now()));
        }
        let s = coord.on_manual_playback_start();
        assert_eq!(s.queued_count, 0);
    }

    #[test]
    fn sleep_and_jam_suppressions_do_not_clobber_each_other() {
        let coord = AutoplayCoordinator::new(true);
        assert_eq!(coord.state().status, AutoplayStatus::Idle);

        let s = coord.set_suppressed(true);
        assert_eq!(s.status, AutoplayStatus::Suppressed);

        // Jam pause takes precedence while both are active
        let s = coord.set_jam_suppressed(true);
        assert_eq!(s.status, AutoplayStatus::JamPaused);

        // Clearing sleep suppression keeps JamPaused
        let s = coord.set_suppressed(false);
        assert_eq!(s.status, AutoplayStatus::JamPaused);

        // Re-enabling sleep suppression, then clearing Jam restores Suppressed
        let _ = coord.set_suppressed(true);
        let s = coord.set_jam_suppressed(false);
        assert_eq!(s.status, AutoplayStatus::Suppressed);

        let s = coord.set_suppressed(false);
        assert_eq!(s.status, AutoplayStatus::Idle);
    }

    #[test]
    fn observe_playback_feedback_records_skips_completions_and_session_seeds() {
        let store = Store::open_in_memory().unwrap();
        let coord = AutoplayCoordinator::new(true);

        let track_a = TrackRef {
            uri: "spotify:track:4uLU6hMCjMI75M1A2tKUQC".to_owned(),
            name: "Track A".to_owned(),
            duration_ms: 200_000,
            source: TrackSource::Spotify,
            ..TrackRef::default()
        };
        let track_b = TrackRef {
            uri: "spotify:track:0VjIjW4GlUZAMYd2vXMi3b".to_owned(),
            name: "Track B".to_owned(),
            duration_ms: 200_000,
            source: TrackSource::Spotify,
            ..TrackRef::default()
        };

        let mut snap = PlaybackSnapshot {
            status: PlaybackStatus::Playing,
            current_track: Some(track_a.clone()),
            ..PlaybackSnapshot::default()
        };
        snap.position.position_ms = 10_000;
        coord.observe_playback_feedback(&snap, &store);

        // Switch away after 10s -> counts as an early skip for Track A.
        snap.current_track = Some(track_b.clone());
        snap.position.position_ms = 5_000;
        coord.observe_playback_feedback(&snap, &store);

        // Advance Track B past 50% -> counts as a completed play & session seed.
        snap.position.position_ms = 120_000;
        coord.observe_playback_feedback(&snap, &store);

        let fb = store.list_track_feedback().unwrap();
        assert_eq!(fb[&track_a.uri].skip_count, 1);
        assert_eq!(fb[&track_a.uri].completed_plays, 0);
        assert_eq!(fb[&track_b.uri].completed_plays, 1);
        assert_eq!(fb[&track_b.uri].skip_count, 0);
        assert_eq!(
            coord
                .inner
                .lock()
                .recent_seed_ids
                .front()
                .map(String::as_str),
            Some("0VjIjW4GlUZAMYd2vXMi3b")
        );
    }
}
