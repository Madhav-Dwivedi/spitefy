use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use spite_api::ApiError;
use spite_soloist::{SoloistCommand, SoloistEvent, SoloistState};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

use super::{AppEngine, AppEvent};
use crate::model::{PlaybackStatus, TrackRef};
use crate::playback::PlaybackError;

const QUOTA_PAUSE_SECS: u64 = 600;
const HYDRATION_TTL_SECS: u64 = 300;
const HYDRATION_MAX_ENTRIES: usize = 200;
const PAUSED_CONNECT_POLL_SECS: u64 = 30;
const SPLIT_BRAIN_PROBE_SECS: u64 = 15;

#[derive(Debug)]
struct ConnectPollerState {
    quota_paused_until: Option<Instant>,
    last_split_brain_check: Instant,
    last_paused_connect_poll: Option<Instant>,
    last_deep_queue_anchor: Option<String>,
    hydration_attempted: HashMap<String, Instant>,
}

impl ConnectPollerState {
    fn new(now: Instant) -> Self {
        Self {
            quota_paused_until: None,
            last_split_brain_check: now,
            last_paused_connect_poll: None,
            last_deep_queue_anchor: None,
            hydration_attempted: HashMap::new(),
        }
    }

    fn is_quota_paused(&self, now: Instant) -> bool {
        self.quota_paused_until.is_some_and(|until| now < until)
    }

    fn pause_for_quota(&mut self, now: Instant) {
        self.quota_paused_until = Some(now + Duration::from_secs(QUOTA_PAUSE_SECS));
    }

    fn prune_hydration_cache(&mut self, now: Instant) {
        if self.hydration_attempted.len() > HYDRATION_MAX_ENTRIES {
            let cutoff = now
                .checked_sub(Duration::from_secs(HYDRATION_TTL_SECS))
                .unwrap_or(now);
            self.hydration_attempted.retain(|_, ts| *ts >= cutoff);
        }
    }

    fn hydration_recently_attempted(&self, uri: &str, now: Instant) -> bool {
        self.hydration_attempted.get(uri).is_some_and(|ts| {
            now.saturating_duration_since(*ts) < Duration::from_secs(HYDRATION_TTL_SECS)
        })
    }

    fn should_skip_paused_poll(&self, now: Instant) -> bool {
        self.last_paused_connect_poll.is_some_and(|ts| {
            now.saturating_duration_since(ts) < Duration::from_secs(PAUSED_CONNECT_POLL_SECS)
        })
    }
}

impl AppEngine {
    pub(super) fn spawn_watchers(self: &Arc<Self>) {
        let mut handles = Vec::new();
        handles.push(self.spawn_soloist_event_watcher());
        handles.push(self.spawn_soloist_status_watcher());
        handles.extend(self.spawn_state_forwarders());
        handles.push(self.spawn_scrobble_ticker());
        handles.push(self.spawn_connect_poller());
        handles.push(self.spawn_up_next_ticker());
        *self.tasks.lock() = handles;
    }

