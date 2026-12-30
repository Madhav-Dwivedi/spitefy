//! Plays the editable Up Next queue when a Soloist track ends on its own.
//!
//! Soloist advances by itself at the end of a track, so spitefy has to act shortly before
//! that point: Spotify tracks are placed in Soloist's own queue, local files take over.

use std::time::{Duration, Instant};

use spite_soloist::{RepeatMode, SoloistCommand, SoloistEvent};

use super::{PlaybackController, PlaybackError, is_local_uri};
use crate::model::{PlaybackStatus, PlaybackTarget, TrackRef};

/// Lead time for placing a Spotify track in Soloist's queue.
const QUEUE_LEAD_MS: u32 = 6_000;
/// Lead time for a hard switch, just before Soloist would start its own next track.
const SWITCH_LEAD_MS: u32 = 600;
/// Soloist events this soon after a local start belong to the pause that came with it.
const TAKEOVER_GRACE: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handoff {
    Wait,
    /// Add to Soloist's queue: gapless, and the album or playlist continues afterwards.
    QueueOnSoloist,
    /// Soloist's queue already holds other tracks, so start this one directly.
    PlayOnSoloist,
    PlayLocal,
    /// Up Next is empty, but this track interrupted a local list.
    ContinueLocalList,
}

/// Decides what to do `remaining_ms` before the end of a Soloist track. `head_uri` is the
/// first Up Next item, or `None` when only an interrupted local list is waiting.
fn plan_handoff(head_uri: Option<&str>, remaining_ms: u32, soloist_queue_busy: bool) -> Handoff {
    let (lead, action) = match head_uri {
        None => (SWITCH_LEAD_MS, Handoff::ContinueLocalList),
        Some(uri) if is_local_uri(uri) => (SWITCH_LEAD_MS, Handoff::PlayLocal),
        Some(_) if soloist_queue_busy => (SWITCH_LEAD_MS, Handoff::PlayOnSoloist),
        Some(_) => (QUEUE_LEAD_MS, Handoff::QueueOnSoloist),
    };
    if remaining_ms <= lead {
        action
    } else {
        Handoff::Wait
    }
}

impl PlaybackController {
    /// True while the current Soloist track must be watched for its end.
    pub fn has_pending_handoff(&self) -> bool {
        let watching = {
            let snap = self.snapshot_tx.borrow();
            matches!(snap.target, PlaybackTarget::Soloist)
                && snap.status == PlaybackStatus::Playing
                && snap.repeat != RepeatMode::Track
        };
        watching && (!self.virtual_queue.lock().items().is_empty() || self.is_inside_local_list())
    }

    /// True while Soloist plays a Spotify track that sits between entries of `local_queue`.
    pub(super) fn is_inside_local_list(&self) -> bool {
        let bridge = self.local_list_bridge.lock().clone();
        bridge.is_some()
            && self
                .snapshot_tx
                .borrow()
                .current_track
                .as_ref()
                .map(|t| &t.uri)
                == bridge.as_ref()
            && !self.local_queue.lock().0.is_empty()
    }

    /// Keeps the interrupted local list waiting behind one more Spotify track.
    pub(super) fn extend_local_list_bridge(&self, uri: &str) {
        if self.is_inside_local_list() {
            *self.local_list_bridge.lock() = Some(uri.to_owned());
        }
    }

    fn planned_handoff(&self) -> Handoff {
        if !self.has_pending_handoff() {
            return Handoff::Wait;
        }
        let snap = self.snapshot_tx.borrow().clone();
        let duration = snap.current_track.as_ref().map_or(0, |t| t.duration_ms);
        if duration == 0 {
            return Handoff::Wait;
        }
        let remaining = duration.saturating_sub(snap.position.projected_clamped(true, duration));
        if remaining > QUEUE_LEAD_MS {
            // New track, or the user seeked back.
            *self.handed_to_soloist.lock() = false;
            return Handoff::Wait;
        }
        if *self.handed_to_soloist.lock() {
            return Handoff::Wait;
        }
        let head = self.virtual_queue.lock().items().into_iter().next();
        let busy = {
            let queue = self.queue_tx.borrow();
            !queue.autoplay_uris.is_empty() || !queue.local_queued_uris.is_empty()
        };
        plan_handoff(head.as_ref().map(|t| t.uri.as_str()), remaining, busy)
    }

    /// Called a few times per second; hands the next Up Next item over when it is due.
    pub async fn advance_up_next(&self) {
        if self.planned_handoff() == Handoff::Wait {
            return;
        }
        let _cmd = self.cmd_lock.lock().await;
        // Check again: a command may have changed the track while this waited.
        let action = self.planned_handoff();
        let result = match action {
            Handoff::Wait => return,
            Handoff::ContinueLocalList => self.continue_local_list().await,
            Handoff::PlayLocal | Handoff::QueueOnSoloist | Handoff::PlayOnSoloist => {
                let Some(next) = self.virtual_queue.lock().pop_next() else {
                    return;
                };
                if action == Handoff::PlayLocal {
                    self.switch_soloist_to_local(next).await
                } else {
                    self.hand_to_soloist(next, action == Handoff::QueueOnSoloist)
                        .await
                }
            }
        };
        if let Err(err) = result {
            log::warn!("could not play the next Up Next item: {err}");
        }
        if !self.is_local_session() {
            self.rebuild_upcoming_queue();
        }
    }

