use std::collections::HashSet;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use spite_api::Track as ApiTrack;
use spite_soloist::{RepeatMode, SoloistCommand, SoloistEvent, SoloistPosition};

use super::{PlaybackController, PlaybackError};
use crate::jam::ConnectSessionMeta;
use crate::model::{PlaybackStatus, PlaybackTarget, TrackRef, TrackSource};

impl PlaybackController {
    pub fn refresh_context_lookahead_from_store(&self) {
        const MAX_QUEUE_DEPTH: usize = 85;
        let snap = self.snapshot_tx.borrow().clone();
        if snap.target == PlaybackTarget::Local {
            self.rebuild_local_queue_snapshot();
            return;
        }
        let (head, head_count) = {
            let s_base = self.soloist_base_queue.lock().clone();
            let r_base = self.remote_base_queue.lock().clone();
            let tail = self.extended_connect_tail.lock().clone();
            let base = if !s_base.is_empty() { s_base } else { r_base };
            let mut combined = base;
            combined.extend(tail);
            let len = combined.len();
            (combined, len)
        };

        if snap.shuffle || snap.context_uri.is_none() || head_count >= MAX_QUEUE_DEPTH {
            *self.context_lookahead.lock() = (snap.context_uri.clone(), Vec::new());
            self.rebuild_upcoming_queue();
            return;
        }

        let ctx_uri = snap.context_uri.as_deref().unwrap_or("");
        let context_tracks: Vec<TrackRef> = if let Some(pid) =
            ctx_uri.strip_prefix("spotify:playlist:")
        {
            self.store
                .get_playlist_tracks(pid)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|raw| serde_json::from_str::<TrackRef>(&raw).ok())
                .collect()
        } else if let Some(aid) = ctx_uri.strip_prefix("spotify:album:") {
            self.store
                .get_api_cache(&format!("album_tracks:{aid}"))
                .ok()
                .flatten()
                .and_then(|entry| serde_json::from_str::<Vec<TrackRef>>(&entry.payload_json).ok())
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let mut lookahead = Vec::new();
        if !context_tracks.is_empty() {
            let start_idx = head
                .iter()
                .rev()
                .find_map(|ht| {
                    context_tracks
                        .iter()
                        .position(|ct| !ct.uri.is_empty() && ct.uri == ht.uri)
                        .map(|idx| idx + 1)
                })
                .or_else(|| {
                    snap.current_track.as_ref().and_then(|cur| {
                        context_tracks
                            .iter()
                            .position(|ct| !ct.uri.is_empty() && ct.uri == cur.uri)
                            .map(|idx| idx + 1)
                    })
                });

            if let Some(start) = start_idx {
                let mut seen: HashSet<String> = head.iter().map(|t| t.uri.clone()).collect();
                if let Some(ref cur) = snap.current_track {
                    seen.insert(cur.uri.clone());
                }
                let budget = MAX_QUEUE_DEPTH.saturating_sub(head_count);
                for tr in context_tracks.into_iter().skip(start) {
                    if lookahead.len() >= budget {
                        break;
                    }
                    if !tr.uri.is_empty() && seen.insert(tr.uri.clone()) {
                        lookahead.push(tr);
                    }
                }
            }
        }

        *self.context_lookahead.lock() = (snap.context_uri, lookahead);
        self.rebuild_upcoming_queue();
    }