    fn spawn_soloist_event_watcher(self: &Arc<Self>) -> JoinHandle<()> {
        let engine = Arc::clone(self);
        let mut rx = self.soloist.subscribe_events();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(session_ev) => {
                        if engine.playback.is_soloist_takeover(&session_ev.event) {
                            engine.playback.yield_local_to_soloist().await;
                        }
                        if let Some(track) = engine.playback.apply_soloist_event(&session_ev.event)
                        {
                            let _ = engine.events_tx.send(AppEvent::TrackChanged(track));
                        }
                        if matches!(
                            session_ev.event,
                            SoloistEvent::DeviceChanged {
                                is_active: false,
                                ..
                            }
                        ) && engine.auth.status().connected
                            && !engine.playback.is_local_session()
                            && engine.api.quota_blocked_remaining_secs().is_none()
                        {
                            let eng = Arc::clone(&engine);
                            tokio::spawn(async move {
                                let _ = eng.playback.refresh_connect_state().await;
                                eng.sync_state();
                            });
                        }
                        if let SoloistEvent::Error { message } = &session_ev.event {
                            let _ = engine.events_tx.send(AppEvent::Error(message.clone()));
                        }
                        let is_relevant = matches!(
                            session_ev.event,
                            SoloistEvent::PlaybackState(_)
                                | SoloistEvent::TrackChanged { .. }
                                | SoloistEvent::PlaybackChanged { .. }
                                | SoloistEvent::OptionsChanged { .. }
                                | SoloistEvent::QueueChanged { .. }
                        );
                        if is_relevant {
                            let authoritative =
                                matches!(session_ev.event, SoloistEvent::QueueChanged { .. });
                            engine.reconcile_autoplay_queue(authoritative);
                            engine.spawn_autoplay_check();
                        }
                        engine.sync_state();
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        engine.reconcile_autoplay_queue(false);
                        engine.sync_state();
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        })
    }

    /// Watches Soloist status and probes Connect before auto-activating to avoid stealing playback.
    fn spawn_soloist_status_watcher(self: &Arc<Self>) -> JoinHandle<()> {
        let engine = Arc::clone(self);
        let mut rx = self.soloist.subscribe_status();
        tokio::spawn(async move {
            let mut auto_activated_session: Option<u64> = None;
            while rx.changed().await.is_ok() {
                let status = rx.borrow().clone();
                if status.state == SoloistState::Ready && status.logged_in && !status.is_active {
                    let sid = engine.soloist.session_id();
                    if Some(sid) != auto_activated_session
                        && !engine.playback.is_explicit_remote()
                        && engine.playback.snapshot().status != PlaybackStatus::Playing
                    {
                        auto_activated_session = Some(sid);
                        let eng = Arc::clone(&engine);
                        tokio::spawn(async move {
                            if eng.auth.status().connected {
                                let _ = eng.playback.refresh_connect_state().await;
                            }
                            let snap = eng.playback.snapshot();
                            let cur_status = eng.soloist.status();
                            if cur_status.state == SoloistState::Ready
                                && cur_status.logged_in
                                && !cur_status.is_active
                                && !eng.playback.is_explicit_remote()
                                && snap.status != PlaybackStatus::Playing
                            {
                                let _ = eng.soloist.send_command(SoloistCommand::Activate).await;
                            }
                        });
                    }
                }
                let _ = engine.events_tx.send(AppEvent::SoloistUpdated(status));
                engine.sync_state();
            }
        })
    }

    fn spawn_state_forwarders(self: &Arc<Self>) -> Vec<JoinHandle<()>> {
        let mut handles = Vec::new();

        // Watch Auth status
        {
            let engine = Arc::clone(self);
            let mut rx = self.auth.subscribe_status();
            handles.push(tokio::spawn(async move {
                let mut last_user_id: Option<String> = rx.borrow().user_id.clone();
                while rx.changed().await.is_ok() {
                    let status = rx.borrow().clone();
                    if last_user_id != status.user_id
                        && (last_user_id.is_some() || !status.connected)
                    {
                        engine.reset_account_session_state();
                    }
                    last_user_id = status.user_id.clone();
                    let _ = engine.events_tx.send(AppEvent::AuthUpdated(status));
                    engine.sync_state();
                }
            }));
        }

        // Watch Playback snapshot
        {
            let engine = Arc::clone(self);
            let mut rx = self.playback.subscribe_snapshot();
            handles.push(tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    let snap = rx.borrow().clone();
                    engine.playback.checkpoint_listen(false);
                    engine.discord.update_snapshot(snap.clone());
                    engine.scrobble.on_playback_snapshot(&snap).await;
                    let _ = engine.events_tx.send(AppEvent::PlaybackUpdated(snap));
                    engine.sync_state();
                }
            }));
        }

        // Watch Queue snapshot
        {
            let engine = Arc::clone(self);
            let mut rx = self.playback.subscribe_queue();
            handles.push(tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    engine.sync_state();
                }
            }));
        }

        // Watch LocalAudioEngine state & auto-advance local queue
        if let Some(mut rx) = self.playback.local_audio_subscribe() {
            let engine = Arc::clone(self);
            handles.push(tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    let st = rx.borrow().clone();
                    engine.playback.handle_local_audio_state(&st).await;
                    engine.sync_state();
                }
            }));
        }

        // Watch Scrobble & Discord RPC status
        {
            let engine = Arc::clone(self);
            let mut rx = self.scrobble.subscribe_status();
            handles.push(tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    engine.sync_state();
                }
            }));
        }
        {
            let engine = Arc::clone(self);
            let mut rx = self.discord.subscribe_status();
            handles.push(tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    engine.sync_state();
                }
            }));
        }

        // Discord Rich Presence background IPC loop
        {
            let discord = Arc::clone(&self.discord);
            handles.push(tokio::spawn(async move {
                discord.run_loop().await;
            }));
        }

        handles
    }

    /// Scrobble accumulation & retry flush ticker (every 5s while playing).
    fn spawn_scrobble_ticker(self: &Arc<Self>) -> JoinHandle<()> {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            let start = tokio::time::Instant::now() + Duration::from_secs(5);
            let mut ticker = tokio::time::interval_at(start, Duration::from_secs(5));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut tick_count: u64 = 0;
            loop {
                ticker.tick().await;
                tick_count = tick_count.wrapping_add(1);
                let snap = engine.playback.snapshot();
                if snap.status == PlaybackStatus::Playing {
                    engine.scrobble.on_playback_snapshot(&snap).await;
                }
                engine.playback.checkpoint_listen(true);
                engine.persist_volume();
                if tick_count.is_multiple_of(6) {
                    engine.scrobble.flush_retries().await;
                }
            }
        })
    }

    /// Plays Up Next items when the current Soloist track is about to end.
    fn spawn_up_next_ticker(self: &Arc<Self>) -> JoinHandle<()> {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                let pending = engine.playback.has_pending_handoff();
                let wait = if pending { 200 } else { 1_000 };
                tokio::time::sleep(Duration::from_millis(wait)).await;
                if pending {
                    engine.playback.advance_up_next().await;
                }
            }
        })
    }

    /// Polls Remote Connect playback, deep queue tail & split-brain guard cleanly.
    fn spawn_connect_poller(self: &Arc<Self>) -> JoinHandle<()> {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            let start = tokio::time::Instant::now() + Duration::from_secs(10);
            let mut ticker = tokio::time::interval_at(start, Duration::from_secs(10));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut state = ConnectPollerState::new(Instant::now());
            loop {
                ticker.tick().await;
                if !engine.auth.status().connected || engine.playback.is_local_session() {
                    continue;
                }
                let now = Instant::now();
                if state.is_quota_paused(now) || engine.api.quota_blocked_remaining_secs().is_some()
                {
                    continue;
                }
                state.prune_hydration_cache(now);

                if engine.soloist.status().is_active {
                    poll_soloist_active(&engine, &mut state, now).await;
                } else {
                    poll_remote_connect(&engine, &mut state, now).await;
                }
            }
        })
    }
}

