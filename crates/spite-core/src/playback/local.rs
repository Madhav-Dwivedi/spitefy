use std::time::{Instant, SystemTime, UNIX_EPOCH};

use rand::Rng as _;
use spite_audio::{LocalAudioState, LocalPlaybackStatus, path_from_local_uri, read_metadata};
use spite_soloist::{RepeatMode, SoloistCommand, SoloistPosition};

use super::{PlaybackController, PlaybackError, is_local_uri};
use crate::model::{PlaybackStatus, PlaybackTarget, TrackRef, TrackSource};

impl PlaybackController {
    pub async fn stop_local_playback(&self) {
        self.stop_local_if_active().await;
    }

    pub(super) async fn stop_local_if_active(&self) {
        let was_local = matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local);
        *self.local_queue.lock() = (Vec::new(), 0);
        *self.resume_soloist_after_local.lock() = false;
        *self.local_list_bridge.lock() = None;
        *self.pending_local_list_bridge.lock() = None;
        *self.gapless_queued.lock() = None;
        if was_local {
            let _ = self.local_backend.stop().await;
            // Release the target, otherwise Spotify updates would still be ignored.
            self.snapshot_tx.send_modify(|cur| {
                if matches!(cur.target, PlaybackTarget::Local) {
                    cur.target = PlaybackTarget::None;
                    cur.status = PlaybackStatus::Idle;
                }
            });
        }
    }

    pub(super) fn rebuild_local_queue_snapshot(&self) {
        const MAX_QUEUE_DEPTH: usize = 85;
        let vq_items = self.virtual_queue.lock().items();
        let vq_active = self.virtual_queue.lock().is_active();
        let (tracks, idx) = self.local_queue.lock().clone();
        let shuffle = *self.local_shuffle.lock();
        let repeat = *self.local_repeat.lock();

        let mut upcoming = Vec::with_capacity(MAX_QUEUE_DEPTH);
        let mut user_uris = Vec::with_capacity(vq_items.len());
        let mut vq_count = 0usize;
        for t in vq_items {
            if upcoming.len() >= MAX_QUEUE_DEPTH {
                break;
            }
            user_uris.push(t.uri.clone());
            upcoming.push(t);
            vq_count += 1;
        }

        if !tracks.is_empty() && !shuffle {
            let mut cursor = idx.saturating_add(1);
            while upcoming.len() < MAX_QUEUE_DEPTH && cursor < tracks.len() {
                upcoming.push(tracks[cursor].clone());
                cursor += 1;
            }
            if repeat == RepeatMode::Context {
                for t in tracks.iter().take(idx) {
                    if upcoming.len() >= MAX_QUEUE_DEPTH {
                        break;
                    }
                    upcoming.push(t.clone());
                }
            }
        }

        self.queue_tx.send_modify(|q| {
            q.upcoming = upcoming;
            q.autoplay_uris.clear();
            q.local_queued_uris = user_uris;
            q.context_lookahead_count = 0;
            q.virtual_up_next_count = vq_count;
            q.virtual_queue_active = vq_active;
        });
    }

    pub(super) async fn start_local_track_unlocked(
        &self,
        track: TrackRef,
    ) -> Result<(), PlaybackError> {
        self.start_local_track_with_crossfade(track, None).await
    }

    pub(super) async fn start_local_track_with_crossfade(
        &self,
        track: TrackRef,
        crossfade_ms: Option<u32>,
    ) -> Result<(), PlaybackError> {
        // Keep the volume the user already hears; a remote speaker's level must not carry over.
        let volume = self.own_volume();
        *self.gapless_queued.lock() = None;
        let _ = self.local_backend.set_volume(volume).await;
        self.local_backend
            .play_local_with_crossfade(&track.uri, crossfade_ms)
            .await
            .map_err(PlaybackError::Unavailable)?;
        *self.local_started_at.lock() = Some(Instant::now());
        self.virtual_queue.lock().resume_local_control();
        self.record_local_play(&track);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let shuffle = *self.local_shuffle.lock();
        let repeat = *self.local_repeat.lock();
        self.snapshot_tx.send_modify(|cur| {
            cur.generation = cur.generation.wrapping_add(1);
            cur.target = PlaybackTarget::Local;
            cur.status = PlaybackStatus::Playing;
            cur.current_track = Some(track);
            cur.context_uri = Some("local:library".to_owned());
            cur.context_name = Some("Local Files".to_owned());
            cur.position = SoloistPosition {
                position_ms: 0,
                timestamp_ms: now_ms,
                speed: 1.0,
            };
            cur.volume = volume;
            cur.shuffle = shuffle;
            cur.repeat = repeat;
        });
        self.rebuild_local_queue_snapshot();
        Ok(())
    }

    pub async fn play_local_track_list(
        &self,
        tracks: Vec<TrackRef>,
        start_index: usize,
    ) -> Result<(), PlaybackError> {
        if tracks.is_empty() {
            return Ok(());
        }
        let _cmd = self.cmd_lock.lock().await;
        if self.soloist.status().is_active {
            let _ = self.soloist.send_command(SoloistCommand::Pause).await;
        }
        *self.soloist_base_queue.lock() = Vec::new();
        *self.remote_base_queue.lock() = Vec::new();
        *self.extended_connect_tail.lock() = Vec::new();
        *self.context_lookahead.lock() = (None, Vec::new());
        *self.explicit_remote_device.lock() = false;
        self.clear_connect_meta();

        let idx = start_index.min(tracks.len().saturating_sub(1));
        let chosen = tracks[idx].clone();
        *self.local_queue.lock() = (tracks, idx);
        *self.resume_soloist_after_local.lock() = false;
        self.start_list_track_unlocked(chosen).await
    }

    /// Starts one entry of `local_queue`, which may also contain Spotify tracks.
    async fn start_list_track_unlocked(&self, track: TrackRef) -> Result<(), PlaybackError> {
        if is_local_uri(&track.uri) {
            *self.local_list_bridge.lock() = None;
            return self.start_local_track_unlocked(track).await;
        }
        self.play_spotify_between_local(track).await
    }

    /// Plays a Spotify track on Soloist while `local_queue` waits to continue after it.
    async fn play_spotify_between_local(&self, track: TrackRef) -> Result<(), PlaybackError> {
        self.ensure_soloist_active().await?;
        *self.last_local_play_at.lock() = Some(Instant::now());
        self.soloist
            .send_command(SoloistCommand::PlayUri(track.uri.clone()))
            .await?;
        let _ = self.local_backend.stop().await;
        *self.local_list_bridge.lock() = Some(track.uri.clone());
        *self.pending_local_list_bridge.lock() = None;
        *self.handed_to_soloist.lock() = false;
        self.snapshot_tx.send_modify(|cur| {
            cur.generation = cur.generation.wrapping_add(1);
            cur.target = PlaybackTarget::Soloist;
            cur.status = PlaybackStatus::Playing;
            cur.current_track = Some(track);
            cur.context_uri = None;
            cur.context_name = None;
            cur.position = SoloistPosition {
                position_ms: 0,
                timestamp_ms: 0,
                speed: 1.0,
            };
        });
        self.rebuild_upcoming_queue();
        Ok(())
    }

    /// Best available metadata for a URI: the current list, the library cache, or file tags.
    pub(crate) fn known_track(&self, uri: &str) -> TrackRef {
        if let Some(found) = self.local_queue.lock().0.iter().find(|t| t.uri == uri) {
            return found.clone();
        }
        if let Ok(Some(json)) = self.store.cached_track_json(uri)
            && let Ok(track) = serde_json::from_str::<TrackRef>(&json)
        {
            return track;
        }
        if is_local_uri(uri) {
            return local_track_from_uri(uri);
        }
        TrackRef {
            id: spite_soloist::spotify_uri_id(uri)
                .unwrap_or_default()
                .to_owned(),
            uri: uri.to_owned(),
            ..TrackRef::default()
        }
    }

    pub(super) async fn step_local_unlocked(
        &self,
        advance: bool,
        is_auto_finish: bool,
    ) -> Result<(), PlaybackError> {
        self.step_local_with_crossfade(advance, is_auto_finish, None)
            .await
    }

    pub(super) async fn step_local_with_crossfade(
        &self,
        advance: bool,
        is_auto_finish: bool,
        crossfade_ms: Option<u32>,
    ) -> Result<(), PlaybackError> {
        let repeat = *self.local_repeat.lock();
        let shuffle = *self.local_shuffle.lock();

        if is_auto_finish && repeat == RepeatMode::Track {
            // The playing track may come from Up Next, so it is not always `local_queue[idx]`.
            let current = self.snapshot_tx.borrow().current_track.clone();
            if let Some(track) = current {
                return self
                    .start_local_track_with_crossfade(track, crossfade_ms)
                    .await;
            }
            return Ok(());
        }

        if advance {
            let vnext_opt = self.virtual_queue.lock().pop_next();
            if let Some(vnext) = vnext_opt {
                if is_local_uri(&vnext.uri) {
                    return self
                        .start_local_track_with_crossfade(vnext, crossfade_ms)
                        .await;
                }
                return self.play_spotify_between_local(vnext).await;
            }
            let next_track: Option<TrackRef> = {
                let mut q = self.local_queue.lock();
                if q.0.is_empty() {
                    None
                } else if shuffle && q.0.len() > 1 {
                    let cur = q.1;
                    let mut rng = rand::rng();
                    let mut picked = rng.random_range(0..q.0.len());
                    if picked == cur {
                        picked = (picked + 1) % q.0.len();
                    }
                    q.1 = picked;
                    Some(q.0[picked].clone())
                } else if q.1 + 1 < q.0.len() {
                    q.1 += 1;
                    Some(q.0[q.1].clone())
                } else if repeat == RepeatMode::Context {
                    q.1 = 0;
                    Some(q.0[0].clone())
                } else {
                    None
                }
            };

            if let Some(track) = next_track {
                if is_local_uri(&track.uri) {
                    *self.local_list_bridge.lock() = None;
                    return self
                        .start_local_track_with_crossfade(track, crossfade_ms)
                        .await;
                }
                return self.play_spotify_between_local(track).await;
            }
            let _ = self.local_backend.stop().await;
            if std::mem::take(&mut *self.resume_soloist_after_local.lock()) {
                return self.continue_soloist_after_local().await;
            }
            self.snapshot_tx.send_modify(|cur| {
                if matches!(cur.target, PlaybackTarget::Local) {
                    cur.status = PlaybackStatus::Idle;
                    cur.position = SoloistPosition::default();
                }
            });
            self.rebuild_local_queue_snapshot();
            return Ok(());
        }

        // Previous track: restart if > 3s into track, else step back.
        let snap = self.snapshot_tx.borrow().clone();
        let dur = snap.current_track.as_ref().map_or(0, |t| t.duration_ms);
        let projected = snap
            .position
            .projected_clamped(snap.status == PlaybackStatus::Playing, dur);
        if projected > 3_000 {
            self.local_backend
                .seek(0)
                .await
                .map_err(PlaybackError::Unavailable)?;
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            self.snapshot_tx.send_modify(|cur| {
                cur.position.position_ms = 0;
                cur.position.timestamp_ms = if cur.status == PlaybackStatus::Playing {
                    now_ms
                } else {
                    0
                };
            });
            return Ok(());
        }

        let prev_track = {
            let mut q = self.local_queue.lock();
            if q.0.is_empty() {
                None
            } else if q.1 > 0 {
                q.1 -= 1;
                Some(q.0[q.1].clone())
            } else if repeat == RepeatMode::Context {
                q.1 = q.0.len() - 1;
                Some(q.0[q.1].clone())
            } else {
                Some(q.0[0].clone())
            }
        };
        if let Some(track) = prev_track {
            return self.start_list_track_unlocked(track).await;
        }
        Ok(())
    }

    /// Moves on after a track ended, skipping files that were deleted or cannot be decoded.
    async fn advance_after_finish(&self, crossfade_ms: Option<u32>) -> bool {
        const MAX_SKIPS: usize = 25;
        for _ in 0..MAX_SKIPS {
            match self
                .step_local_with_crossfade(true, true, crossfade_ms)
                .await
            {
                Ok(()) => return true,
                Err(err) => log::warn!("skipping unplayable queue item: {err}"),
            }
            if *self.local_repeat.lock() == RepeatMode::Track {
                break;
            }
        }
        self.snapshot_tx.send_modify(|cur| {
            if matches!(cur.target, PlaybackTarget::Local) {
                cur.status = PlaybackStatus::Idle;
                cur.position = SoloistPosition::default();
            }
        });
        false
    }

    fn record_local_play(&self, track: &TrackRef) {
        self.begin_listen(track, None, true);
    }

    pub async fn handle_local_audio_state(&self, st: &LocalAudioState) {
        if !matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local) {
            return;
        }

        // 1. Detect seamless gapless promotion: `rodio::Player` switched to the pre-queued track
        //    and bumped `st.generation` past `queued_at_gen`.
        if let Some(ref active_path) = st.path {
            let maybe_match = {
                let gq = self.gapless_queued.lock();
                gq.as_ref().is_some_and(|(tr, _, _, queued_at_gen)| {
                    st.generation > *queued_at_gen
                        && path_from_local_uri(&tr.uri).as_deref() == Some(active_path.as_path())
                })
            };
            if maybe_match {
                let _cmd = self.cmd_lock.lock().await;
                let promoted = if matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local)
                {
                    let mut gq = self.gapless_queued.lock();
                    if let Some((ref tr, _, _, queued_at_gen)) = *gq
                        && st.generation > queued_at_gen
                        && path_from_local_uri(&tr.uri).as_deref() == Some(active_path.as_path())
                    {
                        gq.take()
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some((next_track, from_vq, next_idx, _)) = promoted {
                    if from_vq {
                        let _ = self.virtual_queue.lock().pop_next();
                    } else if let Some(idx) = next_idx {
                        let mut lq = self.local_queue.lock();
                        if idx < lq.0.len() {
                            lq.1 = idx;
                        }
                    }
                    self.record_local_play(&next_track);
                    let now_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    let already_finished = st.status == LocalPlaybackStatus::Idle
                        && st.finished_generation == st.generation;
                    self.snapshot_tx.send_modify(|cur| {
                        cur.generation = cur.generation.wrapping_add(1);
                        cur.current_track = Some(next_track);
                        cur.status = if already_finished {
                            PlaybackStatus::Idle
                        } else {
                            PlaybackStatus::Playing
                        };
                        cur.position = SoloistPosition {
                            position_ms: st.position_ms,
                            timestamp_ms: if already_finished { 0 } else { now_ms },
                            speed: 1.0,
                        };
                    });
                    self.rebuild_local_queue_snapshot();
                    if !already_finished {
                        return;
                    }
                }
            }
        }

        if st.finished_generation > 0
            && st.finished_generation == st.generation
            && st.status == LocalPlaybackStatus::Idle
        {
            let should_handle = {
                let mut handled = self.local_generation_handled.lock();
                if *handled < st.finished_generation {
                    *handled = st.finished_generation;
                    true
                } else {
                    false
                }
            };
            if should_handle {
                let _cmd = self.cmd_lock.lock().await;
                // The user may have started another track while this waited for the lock.
                let superseded = self
                    .local_backend
                    .subscribe_state()
                    .is_some_and(|rx| rx.borrow().generation != st.generation);
                if !superseded && matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local)
                {
                    let _ = self.advance_after_finish(None).await;
                }
            }
            return;
        }

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.snapshot_tx.send_if_modified(|cur| {
            if !matches!(cur.target, PlaybackTarget::Local) {
                return false;
            }
            let next_status = match st.status {
                LocalPlaybackStatus::Playing => PlaybackStatus::Playing,
                LocalPlaybackStatus::Paused => PlaybackStatus::Paused,
                LocalPlaybackStatus::Idle => PlaybackStatus::Idle,
            };
            let next_ts = if next_status == PlaybackStatus::Playing {
                now_ms
            } else {
                0
            };
            if cur.status != next_status || cur.position.position_ms != st.position_ms {
                cur.status = next_status;
                cur.position = SoloistPosition {
                    position_ms: st.position_ms,
                    timestamp_ms: next_ts,
                    speed: 1.0,
                };
                true
            } else {
                false
            }
        });

        // 2. When playing a local track near its end, pre-queue the next local track for
        //    true gapless transition (or trigger early overlap when crossfade > 0).
        if st.status == LocalPlaybackStatus::Playing {
            let duration_ms = self
                .snapshot_tx
                .borrow()
                .current_track
                .as_ref()
                .map_or(0, |t| t.duration_ms);
            if duration_ms > 5_000 {
                let remaining_ms = duration_ms.saturating_sub(st.position_ms);
                let xfade_secs = self
                    .local_crossfade_secs
                    .load(std::sync::atomic::Ordering::Relaxed);
                let gapless_on = self
                    .local_gapless_enabled
                    .load(std::sync::atomic::Ordering::Relaxed);
                let repeat = *self.local_repeat.lock();
                if xfade_secs > 0 && repeat != RepeatMode::Track && st.position_ms > 500 {
                    let lead_ms = u32::from(xfade_secs)
                        .saturating_mul(1_000)
                        .min(duration_ms / 3);
                    if remaining_ms <= lead_ms
                        && remaining_ms > 200
                        && self.peek_next_local_for_gapless().is_some()
                    {
                        // Acquire cmd_lock FIRST so concurrent seek/pause/repeat/queue edits
                        // are fully visible before checking or advancing local_generation_handled.
                        let _cmd = self.cmd_lock.lock().await;
                        let live_st = self
                            .local_backend
                            .subscribe_state()
                            .map(|rx| rx.borrow().clone())
                            .unwrap_or_else(|| st.clone());
                        let live_dur = self
                            .snapshot_tx
                            .borrow()
                            .current_track
                            .as_ref()
                            .map_or(0, |t| t.duration_ms);
                        let live_remaining = live_dur.saturating_sub(live_st.position_ms);
                        let live_lead = u32::from(xfade_secs)
                            .saturating_mul(1_000)
                            .min(live_dur / 3);
                        let live_repeat = *self.local_repeat.lock();
                        let still_valid = live_st.generation == st.generation
                            && live_st.status == LocalPlaybackStatus::Playing
                            && matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local)
                            && live_repeat != RepeatMode::Track
                            && live_dur > 5_000
                            && live_remaining <= live_lead
                            && live_remaining > 200
                            && *self.local_generation_handled.lock() < live_st.generation;
                        if still_valid
                            && let Some((next_tr, _, _)) = self.peek_next_local_for_gapless()
                        {
                            let next_cap = if next_tr.duration_ms > 0 {
                                (next_tr.duration_ms / 3).max(200)
                            } else {
                                live_lead
                            };
                            let eff_xfade_ms = live_remaining.min(live_lead).min(next_cap);
                            if self.advance_after_finish(Some(eff_xfade_ms)).await {
                                let mut handled = self.local_generation_handled.lock();
                                *handled = (*handled).max(live_st.generation);
                            }
                        }
                    }
                } else if gapless_on
                    && remaining_ms <= 5_000
                    && remaining_ms > 100
                    && self.gapless_queued.lock().is_none()
                    && repeat != RepeatMode::Track
                {
                    let _cmd = self.cmd_lock.lock().await;
                    let superseded = self
                        .local_backend
                        .subscribe_state()
                        .is_some_and(|rx| rx.borrow().generation != st.generation);
                    if !superseded
                        && matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local)
                        && self.gapless_queued.lock().is_none()
                    {
                        let candidate = self.peek_next_local_for_gapless();
                        if let Some((next_track, from_vq, next_idx)) = candidate
                            && self
                                .local_backend
                                .queue_next_gapless(&next_track.uri)
                                .await
                                .is_ok()
                        {
                            *self.gapless_queued.lock() =
                                Some((next_track, from_vq, next_idx, st.generation));
                        }
                    }
                }
            }
        }
    }

    fn peek_next_local_for_gapless(&self) -> Option<(TrackRef, bool, Option<usize>)> {
        if let Some(head) = self.virtual_queue.lock().items().into_iter().next() {
            return is_local_uri(&head.uri).then_some((head, true, None));
        }
        if *self.local_shuffle.lock() {
            return None;
        }
        let (tracks, idx) = self.local_queue.lock().clone();
        if tracks.is_empty() {
            return None;
        }
        let repeat = *self.local_repeat.lock();
        let next_idx = if idx + 1 < tracks.len() {
            idx + 1
        } else if repeat == RepeatMode::Context {
            0
        } else {
            return None;
        };
        let next = tracks[next_idx].clone();
        is_local_uri(&next.uri).then_some((next, false, Some(next_idx)))
    }
}

pub(super) fn local_track_from_uri(uri: &str) -> TrackRef {
    if let Some(path) = path_from_local_uri(uri) {
        if let Some(meta) = read_metadata(&path, None) {
            return TrackRef::from_local_meta(&meta);
        }
        let fallback_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Local Track")
            .to_owned();
        return TrackRef {
            id: uri.to_owned(),
            uri: uri.to_owned(),
            name: fallback_name,
            artists: vec!["Unknown Artist".to_owned()],
            album_name: "Local Files".to_owned(),
            source: TrackSource::Local(path),
            ..TrackRef::default()
        };
    }
    TrackRef {
        id: uri.to_owned(),
        uri: uri.to_owned(),
        name: "Local Track".to_owned(),
        artists: vec!["Unknown Artist".to_owned()],
        album_name: "Local Files".to_owned(),
        source: TrackSource::Local(std::path::PathBuf::new()),
        ..TrackRef::default()
    }
}