    async fn hand_to_soloist(&self, track: TrackRef, via_queue: bool) -> Result<(), PlaybackError> {
        let command = if via_queue {
            SoloistCommand::AddToQueue(track.uri.clone())
        } else {
            SoloistCommand::PlayUri(track.uri.clone())
        };
        *self.handed_to_soloist.lock() = true;
        if let Err(err) = self.soloist.send_command(command).await {
            *self.handed_to_soloist.lock() = false;
            self.virtual_queue.lock().play_next(track);
            return Err(err.into());
        }
        if via_queue {
            // Keep `local_list_bridge` on the currently playing track until Soloist switches.
            if self.is_inside_local_list() {
                *self.pending_local_list_bridge.lock() = Some(track.uri);
            }
        } else {
            self.extend_local_list_bridge(&track.uri);
        }
        Ok(())
    }

    /// Pauses Soloist and plays one queued local file; Soloist continues afterwards.
    pub(super) async fn switch_soloist_to_local(
        &self,
        track: TrackRef,
    ) -> Result<(), PlaybackError> {
        let inside_local_list = self.is_inside_local_list();
        // Open the file first, so a missing file does not interrupt the music.
        self.start_local_track_unlocked(track).await?;
        *self.handed_to_soloist.lock() = false;
        if !inside_local_list {
            *self.local_queue.lock() = (Vec::new(), 0);
            *self.resume_soloist_after_local.lock() = true;
        }
        self.pause_soloist_for_local().await;
        self.rebuild_local_queue_snapshot();
        Ok(())
    }

    /// Goes on with the local list after the Spotify track that interrupted it.
    pub(super) async fn continue_local_list(&self) -> Result<(), PlaybackError> {
        *self.local_list_bridge.lock() = None;
        self.step_local_unlocked(true, false).await?;
        // A consecutive Spotify entry has already sent PlayUri to Soloist.
        if self.left_soloist_after_step() {
            self.pause_soloist_for_local().await;
        }
        Ok(())
    }

    pub(super) fn left_soloist_after_step(&self) -> bool {
        self.local_list_bridge.lock().is_none()
    }

    async fn pause_soloist_for_local(&self) {
        if self.soloist.status().is_active {
            let _ = self.soloist.send_command(SoloistCommand::Pause).await;
        }
    }

    /// Up Next ran out of local files: move Soloist on to the next track of its context.
    pub(super) async fn continue_soloist_after_local(&self) -> Result<(), PlaybackError> {
        self.set_optimistic_soloist_target();
        *self.last_local_play_at.lock() = Some(Instant::now());
        self.ensure_soloist_active().await?;
        self.soloist.send_command(SoloistCommand::Next).await?;
        self.soloist.send_command(SoloistCommand::Play).await?;
        self.rebuild_upcoming_queue();
        Ok(())
    }

    /// Whether `event` means someone started Spotify on this computer (for example from a
    /// phone) while a local file is playing.
    pub fn is_soloist_takeover(&self, event: &SoloistEvent) -> bool {
        if !self.is_local_session()
            || self
                .local_started_at
                .lock()
                .is_some_and(|at| at.elapsed() < TAKEOVER_GRACE)
        {
            return false;
        }
        let is_playing = |raw: &str| PlaybackStatus::from_soloist(raw) == PlaybackStatus::Playing;
        match event {
            SoloistEvent::PlaybackState(snap) => snap.is_active && is_playing(&snap.status),
            SoloistEvent::PlaybackChanged { status } => {
                self.soloist.status().is_active && is_playing(status)
            }
            _ => false,
        }
    }

    pub async fn yield_local_to_soloist(&self) {
        let _cmd = self.cmd_lock.lock().await;
        self.stop_local_if_active().await;
        self.set_optimistic_soloist_target();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_timing_depends_on_source_and_soloist_queue() {
        let spotify = Some("spotify:track:a");
        let local = Some("local:file:C:/Music/a.flac");
        assert_eq!(plan_handoff(spotify, 30_000, false), Handoff::Wait);
        assert_eq!(plan_handoff(spotify, 5_000, false), Handoff::QueueOnSoloist);
        assert_eq!(plan_handoff(spotify, 5_000, true), Handoff::Wait);
        assert_eq!(plan_handoff(spotify, 400, true), Handoff::PlayOnSoloist);
        assert_eq!(plan_handoff(local, 5_000, false), Handoff::Wait);
        assert_eq!(plan_handoff(local, 400, false), Handoff::PlayLocal);
        assert_eq!(plan_handoff(None, 5_000, false), Handoff::Wait);
        assert_eq!(plan_handoff(None, 400, false), Handoff::ContinueLocalList);
    }
}