    pub(super) fn rebuild_upcoming_queue(&self) {
        const MAX_QUEUE_DEPTH: usize = 85;
        let current_uri = self
            .snapshot_tx
            .borrow()
            .current_track
            .as_ref()
            .map(|t| t.uri.clone());

        let (combined, lookahead_len, vq_count, vq_active) = {
            let vq_guard = self.virtual_queue.lock();
            let vq_active = vq_guard.is_active();
            let vq_items = vq_guard.items();
            drop(vq_guard);

            let s_base = self.soloist_base_queue.lock().clone();
            let r_base = self.remote_base_queue.lock().clone();
            let tail = self.extended_connect_tail.lock().clone();
            let (_, lookahead) = self.context_lookahead.lock().clone();

            let base = if !s_base.is_empty() { s_base } else { r_base };
            let mut out = Vec::with_capacity(
                (vq_items.len() + base.len() + tail.len() + lookahead.len()).min(MAX_QUEUE_DEPTH),
            );
            let mut seen = HashSet::new();
            let mut vq_count = 0usize;
            for t in vq_items {
                if out.len() >= MAX_QUEUE_DEPTH {
                    break;
                }
                if !t.uri.is_empty() {
                    seen.insert(t.uri.clone());
                    out.push(t);
                    vq_count += 1;
                }
            }
            if let Some(ref cur) = current_uri {
                seen.insert(cur.clone());
            }
            if self.is_inside_local_list() {
                let (list, idx) = self.local_queue.lock().clone();
                for t in list.into_iter().skip(idx + 1) {
                    if out.len() >= MAX_QUEUE_DEPTH {
                        break;
                    }
                    if !t.uri.is_empty() && seen.insert(t.uri.clone()) {
                        out.push(t);
                    }
                }
            }
            for t in base.into_iter().chain(tail) {
                if out.len() >= MAX_QUEUE_DEPTH {
                    break;
                }
                if !t.uri.is_empty() && seen.insert(t.uri.clone()) {
                    out.push(t);
                }
            }
            let head_len = out.len();
            for t in lookahead {
                if out.len() >= MAX_QUEUE_DEPTH {
                    break;
                }
                if !t.uri.is_empty() && seen.insert(t.uri.clone()) {
                    out.push(t);
                }
            }
            let added_lookahead = out.len().saturating_sub(head_len);
            (out, added_lookahead, vq_count, vq_active)
        };

        let local_uris = self.prune_local_queued_uris(current_uri.as_deref(), &combined);
        self.queue_tx.send_if_modified(|q| {
            let mut changed = false;
            if q.upcoming != combined {
                q.upcoming = combined.clone();
                changed = true;
            }
            let prev_auto_len = q.autoplay_uris.len();
            q.autoplay_uris.retain(|uri| {
                Some(uri.as_str()) != current_uri.as_deref()
                    && q.upcoming.iter().any(|t| t.uri == *uri)
            });
            if q.autoplay_uris.len() != prev_auto_len {
                changed = true;
            }
            if q.local_queued_uris != local_uris {
                q.local_queued_uris = local_uris.clone();
                changed = true;
            }
            if q.context_lookahead_count != lookahead_len {
                q.context_lookahead_count = lookahead_len;
                changed = true;
            }
            if q.virtual_up_next_count != vq_count {
                q.virtual_up_next_count = vq_count;
                changed = true;
            }
            if q.virtual_queue_active != vq_active {
                q.virtual_queue_active = vq_active;
                changed = true;
            }
            changed
        });
    }

    pub(super) fn maybe_record_spotify_play(&self, track: &TrackRef, context_uri: Option<&str>) {
        if track.name.trim().is_empty() || !matches!(track.source, TrackSource::Spotify) {
            return;
        }
        self.begin_listen(
            track,
            context_uri,
            self.snapshot().status == PlaybackStatus::Playing,
        );
    }

    pub(super) fn record_local_queued_uri(&self, uri: &str) {
        if uri.is_empty() {
            return;
        }
        let local_uris = {
            let mut list = self.local_queued_uris.lock();
            if !list.iter().any(|(u, _)| u == uri) {
                if list.len() >= 50 {
                    list.remove(0);
                }
                list.push((uri.to_owned(), Instant::now()));
            }
            list.iter().map(|(u, _)| u.clone()).collect::<Vec<_>>()
        };
        self.queue_tx.send_modify(|q| {
            q.local_queued_uris = local_uris;
        });
    }

    pub(super) fn prune_local_queued_uris(
        &self,
        current_uri: Option<&str>,
        upcoming: &[TrackRef],
    ) -> Vec<String> {
        let now = Instant::now();
        let mut list = self.local_queued_uris.lock();
        list.retain(|(uri, added_at)| {
            if Some(uri.as_str()) == current_uri {
                return false;
            }
            let within_grace = now.duration_since(*added_at) < Duration::from_secs(4);
            within_grace || upcoming.iter().any(|t| t.uri == *uri)
        });
        list.iter().map(|(u, _)| u.clone()).collect()
    }