async fn poll_soloist_active(engine: &AppEngine, state: &mut ConnectPollerState, now: Instant) {
    let jam_enabled = engine.jam.is_companion_enabled();
    let pb = engine.playback.snapshot();
    let q_snap = engine.playback.queue();
    let cur_uri = pb.current_track.as_ref().map(|t| t.uri.clone());
    let cur_missing_name = pb.current_track.as_ref().is_some_and(|t| {
        t.name.trim().is_empty() && !state.hydration_recently_attempted(&t.uri, now)
    });
    let q_missing_name = q_snap
        .upcoming
        .iter()
        .any(|t| t.name.trim().is_empty() && !state.hydration_recently_attempted(&t.uri, now));
    let anchor = format!(
        "{}|{}",
        cur_uri.as_deref().unwrap_or(""),
        q_snap
            .upcoming
            .first()
            .map(|t| t.uri.as_str())
            .unwrap_or("")
    );
    let need_deep_queue = pb.status == PlaybackStatus::Playing
        && !anchor.is_empty()
        && state.last_deep_queue_anchor.as_deref() != Some(anchor.as_str())
        && q_snap.upcoming.len() <= 10;
    let need_split_brain_probe = now.saturating_duration_since(state.last_split_brain_check)
        >= Duration::from_secs(SPLIT_BRAIN_PROBE_SECS);

    if !cur_missing_name
        && !q_missing_name
        && !jam_enabled
        && !need_deep_queue
        && !need_split_brain_probe
    {
        return;
    }

    if cur_missing_name || jam_enabled || need_split_brain_probe {
        state.last_split_brain_check = now;
        match engine.playback.refresh_connect_state().await {
            Ok(()) => {}
            Err(PlaybackError::SpotifyApi(ApiError::QuotaExceeded { .. })) => {
                state.pause_for_quota(Instant::now());
                return;
            }
            Err(_) => {}
        }
        if !engine.soloist.status().is_active {
            engine.sync_state();
            return;
        }
    }

    if cur_missing_name || q_missing_name || jam_enabled || need_deep_queue {
        let attempt_ts = Instant::now();
        if let Some(ref uri) = cur_uri
            && cur_missing_name
        {
            state.hydration_attempted.insert(uri.clone(), attempt_ts);
        }
        for tr in &q_snap.upcoming {
            if tr.name.trim().is_empty() {
                state.hydration_attempted.insert(tr.uri.clone(), attempt_ts);
            }
        }
        state.last_deep_queue_anchor = Some(anchor);
        match engine.api.queue().await {
            Ok(q) => {
                let Some(_guard) = engine.playback.guard_queue_response(&pb).await else {
                    return;
                };
                engine
                    .playback
                    .hydrate_from_connect_queue(q.currently_playing.as_ref(), &q.queue);
                if jam_enabled {
                    let q_tracks: Vec<TrackRef> =
                        q.queue.iter().map(TrackRef::from_api_track).collect();
                    let snap_cur = engine.playback.snapshot().current_track.map(|t| t.uri);
                    let q_state = engine.playback.queue();
                    let upcoming_for_jam = if q_tracks.is_empty() {
                        q_state.upcoming.as_slice()
                    } else {
                        q_tracks.as_slice()
                    };
                    engine.jam.reconcile_queue(
                        snap_cur.as_deref(),
                        upcoming_for_jam,
                        &q_state.local_queued_uris,
                        &q_state.autoplay_uris,
                    );
                }
                engine.sync_state();
            }
            Err(ApiError::QuotaExceeded { .. }) => {
                state.pause_for_quota(Instant::now());
            }
            Err(_) => {}
        }
    }
}

