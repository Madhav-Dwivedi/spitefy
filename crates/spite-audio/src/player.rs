use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player};
use thiserror::Error;
use tokio::sync::{oneshot, watch};

/// Returns friendly names of active OS audio output devices (WASAPI on Windows).
pub fn list_output_devices() -> Vec<String> {
    let host = rodio::cpal::default_host();
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    let mut names: Vec<String> = devices
        .filter_map(|d| d.description().ok().map(|desc| desc.name().to_owned()))
        .collect();
    names.sort();
    names.dedup();
    names
}

use crate::dsp::{DspSource, EqConfig, SharedDspParams};
use crate::metadata::path_from_local_uri;

#[derive(Debug, Error)]
pub enum LocalAudioError {
    #[error("audio device unavailable: {0}")]
    Device(String),
    #[error("failed to open or decode local audio file: {0}")]
    Decode(String),
    #[error("local audio thread stopped")]
    Stopped,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LocalPlaybackStatus {
    #[default]
    Idle,
    Playing,
    Paused,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalAudioState {
    pub status: LocalPlaybackStatus,
    pub path: Option<PathBuf>,
    pub position_ms: u32,
    pub generation: u64,
    pub finished_generation: u64,
}

enum AudioCmd {
    Play {
        uri_or_path: String,
        volume: u8,
        reply: oneshot::Sender<Result<(), String>>,
    },
    QueueNext {
        uri_or_path: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Pause(oneshot::Sender<Result<(), String>>),
    Resume(oneshot::Sender<Result<(), String>>),
    Seek {
        position_ms: u32,
        reply: oneshot::Sender<Result<(), String>>,
    },
    SetVolume(u8),
    Stop,
    Shutdown,
}

/// Thread-safe `rodio` local playback engine running on a dedicated OS audio thread.
/// Audio hardware is opened lazily on first `play()` call so construction is safe in tests.
pub struct LocalAudioEngine {
    cmd_tx: Sender<AudioCmd>,
    state_rx: watch::Receiver<LocalAudioState>,
    dsp: Arc<SharedDspParams>,
}

impl Default for LocalAudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalAudioEngine {
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (state_tx, state_rx) = watch::channel(LocalAudioState::default());
        let dsp = Arc::new(SharedDspParams::default());
        let dsp_thread = Arc::clone(&dsp);

        let _ = std::thread::Builder::new()
            .name("spite-audio".to_owned())
            .spawn(move || audio_thread(cmd_rx, state_tx, dsp_thread));

        Self {
            cmd_tx,
            state_rx,
            dsp,
        }
    }

    pub fn set_eq_config(&self, cfg: EqConfig) {
        self.dsp.update(cfg);
    }

    pub fn eq_config(&self) -> EqConfig {
        self.dsp.snapshot().1
    }

    pub async fn queue_next_gapless(&self, uri_or_path: &str) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(AudioCmd::QueueNext {
                uri_or_path: uri_or_path.to_owned(),
                reply: tx,
            })
            .map_err(|_| "local audio worker stopped".to_owned())?;
        rx.await
            .map_err(|_| "local audio reply dropped".to_owned())?
    }

    pub fn subscribe(&self) -> watch::Receiver<LocalAudioState> {
        self.state_rx.clone()
    }

    pub fn state(&self) -> LocalAudioState {
        self.state_rx.borrow().clone()
    }

    pub async fn play(&self, uri_or_path: &str, volume: u8) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(AudioCmd::Play {
                uri_or_path: uri_or_path.to_owned(),
                volume,
                reply: tx,
            })
            .map_err(|_| "local audio worker stopped".to_owned())?;
        rx.await
            .map_err(|_| "local audio reply dropped".to_owned())?
    }

    pub async fn pause(&self) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(AudioCmd::Pause(tx))
            .map_err(|_| "local audio worker stopped".to_owned())?;
        rx.await
            .map_err(|_| "local audio reply dropped".to_owned())?
    }

    pub async fn resume(&self) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(AudioCmd::Resume(tx))
            .map_err(|_| "local audio worker stopped".to_owned())?;
        rx.await
            .map_err(|_| "local audio reply dropped".to_owned())?
    }

    pub async fn seek(&self, position_ms: u32) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(AudioCmd::Seek {
                position_ms,
                reply: tx,
            })
            .map_err(|_| "local audio worker stopped".to_owned())?;
        rx.await
            .map_err(|_| "local audio reply dropped".to_owned())?
    }

    pub fn set_volume(&self, volume: u8) -> Result<(), String> {
        self.cmd_tx
            .send(AudioCmd::SetVolume(volume))
            .map_err(|_| "local audio worker stopped".to_owned())
    }

    pub fn stop(&self) -> Result<(), String> {
        self.cmd_tx
            .send(AudioCmd::Stop)
            .map_err(|_| "local audio worker stopped".to_owned())
    }
}

impl Drop for LocalAudioEngine {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(AudioCmd::Shutdown);
    }
}