    /// Hydrates undecorated Soloist `current_track` and `upcoming` queue items using
    /// full Spotify Web API metadata AND merges extended Connect queue tail items (tracks 11–20)
    /// beyond Soloist's 10-track WebSocket window without altering `autoplay_uris`.
    pub fn hydrate_from_connect_queue(
        &self,
        currently_playing: Option<&ApiTrack>,
        queue: &[ApiTrack],
    ) {
        if self.is_local_session() {
            return;
        }
        let cur_api = currently_playing.map(TrackRef::from_api_track);
        let queue_refs: Vec<TrackRef> = queue
            .iter()
            .filter(|t| t.is_track() && !t.uri.is_empty())
            .map(TrackRef::from_api_track)
            .collect();
        let find_hydrated = |uri: &str| -> Option<&TrackRef> {
            cur_api
                .as_ref()
                .filter(|t| t.uri == uri && !t.name.trim().is_empty())
                .or_else(|| {
                    queue_refs
                        .iter()
                        .find(|t| t.uri == uri && !t.name.trim().is_empty())
                })
        };

        let mut newly_hydrated_current: Option<(TrackRef, Option<String>)> = None;
        self.snapshot_tx.send_if_modified(|cur| {
            let Some(ref existing) = cur.current_track else {
                return false;
            };
            let was_unnamed = existing.name.trim().is_empty();
            if !was_unnamed {
                return false;
            }
            let Some(hydrated) = find_hydrated(&existing.uri) else {
                return false;
            };
            let merged = merge_track_metadata(existing.clone(), Some(hydrated));
            if merged != *existing {
                if !merged.name.trim().is_empty() {
                    newly_hydrated_current = Some((merged.clone(), cur.context_uri.clone()));
                }
                cur.current_track = Some(merged);
                true
            } else {
                false
            }
        });
        if let Some((track, ctx)) = newly_hydrated_current {
            self.maybe_record_spotify_play(&track, ctx.as_deref());
        }

        {
            let mut base = self.soloist_base_queue.lock();
            for tr in base.iter_mut() {
                if tr.name.trim().is_empty()
                    && let Some(hydrated) = find_hydrated(&tr.uri)
                {
                    *tr = merge_track_metadata(tr.clone(), Some(hydrated));
                }
            }
            let base_ref = if !base.is_empty() {
                base.clone()
            } else {
                queue_refs.clone()
            };
            if base.is_empty() && !queue_refs.is_empty() {
                *self.remote_base_queue.lock() = queue_refs.clone();
                *self.extended_connect_tail.lock() = Vec::new();
            } else {
                let new_tail = extract_extended_connect_tail(&base_ref, &queue_refs);
                *self.extended_connect_tail.lock() = new_tail;
            }
        }
        self.refresh_context_lookahead_from_store();
    }