async fn poll_remote_connect(engine: &AppEngine, state: &mut ConnectPollerState, now: Instant) {
    // RemoteConnect / idle mode: back off paused/idle Connect polling to 30s.
    let prev_snap = engine.playback.snapshot();
    if prev_snap.status != PlaybackStatus::Playing && state.should_skip_paused_poll(now) {
        return;
    }
    state.last_paused_connect_poll = Some(now);

    match engine.playback.refresh_connect_state().await {
        Ok(()) => {}
        Err(PlaybackError::SpotifyApi(ApiError::QuotaExceeded { .. })) => {
            state.pause_for_quota(Instant::now());
            return;
        }
        Err(_) => {}
    }
    if engine.soloist.status().is_active {
        return;
    }
    let snap_after = engine.playback.snapshot();
    if snap_after.status != PlaybackStatus::Playing
        || !matches!(
            snap_after.target,
            crate::PlaybackTarget::RemoteConnect { .. }
        )
    {
        return;
    }
    state.last_paused_connect_poll = None;

    match engine.api.queue().await {
        Ok(q) => {
            let Some(_guard) = engine.playback.guard_queue_response(&snap_after).await else {
                return;
            };
            let upcoming: Vec<TrackRef> = q.queue.iter().map(TrackRef::from_api_track).collect();
            let cur_uri = snap_after.current_track.map(|t| t.uri);
            let active_auto =
                engine
                    .autoplay
                    .prune_with_upcoming(cur_uri.as_deref(), &upcoming, true);
            engine
                .playback
                .set_remote_upcoming(upcoming.clone(), active_auto.clone());
            let local_uris = engine.playback.queue().local_queued_uris;
            engine
                .jam
                .reconcile_queue(cur_uri.as_deref(), &upcoming, &local_uris, &active_auto);
            engine.sync_state();
        }
        Err(ApiError::QuotaExceeded { .. }) => {
            state.pause_for_quota(Instant::now());
        }
        Err(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_poller_state_handles_quota_pause_and_idle_backoff() {
        let t0 = Instant::now();
        let mut st = ConnectPollerState::new(t0);
        assert!(!st.is_quota_paused(t0));
        st.pause_for_quota(t0);
        assert!(st.is_quota_paused(t0 + Duration::from_secs(QUOTA_PAUSE_SECS - 1)));
        assert!(!st.is_quota_paused(t0 + Duration::from_secs(QUOTA_PAUSE_SECS)));

        assert!(!st.should_skip_paused_poll(t0));
        st.last_paused_connect_poll = Some(t0);
        assert!(st.should_skip_paused_poll(t0 + Duration::from_secs(PAUSED_CONNECT_POLL_SECS - 1)));
        assert!(!st.should_skip_paused_poll(t0 + Duration::from_secs(PAUSED_CONNECT_POLL_SECS)));
    }

    #[test]
    fn connect_poller_state_tracks_and_prunes_hydration_attempts() {
        let base = Instant::now();
        let later = base + Duration::from_secs(HYDRATION_TTL_SECS + 5);
        let mut st = ConnectPollerState::new(base);

        for i in 0..=HYDRATION_MAX_ENTRIES {
            st.hydration_attempted
                .insert(format!("spotify:track:old{i}"), base);
        }
        st.hydration_attempted
            .insert("spotify:track:fresh".to_owned(), later);
        assert!(st.hydration_attempted.len() > HYDRATION_MAX_ENTRIES);

        st.prune_hydration_cache(later);
        assert_eq!(st.hydration_attempted.len(), 1);
        assert!(st.hydration_recently_attempted("spotify:track:fresh", later));
        assert!(!st.hydration_recently_attempted("spotify:track:old0", later));
    }
}
