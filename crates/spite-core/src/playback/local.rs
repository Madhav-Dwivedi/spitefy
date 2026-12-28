use std::time::{SystemTime, UNIX_EPOCH};

use rand::Rng as _;
use spite_audio::{LocalAudioState, LocalPlaybackStatus, path_from_local_uri, read_metadata};
use spite_soloist::{RepeatMode, SoloistCommand, SoloistPosition};

use super::{PlaybackController, PlaybackError};
use crate::model::{PlaybackStatus, PlaybackTarget, TrackRef, TrackSource};

impl PlaybackController {
    pub async fn stop_local_playback(&self) {
        self.stop_local_if_active().await;
    }

    pub(super) async fn stop_local_if_active(&self) {
        let was_local = matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local);
        *self.local_queue.lock() = (Vec::new(), 0);
        self.local_user_queue.lock().clear();
        if was_local {
            let _ = self.local_backend.stop().await;
        }
    }

    pub(super) fn rebuild_local_queue_snapshot(&self) {
        const MAX_QUEUE_DEPTH: usize = 85;
        let vq_items = self.virtual_queue.lock().items();
        let vq_active = self.virtual_queue.lock().is_active();
        let user_q: Vec<TrackRef> = self.local_user_queue.lock().iter().cloned().collect();
        let (tracks, idx) = self.local_queue.lock().clone();
        let shuffle = *self.local_shuffle.lock();
        let repeat = *self.local_repeat.lock();

        let mut upcoming = Vec::with_capacity(MAX_QUEUE_DEPTH);
        let mut user_uris = Vec::with_capacity(vq_items.len() + user_q.len());
        let mut vq_count = 0usize;
        for t in vq_items {
            if upcoming.len() >= MAX_QUEUE_DEPTH {
                break;
            }
            user_uris.push(t.uri.clone());
            upcoming.push(t);
            vq_count += 1;
        }
        for t in user_q {
            if upcoming.len() >= MAX_QUEUE_DEPTH {
                break;
            }
            user_uris.push(t.uri.clone());
            upcoming.push(t);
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
        self.local_backend
            .play_local(&track.uri)
            .await
            .map_err(PlaybackError::Unavailable)?;
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let shuffle = *self.local_shuffle.lock();
        let repeat = *self.local_repeat.lock();
        self.snapshot_tx.send_modify(|cur| {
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
        self.local_user_queue.lock().clear();
        self.start_local_track_unlocked(chosen).await
    }

    pub(super) async fn step_local_unlocked(
        &self,
        advance: bool,
        is_auto_finish: bool,
    ) -> Result<(), PlaybackError> {
        let repeat = *self.local_repeat.lock();
        let shuffle = *self.local_shuffle.lock();

        if is_auto_finish && repeat == RepeatMode::Track {
            let current = {
                let (tracks, idx) = self.local_queue.lock().clone();
                tracks.get(idx).cloned()
            }
            .or_else(|| self.snapshot_tx.borrow().current_track.clone());
            if let Some(track) = current {
                return self.start_local_track_unlocked(track).await;
            }
            return Ok(());
        }

        if advance {
            let vnext_opt = self.virtual_queue.lock().pop_next();
            if let Some(vnext) = vnext_opt {
                if vnext.uri.starts_with("spite:local:") {
                    return self.start_local_track_unlocked(vnext).await;
                }
                // Mixed queue handoff: Local -> Spotify Soloist
                let _ = self.local_backend.stop().await;
                self.snapshot_tx.send_modify(|cur| {
                    if matches!(cur.target, PlaybackTarget::Local) {
                        cur.target = PlaybackTarget::Soloist;
                    }
                });
                if !self.soloist.status().is_active {
                    let _ = self.soloist.send_command(SoloistCommand::Activate).await;
                }
                self.soloist
                    .send_command(SoloistCommand::PlayUri(vnext.uri))
                    .await?;
                self.rebuild_upcoming_queue();
                return Ok(());
            }
            let queued_opt = self.local_user_queue.lock().pop_front();
            if let Some(queued) = queued_opt {
                return self.start_local_track_unlocked(queued).await;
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
                return self.start_local_track_unlocked(track).await;
            }
            let _ = self.local_backend.stop().await;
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
            return self.start_local_track_unlocked(track).await;
        }
        Ok(())
    }

    pub async fn handle_local_audio_state(&self, st: &LocalAudioState) {
        if !matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local) {
            return;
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
                if matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local) {
                    let _ = self.step_local_unlocked(true, true).await;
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
