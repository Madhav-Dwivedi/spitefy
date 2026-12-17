use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use crossbeam_channel::Sender as CrossbeamSender;
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};
use spite_engine::types::PlaybackState;

#[derive(Clone, Debug)]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    SeekMs(u32),
    SeekRelativeMs { forward: bool, amount_ms: u32 },
}

enum SmtcUpdate {
    State {
        playing: bool,
        position_ms: u32,
        duration_ms: u32,
        title: String,
        artist: String,
        album: String,
        cover_url: String,
    },
    Stopped,
}

#[derive(Clone, PartialEq, Eq)]
struct LastMetadata {
    title: String,
    artist: String,
    album: String,
    cover_url: String,
    duration_ms: u32,
}

/// Bridge between Windows SMTC (`souvlaki`) and the UI/engine loop.
pub struct MediaController {
    tx: Option<Sender<SmtcUpdate>>,
    last_sent_playing: Option<bool>,
    last_sent_uri: String,
    last_sent_seek_pos: u32,
}

impl MediaController {
    pub fn start(
        hwnd: Option<*mut std::ffi::c_void>,
        cmd_tx: CrossbeamSender<MediaCommand>,
        repaint_ctx: egui::Context,
    ) -> Self {
        let (tx, rx) = channel::<SmtcUpdate>();
        let hwnd_addr = hwnd.map(|p| p as usize);
        let spawn = std::thread::Builder::new()
            .name("spite-smtc".to_owned())
            .spawn(move || {
                let config = PlatformConfig {
                    dbus_name: "spite-fy",
                    display_name: "spite-fy",
                    hwnd: hwnd_addr.map(|v| v as *mut std::ffi::c_void),
                };
                let mut controls = match MediaControls::new(config) {
                    Ok(c) => c,
                    Err(err) => {
                        log::warn!("SMTC initialization unavailable: {err:?}");
                        return;
                    }
                };
                if let Err(err) = controls.attach(move |ev| {
                    let mapped = match ev {
                        MediaControlEvent::Play => Some(MediaCommand::Play),
                        MediaControlEvent::Pause | MediaControlEvent::Stop => {
                            Some(MediaCommand::Pause)
                        }
                        MediaControlEvent::Toggle => Some(MediaCommand::Toggle),
                        MediaControlEvent::Next => Some(MediaCommand::Next),
                        MediaControlEvent::Previous => Some(MediaCommand::Previous),
                        MediaControlEvent::SetPosition(pos) => {
                            let ms = pos.0.as_millis().min(u32::MAX as u128) as u32;
                            Some(MediaCommand::SeekMs(ms))
                        }
                        MediaControlEvent::SeekBy(dir, amount) => {
                            let ms = amount.as_millis().min(u32::MAX as u128) as u32;
                            Some(MediaCommand::SeekRelativeMs {
                                forward: matches!(dir, SeekDirection::Forward),
                                amount_ms: ms,
                            })
                        }
                        _ => None,
                    };
                    if let Some(cmd) = mapped {
                        let _ = cmd_tx.send(cmd);
                        repaint_ctx.request_repaint();
                    }
                }) {
                    log::warn!("SMTC attach failed: {err:?}");
                    return;
                }

                let mut last_meta: Option<LastMetadata> = None;
                for msg in rx {
                    match msg {
                        SmtcUpdate::Stopped => {
                            last_meta = None;
                            let _ = controls.set_playback(MediaPlayback::Stopped);
                        }
                        SmtcUpdate::State {
                            playing,
                            position_ms,
                            duration_ms,
                            title,
                            artist,
                            album,
                            cover_url,
                        } => {
                            let next_meta = LastMetadata {
                                title,
                                artist,
                                album,
                                cover_url,
                                duration_ms,
                            };
                            if last_meta.as_ref() != Some(&next_meta) {
                                let cover = (!next_meta.cover_url.is_empty())
                                    .then_some(next_meta.cover_url.as_str());
                                let dur = (next_meta.duration_ms > 0).then(|| {
                                    Duration::from_millis(u64::from(next_meta.duration_ms))
                                });
                                if let Err(err) = controls.set_metadata(MediaMetadata {
                                    title: Some(&next_meta.title),
                                    album: Some(&next_meta.album),
                                    artist: Some(&next_meta.artist),
                                    cover_url: cover,
                                    duration: dur,
                                }) {
                                    log::debug!("SMTC set_metadata error: {err:?}");
                                }
                                last_meta = Some(next_meta);
                            }
                            let progress = Some(MediaPosition(Duration::from_millis(
                                u64::from(position_ms),
                            )));
                            let pb = if playing {
                                MediaPlayback::Playing { progress }
                            } else {
                                MediaPlayback::Paused { progress }
                            };
                            if let Err(err) = controls.set_playback(pb) {
                                log::debug!("SMTC set_playback error: {err:?}");
                            }
                        }
                    }
                }
            });

        Self {
            tx: spawn.ok().map(|_| tx),
            last_sent_playing: None,
            last_sent_uri: String::new(),
            last_sent_seek_pos: 0,
        }
    }

    pub fn sync_state(&mut self, state: &PlaybackState) {
        let Some(tx) = &self.tx else { return };
        let Some(track) = state.current_index.and_then(|idx| state.queue.get(idx)) else {
            if self.last_sent_playing.is_some() || !self.last_sent_uri.is_empty() {
                self.last_sent_playing = None;
                self.last_sent_uri.clear();
                let _ = tx.send(SmtcUpdate::Stopped);
            }
            return;
        };
        let duration_ms = if state.duration_ms > 0 {
            state.duration_ms
        } else {
            track.duration_ms
        };
        let track_changed = self.last_sent_uri != track.uri;
        let playing_changed = self.last_sent_playing != Some(state.playing);
        let jumped = state.position_ms.abs_diff(self.last_sent_seek_pos) > 1_500;
        if !track_changed && !playing_changed && !jumped {
            return;
        }
        self.last_sent_uri = track.uri.clone();
        self.last_sent_playing = Some(state.playing);
        self.last_sent_seek_pos = state.position_ms;

        let _ = tx.send(SmtcUpdate::State {
            playing: state.playing,
            position_ms: state.position_ms,
            duration_ms,
            title: track.name.clone(),
            artist: track.artist_names.join(", "),
            album: track.album_name.clone(),
            cover_url: track.cover_url.clone(),
        });
    }
}
