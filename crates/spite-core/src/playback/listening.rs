//! Track audible wall time independently of media position and seeks.
use super::{PlaybackController, TrackRef};
use crate::PlaybackStatus;
use std::time::{Duration, Instant};

pub(super) struct Listen {
    id: i64,
    uri: String,
    elapsed: Duration,
    last: Option<Instant>,
    written: u64,
}

impl Listen {
    fn sample(&mut self, now: Instant, playing: bool) -> u64 {
        if let Some(previous) = self.last {
            self.elapsed += now.saturating_duration_since(previous);
        }
        self.last = playing.then_some(now);
        self.elapsed.as_millis() as u64
    }
}

impl PlaybackController {
    pub(super) fn begin_listen(&self, track: &TrackRef, context: Option<&str>, playing: bool) {
        let mut active = self.listen.lock();
        let now = Instant::now();
        if let Some(mut prev) = active.take() {
            let ms = prev.sample(now, false);
            if let Err(e) = self.store.update_listened_ms(prev.id, ms) {
                log::warn!("Saving listening time failed: {e}");
            }
        }
        let Ok(json) = serde_json::to_string(track) else {
            return;
        };
        match self.store.begin_listen(&track.uri, &json, context) {
            Ok(id) => {
                *active = Some(Listen {
                    id,
                    uri: track.uri.clone(),
                    last: playing.then_some(now),
                    elapsed: Duration::ZERO,
                    written: 0,
                })
            }
            Err(e) => log::warn!("Saving play history failed: {e}"),
        }
    }

    pub(crate) fn checkpoint_listen(&self, flush: bool) {
        let mut active = self.listen.lock();
        let Some(listen) = active.as_mut() else {
            return;
        };
        let snap = self.snapshot_tx.borrow();
        let playing = snap.status == PlaybackStatus::Playing
            && snap
                .current_track
                .as_ref()
                .is_some_and(|t| t.uri == listen.uri);
        drop(snap);
        let ms = listen.sample(Instant::now(), playing);
        if ms != listen.written && (flush || !playing || ms.saturating_sub(listen.written) >= 5000)
        {
            match self.store.update_listened_ms(listen.id, ms) {
                Ok(()) => listen.written = ms,
                Err(e) => log::warn!("Saving listening time failed: {e}"),
            }
        }
    }
}

#[test]
fn counts_playing_intervals_only_without_using_seek_positions() {
    let t = Instant::now();
    let mut listen = Listen {
        id: 1,
        uri: String::new(),
        elapsed: Duration::ZERO,
        last: Some(t),
        written: 0,
    };
    assert_eq!(listen.sample(t + Duration::from_secs(2), false), 2000);
    assert_eq!(listen.sample(t + Duration::from_secs(90), true), 2000);
    assert_eq!(listen.sample(t + Duration::from_secs(93), true), 5000);
}