fn audio_thread(
    cmd_rx: mpsc::Receiver<AudioCmd>,
    state_tx: watch::Sender<LocalAudioState>,
    dsp: Arc<SharedDspParams>,
) {
    let mut sink: Option<MixerDeviceSink> = None;
    let mut player: Option<Player> = None;
    let mut state = LocalAudioState::default();

    loop {
        let timeout = if player.is_some() && state.status == LocalPlaybackStatus::Playing {
            Duration::from_millis(200)
        } else {
            Duration::from_secs(2)
        };

        let next_cmd = match cmd_rx.recv_timeout(timeout) {
            Ok(cmd) => Some(cmd),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        if let Some(cmd) = next_cmd {
            match cmd {
                AudioCmd::Shutdown => break,
                AudioCmd::SetVolume(vol) => {
                    let volume = vol.min(100);
                    if let Some(ref p) = player {
                        p.set_volume(f32::from(volume) / 100.0);
                    }
                }
                AudioCmd::Stop => {
                    if let Some(p) = player.take() {
                        p.stop();
                    }
                    state.status = LocalPlaybackStatus::Idle;
                    state.position_ms = 0;
                    state.path = None;
                    let _ = state_tx.send(state.clone());
                }
                AudioCmd::Pause(reply) => {
                    if let Some(ref p) = player {
                        p.pause();
                        state.status = LocalPlaybackStatus::Paused;
                        state.position_ms = p.get_pos().as_millis().min(u128::from(u32::MAX)) as u32;
                        let _ = state_tx.send(state.clone());
                    }
                    let _ = reply.send(Ok(()));
                }
                AudioCmd::Resume(reply) => {
                    if let Some(ref p) = player {
                        p.play();
                        state.status = LocalPlaybackStatus::Playing;
                        let _ = state_tx.send(state.clone());
                        let _ = reply.send(Ok(()));
                    } else {
                        let _ = reply.send(Err("no local track loaded".to_owned()));
                    }
                }
                AudioCmd::Seek { position_ms, reply } => {
                    if let Some(ref p) = player {
                        let res = p
                            .try_seek(Duration::from_millis(u64::from(position_ms)))
                            .map_err(|e| format!("seek unsupported for this file: {e:?}"));
                        if res.is_ok() {
                            state.position_ms = position_ms;
                            let _ = state_tx.send(state.clone());
                        }
                        let _ = reply.send(res);
                    } else {
                        let _ = reply.send(Err("no local track loaded".to_owned()));
                    }
                }
                AudioCmd::QueueNext { uri_or_path, reply } => {
                    let res = (|| -> Result<(), String> {
                        let Some(ref active_player) = player else {
                            return Err("no active local player for gapless queue".to_owned());
                        };
                        let path = path_from_local_uri(&uri_or_path)
                            .ok_or_else(|| format!("invalid local audio URI: {uri_or_path}"))?;
                        let file = File::open(&path)
                            .map_err(|e| format!("failed to open {}: {e}", path.display()))?;
                        let source = Decoder::try_from(BufReader::new(file))
                            .map_err(|e| format!("failed to decode {}: {e}", path.display()))?;
                        active_player.append(DspSource::new(source, Arc::clone(&dsp)));
                        Ok(())
                    })();
                    let _ = reply.send(res);
                }
                AudioCmd::Play {
                    uri_or_path,
                    volume: play_vol,
                    reply,
                } => {
                    let volume = play_vol.min(100);
                    if let Some(old) = player.take() {
                        old.stop();
                    }
                    let res = (|| -> Result<(), String> {
                        let path = path_from_local_uri(&uri_or_path)
                            .ok_or_else(|| format!("invalid local audio URI: {uri_or_path}"))?;
                        if !path.is_file() {
                            return Err(format!("local file not found: {}", path.display()));
                        }
                        if sink.is_none() {
                            let opened = DeviceSinkBuilder::open_default_sink()
                                .map_err(|e| format!("could not open default audio device: {e}"))?;
                            sink = Some(opened);
                        }
                        let file = File::open(&path)
                            .map_err(|e| format!("failed to open {}: {e}", path.display()))?;
                        let source = Decoder::try_from(BufReader::new(file))
                            .map_err(|e| format!("failed to decode {}: {e}", path.display()))?;
                        let processed = DspSource::new(source, Arc::clone(&dsp));
                        let new_player = Player::connect_new(
                            sink.as_ref()
                                .expect("sink initialized above")
                                .mixer(),
                        );
                        new_player.set_volume(f32::from(volume) / 100.0);
                        new_player.append(processed);
                        new_player.play();

                        state.generation = state.generation.saturating_add(1);
                        state.status = LocalPlaybackStatus::Playing;
                        state.path = Some(path);
                        state.position_ms = 0;
                        player = Some(new_player);
                        let _ = state_tx.send(state.clone());
                        Ok(())
                    })();
                    let _ = reply.send(res);
                }
            }
        }

        // Poll progress & completion while a local track is loaded.
        if let Some(ref p) = player {
            let pos_ms = p.get_pos().as_millis().min(u128::from(u32::MAX)) as u32;
            if p.empty() && state.status == LocalPlaybackStatus::Playing {
                state.status = LocalPlaybackStatus::Idle;
                state.position_ms = pos_ms;
                state.finished_generation = state.generation;
                player = None;
                let _ = state_tx.send(state.clone());
            } else if state.status == LocalPlaybackStatus::Playing
                && pos_ms.abs_diff(state.position_ms) >= 150
            {
                state.position_ms = pos_ms;
                let _ = state_tx.send(state.clone());
            }
        }
    }

    if let Some(p) = player.take() {
        p.stop();
    }
    drop(sink);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn engine_starts_idle_and_rejects_invalid_commands_without_stopping_worker() {
        let engine = LocalAudioEngine::new();
        let initial = engine.state();
        assert_eq!(initial.status, LocalPlaybackStatus::Idle);
        assert!(initial.path.is_none());
        assert_eq!(initial.position_ms, 0);

        assert!(engine.resume().await.is_err());
        assert!(engine.seek(1_000).await.is_err());
        assert!(engine.play("spotify:track:abc", 50).await.is_err());
        assert!(
            engine
                .play(r"C:\definitely\missing\spitefy_test_audio.wav", 50)
                .await
                .is_err()
        );

        assert!(engine.set_volume(75).is_ok());
        assert!(engine.stop().is_ok());
        assert!(engine.pause().await.is_ok());
        assert_eq!(engine.state().status, LocalPlaybackStatus::Idle);
    }
}