    /// Updates internal playback and queue snapshots from one inbound Soloist
    /// WebSocket event, returning `Some(TrackRef)` when a new track starts.
    pub fn apply_soloist_event(&self, event: &SoloistEvent) -> Option<TrackRef> {
        // Soloist keeps reporting its paused track while local files play.
        if self.is_local_session() {
            return None;
        }
        let mut new_track: Option<TrackRef> = None;
        let is_remote_target = matches!(
            self.snapshot_tx.borrow().target,
            PlaybackTarget::RemoteConnect { .. }
        );
        let soloist_currently_active = self.soloist.status().is_active;

        let mut bridge_changed = false;
        let prev_uri_before = self
            .snapshot_tx
            .borrow()
            .current_track
            .as_ref()
            .map(|t| t.uri.clone());
        match event {
            SoloistEvent::PlaybackState(snap) => {
                if !snap.is_active && is_remote_target {
                    return None;
                }
                let existing_cur = self.snapshot_tx.borrow().current_track.clone();
                let maybe_track = TrackRef::from_soloist_entity(&snap.item)
                    .map(|t| merge_track_metadata(t, existing_cur.as_ref()));
                let prev_uri = existing_cur.as_ref().map(|t| t.uri.as_str());
                if let Some(ref t) = maybe_track
                    && prev_uri != Some(t.uri.as_str())
                {
                    new_track = Some(t.clone());
                    bridge_changed = true;
                }
                if let Some(ref t) = maybe_track
                    && self.pending_local_list_bridge.lock().as_deref() == Some(t.uri.as_str())
                {
                    let next_bridge = self.pending_local_list_bridge.lock().take();
                    if next_bridge.is_some() {
                        *self.local_list_bridge.lock() = next_bridge;
                        bridge_changed = true;
                    }
                }
                if snap.is_active {
                    *self.explicit_remote_device.lock() = false;
                    self.clear_connect_meta();
                    self.virtual_queue.lock().resume_local_control();
                    self.set_own_volume(snap.volume);
                }
                self.snapshot_tx.send_modify(|cur| {
                    if snap.is_active {
                        cur.target = PlaybackTarget::Soloist;
                    }
                    if new_track.is_some() || restarted(cur, snap.position.position_ms) {
                        cur.generation = cur.generation.wrapping_add(1);
                    }
                    cur.status = PlaybackStatus::from_soloist(&snap.status);
                    cur.current_track = maybe_track.clone();
                    cur.context_uri =
                        (!snap.context.uri.is_empty()).then(|| snap.context.uri.clone());
                    cur.context_name =
                        (!snap.context.name.is_empty()).then(|| snap.context.name.clone());
                    cur.position = snap.position;
                    cur.volume = snap.volume;
                    cur.shuffle = snap.shuffle;
                    cur.repeat = snap.repeat;
                });
                if bridge_changed || prev_uri_before != maybe_track.as_ref().map(|t| t.uri.clone())
                {
                    self.rebuild_upcoming_queue();
                }
            }
            SoloistEvent::TrackChanged { item } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                let existing_cur = self.snapshot_tx.borrow().current_track.clone();
                let maybe_track = TrackRef::from_soloist_entity(item)
                    .map(|t| merge_track_metadata(t, existing_cur.as_ref()));
                // Always treat TrackChanged as a new play instance (even for consecutive identical URIs)
                // so play history, scrobbles, AppEvent::TrackChanged, and handed_to_soloist reset properly.
                new_track = maybe_track.clone();
                if let Some(ref t) = maybe_track
                    && self.pending_local_list_bridge.lock().as_deref() == Some(t.uri.as_str())
                {
                    let next_bridge = self.pending_local_list_bridge.lock().take();
                    if next_bridge.is_some() {
                        *self.local_list_bridge.lock() = next_bridge;
                    }
                }
                self.snapshot_tx.send_modify(|cur| {
                    cur.generation = cur.generation.wrapping_add(1);
                    cur.current_track = maybe_track;
                    cur.position = SoloistPosition {
                        position_ms: 0,
                        timestamp_ms: 0,
                        speed: 1.0,
                    };
                });
                self.refresh_context_lookahead_from_store();
            }
            SoloistEvent::PlaybackChanged { status } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                self.snapshot_tx.send_modify(|cur| {
                    let next = PlaybackStatus::from_soloist(status);
                    if cur.status == PlaybackStatus::Playing && next != PlaybackStatus::Playing {
                        let dur = cur.current_track.as_ref().map_or(0, |t| t.duration_ms);
                        cur.position.position_ms = cur.position.projected_clamped(true, dur);
                        cur.position.timestamp_ms = 0;
                    }
                    cur.status = next;
                });
            }
            SoloistEvent::PositionSync { position } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                self.snapshot_tx.send_modify(|cur| {
                    if restarted(cur, position.position_ms) {
                        cur.generation = cur.generation.wrapping_add(1);
                    }
                    cur.position = *position;
                });
            }
            SoloistEvent::VolumeChanged { volume } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                if soloist_currently_active {
                    self.set_own_volume(*volume);
                }
                self.snapshot_tx.send_modify(|cur| {
                    cur.volume = *volume;
                });
            }
            SoloistEvent::DeviceChanged { is_active, .. } => {
                if *is_active {
                    *self.explicit_remote_device.lock() = false;
                    *self.remote_base_queue.lock() = Vec::new();
                    self.clear_connect_meta();
                    self.virtual_queue.lock().resume_local_control();
                } else {
                    *self.soloist_base_queue.lock() = Vec::new();
                    *self.extended_connect_tail.lock() = Vec::new();
                    *self.context_lookahead.lock() = (None, Vec::new());
                }
                self.snapshot_tx.send_modify(|cur| {
                    if *is_active {
                        cur.target = PlaybackTarget::Soloist;
                    } else if matches!(cur.target, PlaybackTarget::Soloist) {
                        cur.target = PlaybackTarget::None;
                    }
                });
            }
            SoloistEvent::ContextChanged { context } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                let next_uri = (!context.uri.is_empty()).then(|| context.uri.clone());
                if self.context_lookahead.lock().0 != next_uri {
                    *self.context_lookahead.lock() = (next_uri.clone(), Vec::new());
                }
                self.snapshot_tx.send_modify(|cur| {
                    cur.context_uri = next_uri;
                    cur.context_name = (!context.name.is_empty()).then(|| context.name.clone());
                });
                self.refresh_context_lookahead_from_store();
            }
            SoloistEvent::OptionsChanged { shuffle, repeat } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                if *shuffle {
                    *self.context_lookahead.lock() = (None, Vec::new());
                }
                self.snapshot_tx.send_modify(|cur| {
                    cur.shuffle = *shuffle;
                    cur.repeat = *repeat;
                });
                self.refresh_context_lookahead_from_store();
            }
            SoloistEvent::QueueChanged { upcoming } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                let raw_items: Vec<TrackRef> = upcoming
                    .iter()
                    .filter_map(TrackRef::from_soloist_entity)
                    .collect();
                let current_uri = self
                    .snapshot_tx
                    .borrow()
                    .current_track
                    .as_ref()
                    .map(|t| t.uri.clone());
                let prev_items = self.queue_tx.borrow().upcoming.clone();
                let merged_base: Vec<TrackRef> = raw_items
                    .into_iter()
                    .map(|t| {
                        let existing = prev_items.iter().find(|prev| prev.uri == t.uri);
                        merge_track_metadata(t, existing)
                    })
                    .collect();

                {
                    *self.soloist_base_queue.lock() = merged_base.clone();
                    *self.remote_base_queue.lock() = Vec::new();
                    let mut tail = self.extended_connect_tail.lock();
                    if merged_base.is_empty() {
                        tail.clear();
                    } else {
                        while let Some(front) = tail.first() {
                            if Some(front.uri.as_str()) == current_uri.as_deref()
                                || merged_base.iter().any(|b| b.uri == front.uri)
                            {
                                tail.remove(0);
                            } else {
                                break;
                            }
                        }
                    }
                }
                self.refresh_context_lookahead_from_store();
            }
            SoloistEvent::Disconnected => {
                *self.soloist_base_queue.lock() = Vec::new();
                *self.remote_base_queue.lock() = Vec::new();
                *self.extended_connect_tail.lock() = Vec::new();
                *self.context_lookahead.lock() = (None, Vec::new());
                self.snapshot_tx.send_modify(|cur| {
                    if matches!(cur.target, PlaybackTarget::Soloist) {
                        cur.target = PlaybackTarget::None;
                        cur.status = PlaybackStatus::Idle;
                    }
                });
            }
            SoloistEvent::AuthState { is_active, .. } => {
                if *is_active {
                    *self.explicit_remote_device.lock() = false;
                    self.clear_connect_meta();
                    self.snapshot_tx.send_modify(|cur| {
                        cur.target = PlaybackTarget::Soloist;
                    });
                }
            }
            SoloistEvent::CommandResult { .. } | SoloistEvent::Error { .. } => {}
        }

        if let Some(ref track) = new_track {
            *self.handed_to_soloist.lock() = false;
            let ctx = self.snapshot_tx.borrow().context_uri.clone();
            self.maybe_record_spotify_play(track, ctx.as_deref());
        }
        new_track
    }

    pub(crate) async fn guard_queue_response(
        &self,
        request: &crate::PlaybackSnapshot,
    ) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        let guard = self.cmd_lock.lock().await;
        let current = self.snapshot();
        (current.target == request.target
            && current.target != PlaybackTarget::Local
            && current.generation == request.generation
            && current.status == request.status
            && current.current_track.as_ref().map(|t| &t.uri)
                == request.current_track.as_ref().map(|t| &t.uri))
        .then_some(guard)
    }

    pub(super) fn clear_idle_connect(&self) {
        if self.soloist.status().is_active
            || !matches!(self.snapshot().target, PlaybackTarget::RemoteConnect { .. })
        {
            return;
        }
        self.clear_connect_meta();
        self.snapshot_tx.send_modify(|s| {
            s.status = PlaybackStatus::Idle;
            s.current_track = None;
            s.position = Default::default();
            s.context_uri = None;
            s.context_name = None;
        });
        self.set_remote_upcoming(Vec::new(), Vec::new());
    }

    pub async fn refresh_connect_state(&self) -> Result<(), PlaybackError> {
        // `/me/player` reports the last Spotify device even when it is idle, so applying it
        // here would point the controls at that device while the local file keeps playing.
        if self.is_local_session() {
            return Ok(());
        }
        let before = self.snapshot();
        let result = self.api.player_state().await?;
        let _guard = self.cmd_lock.lock().await;
        let now = self.snapshot();
        if self.is_local_session()
            || before.target != now.target
            || before.generation != now.generation
        {
            return Ok(());
        }
        let Some(state) = result else {
            self.clear_idle_connect();
            return Ok(());
        };
        let soloist_status = self.soloist.status();
        let soloist_dev_id = self.soloist.device_id();
        let is_soloist_dev = soloist_dev_id.is_some() && soloist_dev_id == state.device.id;

        if !is_soloist_dev && let Some(dev_id) = state.device.id.clone() {
            *self.preferred_remote_device_id.lock() = Some(dev_id);
        }

        let context_uri = state
            .context
            .as_ref()
            .map(|c| c.uri.clone())
            .filter(|s| !s.is_empty());

        let mut soloist_active = soloist_status.is_active;

        // Split-brain detection: if Spotify Connect says a *different* device is actively
        // playing OR is now the active Connect device (e.g. transferred from official Spotify
        // while paused or mid-handoff) while local Soloist still thinks it is active, yield
        // Soloist immediately unless we literally just triggered local playback in the last 4s.
        if soloist_active && !is_soloist_dev && (state.is_playing || state.device.is_active) {
            let just_started_local = self
                .last_local_play_at
                .lock()
                .is_some_and(|ts| ts.elapsed() < Duration::from_secs(4));
            if !just_started_local {
                log::warn!(
                    "Connect reports active device {}; yielding local Soloist to prevent split-brain",
                    state.device.name
                );
                let _ = self.soloist.send_command(SoloistCommand::Pause).await;
                let _ = self.soloist.send_command(SoloistCommand::Deactivate).await;
                *self.soloist_base_queue.lock() = Vec::new();
                *self.extended_connect_tail.lock() = Vec::new();
                soloist_active = false;
            }
        }

        if is_soloist_dev {
            *self.connect_meta.lock() = ConnectSessionMeta {
                device_id: state.device.id.clone(),
                device_name: state.device.name.clone(),
                device_kind: state.device.kind.clone(),
                is_private_session: state.device.is_private_session,
                is_restricted_device: false,
                smart_shuffle: state.smart_shuffle,
                disallows: spite_api::ConnectDisallows::default(),
                context_uri: context_uri.clone(),
            };
        } else if !soloist_active {
            *self.connect_meta.lock() = ConnectSessionMeta {
                device_id: state.device.id.clone(),
                device_name: state.device.name.clone(),
                device_kind: state.device.kind.clone(),
                is_private_session: state.device.is_private_session,
                is_restricted_device: state.device.is_restricted,
                smart_shuffle: state.smart_shuffle,
                disallows: state.actions.disallows.clone(),
                context_uri: context_uri.clone(),
            };
        } else {
            self.clear_connect_meta();
        }

        // Only overwrite snapshot when Soloist itself isn't actively driving local playback.
        if !soloist_active {
            let prev_track_uri = self
                .snapshot_tx
                .borrow()
                .current_track
                .as_ref()
                .map(|t| t.uri.clone());
            let track = state.item.as_ref().map(TrackRef::from_api_track);
            let target = match state.device.id {
                Some(id) => PlaybackTarget::RemoteConnect {
                    device_id: id,
                    device_name: state.device.name,
                },
                None => PlaybackTarget::None,
            };
            self.snapshot_tx.send_modify(|cur| {
                if track.as_ref().map(|t| &t.uri) != prev_track_uri.as_ref()
                    || restarted(cur, state.progress_ms.unwrap_or(u32::MAX))
                {
                    cur.generation = cur.generation.wrapping_add(1);
                }
                cur.target = target;
                cur.status = if state.is_playing {
                    PlaybackStatus::Playing
                } else {
                    PlaybackStatus::Paused
                };
                cur.current_track = track.clone();
                cur.context_uri = context_uri.clone();
                cur.position = SoloistPosition {
                    position_ms: state.progress_ms.unwrap_or(0),
                    timestamp_ms: if state.is_playing {
                        SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0)
                    } else {
                        0
                    },
                    speed: 1.0,
                };
                cur.volume = state.device.volume_percent.unwrap_or(cur.volume);
                cur.shuffle = state.shuffle_state;
                cur.repeat = RepeatMode::from_wire(Some(state.repeat_state.as_str()));
            });
            if state.is_playing
                && let Some(ref t) = track
                && prev_track_uri.as_deref() != Some(t.uri.as_str())
            {
                self.maybe_record_spotify_play(t, context_uri.as_deref());
            }
        } else if is_soloist_dev
            && let Some(ref item) = state.item
            && !item.name.trim().is_empty()
        {
            let hydrated = TrackRef::from_api_track(item);
            let mut recorded: Option<(TrackRef, Option<String>)> = None;
            self.snapshot_tx.send_if_modified(|cur| {
                let Some(ref existing) = cur.current_track else {
                    return false;
                };
                if !existing.name.trim().is_empty() || existing.uri != hydrated.uri {
                    return false;
                }
                let merged = merge_track_metadata(existing.clone(), Some(&hydrated));
                if !merged.name.trim().is_empty() {
                    recorded = Some((merged.clone(), cur.context_uri.clone()));
                }
                cur.current_track = Some(merged);
                true
            });
            if let Some((t, ctx)) = recorded {
                self.maybe_record_spotify_play(&t, ctx.as_deref());
            }
        }
        Ok(())
    }
}

