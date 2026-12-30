use std::time::{Instant, SystemTime, UNIX_EPOCH};

use spite_api::PlayOffset;
use spite_soloist::{RepeatMode, SoloistCommand};

use super::local::local_track_from_uri;
use super::{PlaybackController, PlaybackError, RouteTarget, is_local_uri};
use crate::model::{PlaybackStatus, PlaybackTarget, TrackRef};

pub(super) fn playback_suffix(uris: &[String], start: usize) -> Vec<&str> {
    uris.iter().skip(start).map(String::as_str).collect()
}

impl PlaybackController {
    pub async fn play(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        let takeover = !matches!(self.snapshot().target, PlaybackTarget::RemoteConnect { .. });
        match self.resolve_route(None, takeover) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                *self.last_local_play_at.lock() = Some(Instant::now());
                self.soloist.send_command(SoloistCommand::Play).await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api
                    .remote_play(device_id.as_deref(), None, None, None)
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                self.local_backend
                    .resume()
                    .await
                    .map_err(PlaybackError::Unavailable)?;
                let now_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                self.snapshot_tx.send_modify(|cur| {
                    cur.status = PlaybackStatus::Playing;
                    cur.position.timestamp_ms = now_ms;
                });
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn play_uri(&self, uri: &str) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(Some(uri), true) {
            RouteTarget::Soloist { needs_activate } => {
                self.stop_local_if_active().await;
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                *self.last_local_play_at.lock() = Some(Instant::now());
                // Prefer Web API `PUT /me/player/play?device_id=<verified_soloist>` so Spotify Connect
                // owns the session and transferring to another device from official Spotify works cleanly
                // without picking a new track. Fall back to Soloist WS PlayUri if Web API is unavailable.
                let is_track_uri = uri.starts_with("spotify:track:");
                if let Some(dev_id) = self.verified_soloist_device_id().await {
                    let api_res = if is_track_uri {
                        let list = [uri];
                        self.api
                            .remote_play(Some(&dev_id), None, Some(&list), None)
                            .await
                    } else {
                        self.api
                            .remote_play(Some(&dev_id), Some(uri), None, None)
                            .await
                    };
                    match api_res {
                        Ok(()) => return Ok(()),
                        Err(err) => {
                            log::warn!(
                                "Web API play_uri failed ({err}); falling back to Soloist PlayUri"
                            );
                        }
                    }
                }
                self.soloist
                    .send_command(SoloistCommand::PlayUri(uri.to_owned()))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.stop_local_if_active().await;
                if uri.starts_with("spotify:track:") {
                    let list = [uri];
                    self.api
                        .remote_play(device_id.as_deref(), None, Some(&list), None)
                        .await?;
                } else {
                    self.api
                        .remote_play(device_id.as_deref(), Some(uri), None, None)
                        .await?;
                }
                Ok(())
            }
            RouteTarget::Local => {
                if self.soloist.status().is_active {
                    let _ = self.soloist.send_command(SoloistCommand::Pause).await;
                }
                let track = local_track_from_uri(uri);
                *self.local_queue.lock() = (vec![track.clone()], 0);
                *self.resume_soloist_after_local.lock() = false;
                self.start_local_track_unlocked(track).await
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn play_context(
        &self,
        context_uri: &str,
        offset: Option<PlayOffset>,
        fallback_track_uri: Option<&str>,
    ) -> Result<(), PlaybackError> {
        let fallback_uris: Vec<String> =
            fallback_track_uri.into_iter().map(str::to_owned).collect();
        self.play_context_with_fallback_uris(context_uri, offset, &fallback_uris, 0)
            .await
    }

    /// Plays `context_uri` (album or playlist) at `offset`, always targeting a verified
    /// Soloist Connect device ID so Spotify never routes an untargeted `PUT /me/player/play`
    /// onto another PC/phone. If Web API context play is unavailable or returns an error,
    /// plays `fallback_uris[start_index]` via Soloist and queues the remaining context tracks
    /// cleanly so album/playlist order is preserved.
    pub async fn play_context_with_fallback_uris(
        &self,
        context_uri: &str,
        offset: Option<PlayOffset>,
        fallback_uris: &[String],
        start_index: usize,
    ) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(Some(context_uri), true) {
            RouteTarget::Soloist { needs_activate } => {
                self.stop_local_if_active().await;
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                *self.last_local_play_at.lock() = Some(Instant::now());
                if let Some(dev_id) = self.verified_soloist_device_id().await {
                    match self
                        .api
                        .remote_play_with_offset(
                            Some(&dev_id),
                            Some(context_uri),
                            None,
                            offset.as_ref(),
                            None,
                        )
                        .await
                    {
                        Ok(()) => return Ok(()),
                        Err(err) => {
                            log::warn!(
                                "Web API play_context failed ({err}); falling back to Soloist track queue"
                            );
                        }
                    }
                } else {
                    log::warn!(
                        "Soloist Connect device not visible in /me/player/devices; falling back to Soloist track queue"
                    );
                }

                if !fallback_uris.is_empty() {
                    let idx = start_index.min(fallback_uris.len() - 1);
                    self.soloist
                        .send_command(SoloistCommand::PlayUri(fallback_uris[idx].clone()))
                        .await?;
                    for uri in fallback_uris[idx + 1..].iter() {
                        self.soloist
                            .send_command(SoloistCommand::AddToQueue(uri.clone()))
                            .await?;
                    }
                    return Ok(());
                }
                self.soloist
                    .send_command(SoloistCommand::PlayUri(context_uri.to_owned()))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.stop_local_if_active().await;
                self.api
                    .remote_play_with_offset(
                        device_id.as_deref(),
                        Some(context_uri),
                        None,
                        offset.as_ref(),
                        None,
                    )
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                if !fallback_uris.is_empty() {
                    let tracks: Vec<TrackRef> = fallback_uris
                        .iter()
                        .map(|u| local_track_from_uri(u))
                        .collect();
                    let idx = start_index.min(tracks.len().saturating_sub(1));
                    let chosen = tracks[idx].clone();
                    *self.local_queue.lock() = (tracks, idx);
                    *self.resume_soloist_after_local.lock() = false;
                    if self.soloist.status().is_active {
                        let _ = self.soloist.send_command(SoloistCommand::Pause).await;
                    }
                    self.start_local_track_unlocked(chosen).await
                } else {
                    Err(PlaybackError::Unavailable(
                        "Cannot play context URI on Local Files backend.".to_owned(),
                    ))
                }
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn play_track_list(
        &self,
        uris: &[String],
        start_index: usize,
    ) -> Result<(), PlaybackError> {
        if uris.is_empty() {
            return Ok(());
        }
        let idx = start_index.min(uris.len().saturating_sub(1));
        let local_count = uris.iter().filter(|u| is_local_uri(u)).count();
        if local_count > 0 && local_count < uris.len() {
            // Spotify rejects a list that contains local files, so step through it here.
            let tracks = uris.iter().map(|u| self.known_track(u)).collect();
            return self.play_local_track_list(tracks, idx).await;
        }
        // The Personal play endpoint accepts an array of URIs. Its offset is
        // for album/playlist contexts only. Send the entire requested suffix.
        let list = playback_suffix(uris, idx);

        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(Some(&uris[idx]), true) {
            RouteTarget::Soloist { needs_activate } => {
                self.stop_local_if_active().await;
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                *self.last_local_play_at.lock() = Some(Instant::now());
                if let Some(dev_id) = self.verified_soloist_device_id().await {
                    match self
                        .api
                        .remote_play_with_offset(Some(&dev_id), None, Some(&list), None, None)
                        .await
                    {
                        Ok(()) => return Ok(()),
                        Err(err) => {
                            log::warn!(
                                "Web API play_track_list failed ({err}); falling back to Soloist track queue"
                            );
                        }
                    }
                }
                self.soloist
                    .send_command(SoloistCommand::PlayUri(uris[idx].clone()))
                    .await?;
                for uri in uris[idx + 1..].iter() {
                    self.soloist
                        .send_command(SoloistCommand::AddToQueue(uri.clone()))
                        .await?;
                }
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.stop_local_if_active().await;
                self.api
                    .remote_play_with_offset(device_id.as_deref(), None, Some(&list), None, None)
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                if self.soloist.status().is_active {
                    let _ = self.soloist.send_command(SoloistCommand::Pause).await;
                }
                let tracks: Vec<TrackRef> = uris.iter().map(|u| local_track_from_uri(u)).collect();
                let chosen = tracks[idx].clone();
                *self.local_queue.lock() = (tracks, idx);
                *self.resume_soloist_after_local.lock() = false;
                self.start_local_track_unlocked(chosen).await
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn pause(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist.send_command(SoloistCommand::Pause).await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api.remote_pause(device_id.as_deref()).await?;
                Ok(())
            }
            RouteTarget::Local => {
                self.local_backend
                    .pause()
                    .await
                    .map_err(PlaybackError::Unavailable)?;
                self.snapshot_tx.send_modify(|cur| {
                    if cur.status == PlaybackStatus::Playing {
                        let dur = cur.current_track.as_ref().map_or(0, |t| t.duration_ms);
                        cur.position.position_ms = cur.position.projected_clamped(true, dur);
                        cur.position.timestamp_ms = 0;
                    }
                    cur.status = PlaybackStatus::Paused;
                });
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn next(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                // Soloist already holds the next Up Next item once it was handed over.
                let handed_over = std::mem::take(&mut *self.handed_to_soloist.lock());
                let vnext_opt = if handed_over {
                    None
                } else {
                    self.virtual_queue.lock().pop_next()
                };
                if vnext_opt.is_none() && !handed_over && self.is_inside_local_list() {
                    return self.continue_local_list().await;
                }
                if let Some(vnext) = vnext_opt {
                    if is_local_uri(&vnext.uri) {
                        return self.switch_soloist_to_local(vnext).await;
                    }
                    self.extend_local_list_bridge(&vnext.uri);
                    if needs_activate {
                        self.ensure_soloist_active().await?;
                    }
                    *self.last_local_play_at.lock() = Some(Instant::now());
                    self.soloist
                        .send_command(SoloistCommand::PlayUri(vnext.uri))
                        .await?;
                    self.rebuild_upcoming_queue();
                    return Ok(());
                }
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist.send_command(SoloistCommand::Next).await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api.remote_next(device_id.as_deref()).await?;
                Ok(())
            }
            RouteTarget::Local => self.step_local_unlocked(true, false).await,
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn prev(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if self.is_inside_local_list() {
                    let snap = self.snapshot_tx.borrow().clone();
                    let dur = snap.current_track.as_ref().map_or(0, |t| t.duration_ms);
                    let projected = snap
                        .position
                        .projected_clamped(snap.status == PlaybackStatus::Playing, dur);
                    if projected > 3_000 {
                        if needs_activate {
                            self.ensure_soloist_active().await?;
                        }
                        self.soloist.send_command(SoloistCommand::Seek(0)).await?;
                        return Ok(());
                    }
                    *self.local_list_bridge.lock() = None;
                    *self.pending_local_list_bridge.lock() = None;
                    self.step_local_unlocked(false, false).await?;
                    if self.left_soloist_after_step() && self.soloist.status().is_active {
                        let _ = self.soloist.send_command(SoloistCommand::Pause).await;
                    }
                    return Ok(());
                }
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist.send_command(SoloistCommand::Prev).await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api.remote_prev(device_id.as_deref()).await?;
                Ok(())
            }
            RouteTarget::Local => self.step_local_unlocked(false, false).await,
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn seek(&self, position_ms: u32) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist
                    .send_command(SoloistCommand::Seek(position_ms))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api
                    .remote_seek(device_id.as_deref(), position_ms)
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                self.local_backend
                    .seek(position_ms)
                    .await
                    .map_err(PlaybackError::Unavailable)?;
                let now_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                self.snapshot_tx.send_modify(|cur| {
                    cur.position.position_ms = position_ms;
                    cur.position.timestamp_ms = if cur.status == PlaybackStatus::Playing {
                        now_ms
                    } else {
                        0
                    };
                });
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn set_volume(&self, volume: u8) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        let vol = volume.min(100);
        let route = self.resolve_route(None, false);
        if matches!(route, RouteTarget::Soloist { .. } | RouteTarget::Local) {
            self.set_own_volume(vol);
        }
        match route {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist
                    .send_command(SoloistCommand::SetVolume(vol))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api.remote_volume(device_id.as_deref(), vol).await?;
                Ok(())
            }
            RouteTarget::Local => {
                self.local_backend
                    .set_volume(vol)
                    .await
                    .map_err(PlaybackError::Unavailable)?;
                self.snapshot_tx.send_modify(|cur| {
                    cur.volume = vol;
                });
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn set_shuffle(&self, enabled: bool) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist
                    .send_command(SoloistCommand::SetShuffle(enabled))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api
                    .remote_shuffle(device_id.as_deref(), enabled)
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                *self.local_shuffle.lock() = enabled;
                self.invalidate_gapless_queued();
                self.snapshot_tx.send_modify(|cur| {
                    cur.shuffle = enabled;
                });
                self.rebuild_local_queue_snapshot();
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn set_repeat(&self, mode: RepeatMode) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist
                    .send_command(SoloistCommand::SetRepeat(mode))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api
                    .remote_repeat(device_id.as_deref(), mode.as_str())
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                *self.local_repeat.lock() = mode;
                self.invalidate_gapless_queued();
                self.snapshot_tx.send_modify(|cur| {
                    cur.repeat = mode;
                });
                self.rebuild_local_queue_snapshot();
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn deactivate_soloist(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        *self.soloist_base_queue.lock() = Vec::new();
        *self.extended_connect_tail.lock() = Vec::new();
        self.clear_connect_meta();
        if self.soloist.status().is_active {
            let _ = self.soloist.send_command(SoloistCommand::Pause).await;
            self.soloist
                .send_command(SoloistCommand::Deactivate)
                .await?;
        }
        self.snapshot_tx.send_modify(|cur| {
            if matches!(cur.target, PlaybackTarget::Soloist) {
                cur.target = PlaybackTarget::None;
                cur.status = PlaybackStatus::Idle;
            }
        });
        Ok(())
    }

    pub async fn add_to_queue(&self, uri: &str) -> Result<(), PlaybackError> {
        self.add_to_queue_inner(uri, false).await
    }

    pub async fn add_autoplay_to_queue(&self, uri: &str) -> Result<(), PlaybackError> {
        self.add_to_queue_inner(uri, true).await
    }

    async fn add_to_queue_inner(&self, uri: &str, is_autoplay: bool) -> Result<(), PlaybackError> {
        if is_local_uri(uri) {
            if matches!(
                self.snapshot_tx.borrow().target,
                PlaybackTarget::RemoteConnect { .. }
            ) {
                return Err(PlaybackError::Unavailable(
                    "Local files cannot be queued on another Spotify device.".to_owned(),
                ));
            }
            self.queue_virtual_append(self.known_track(uri));
            return Ok(());
        }
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        let res = match self.resolve_route(Some(uri), false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    if is_autoplay {
                        return Err(PlaybackError::Unavailable(
                            "Soloist is not active; skipping autoplay queue write.".to_owned(),
                        ));
                    }
                    self.ensure_soloist_active().await?;
                }
                self.soloist
                    .send_command(SoloistCommand::AddToQueue(uri.to_owned()))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api
                    .remote_add_to_queue(device_id.as_deref(), uri)
                    .await?;
                Ok(())
            }
            RouteTarget::Local => Err(PlaybackError::Unavailable(
                "Cannot add this item to the Local Files queue.".to_owned(),
            )),
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        };
        if res.is_ok() && !is_autoplay {
            self.record_local_queued_uri(uri);
        }
        res
    }
}