// Connect does not supply a play-instance id. Infer a repeated URI only
// across an observed end-to-start transition, allowing for the poll interval.
fn restarted(cur: &crate::PlaybackSnapshot, next_ms: u32) -> bool {
    let duration = cur
        .current_track
        .as_ref()
        .map_or(0, |track| track.duration_ms);
    let window = (duration / 3).min(12000);
    let projected = cur.position.projected_clamped(true, duration);
    cur.status == PlaybackStatus::Playing
        && window > 0
        && next_ms < window
        && projected >= duration - window
}

fn extract_extended_connect_tail(base: &[TrackRef], connect_queue: &[TrackRef]) -> Vec<TrackRef> {
    if connect_queue.is_empty() {
        return Vec::new();
    }
    if base.is_empty() {
        return connect_queue.to_vec();
    }
    if let Some(last_base) = base.last()
        && let Some(pos) = connect_queue.iter().rposition(|t| t.uri == last_base.uri)
    {
        return connect_queue[pos + 1..].to_vec();
    }
    if connect_queue.len() > base.len() {
        return connect_queue[base.len()..].to_vec();
    }
    Vec::new()
}

fn merge_track_metadata(mut incoming: TrackRef, existing: Option<&TrackRef>) -> TrackRef {
    let Some(prev) = existing else {
        return incoming;
    };
    if incoming.uri != prev.uri || !incoming.name.trim().is_empty() {
        return incoming;
    }
    if !prev.name.trim().is_empty() {
        incoming.name = prev.name.clone();
    }
    if incoming.artists.is_empty() && !prev.artists.is_empty() {
        incoming.artists = prev.artists.clone();
    }
    if incoming.artist_ids.is_empty() && !prev.artist_ids.is_empty() {
        incoming.artist_ids = prev.artist_ids.clone();
    }
    if incoming.album_id.is_empty() && !prev.album_id.is_empty() {
        incoming.album_id = prev.album_id.clone();
    }
    if incoming.album_name.is_empty() && !prev.album_name.is_empty() {
        incoming.album_name = prev.album_name.clone();
    }
    if incoming.cover_url.is_empty() && !prev.cover_url.is_empty() {
        incoming.cover_url = prev.cover_url.clone();
    }
    if incoming.duration_ms == 0 && prev.duration_ms > 0 {
        incoming.duration_ms = prev.duration_ms;
    }
    incoming
}
