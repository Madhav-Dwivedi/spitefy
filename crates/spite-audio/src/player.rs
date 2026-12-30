use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::cpal::{self, ErrorKind};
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
use crate::metadata::{path_from_local_uri, read_replaygain_db};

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
        crossfade_ms: Option<u32>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    QueueNext {
        uri_or_path: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
    ClearQueuedNext,
    SetCrossfadeSecs(u8),
    Pause(oneshot::Sender<Result<(), String>>),
    Resume(oneshot::Sender<Result<(), String>>),
    Seek {
        position_ms: u32,
        reply: oneshot::Sender<Result<(), String>>,
    },
    SetVolume(u8),
    SetOutputDevice(Option<String>),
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

    pub fn clear_queued_next(&self) {
        let _ = self.cmd_tx.send(AudioCmd::ClearQueuedNext);
    }

    pub fn set_crossfade_secs(&self, secs: u8) {
        let _ = self.cmd_tx.send(AudioCmd::SetCrossfadeSecs(secs.min(12)));
    }

    pub fn subscribe(&self) -> watch::Receiver<LocalAudioState> {
        self.state_rx.clone()
    }

    pub fn state(&self) -> LocalAudioState {
        self.state_rx.borrow().clone()
    }

    pub async fn play(&self, uri_or_path: &str, volume: u8) -> Result<(), String> {
        self.play_with_crossfade(uri_or_path, volume, None).await
    }

    pub async fn play_with_crossfade(
        &self,
        uri_or_path: &str,
        volume: u8,
        crossfade_ms: Option<u32>,
    ) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(AudioCmd::Play {
                uri_or_path: uri_or_path.to_owned(),
                volume,
                crossfade_ms,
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

    /// Selects the output device by the name reported from `list_output_devices`
    /// (`None` for the system default). A loaded track moves over at its position.
    pub fn set_output_device(&self, name: Option<String>) -> Result<(), String> {
        self.cmd_tx
            .send(AudioCmd::SetOutputDevice(name))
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

type FileSource = DspSource<Decoder<BufReader<File>>>;

/// Opens and decodes a local file. `Decoder` needs the byte length from `File`
/// to seek backwards, so the file must not be wrapped in a plain `BufReader`.
fn open_source(path: &Path, dsp: &Arc<SharedDspParams>) -> Result<FileSource, String> {
    let file = File::open(path).map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let decoder =
        Decoder::try_from(file).map_err(|e| format!("failed to decode {}: {e}", path.display()))?;
    let track_gain_db = read_replaygain_db(path).unwrap_or(0.0);
    Ok(DspSource::new(decoder, Arc::clone(dsp), track_gain_db))
}

/// Opens the named output device, or the system default when it is unset or missing.
/// `lost` is raised when the stream dies, for example after headphones are unplugged.
fn open_sink(name: Option<&str>, lost: &Arc<AtomicBool>) -> Result<MixerDeviceSink, String> {
    lost.store(false, Ordering::Release);
    let flag = Arc::clone(lost);
    let on_error = move |err: cpal::Error| {
        log::warn!("local audio stream error: {err}");
        if matches!(
            err.kind(),
            ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated
        ) {
            flag.store(true, Ordering::Release);
        }
    };

    if let Some(name) = name {
        let found = cpal::default_host()
            .output_devices()
            .ok()
            .and_then(|mut devices| {
                devices.find(|d| d.description().is_ok_and(|desc| desc.name() == name))
            });
        match found.map(|device| {
            DeviceSinkBuilder::from_device(device).and_then(|b| {
                b.with_error_callback(on_error.clone())
                    .open_sink_or_fallback()
            })
        }) {
            Some(Ok(sink)) => return Ok(sink),
            Some(Err(err)) => {
                log::warn!("could not open audio device {name}: {err}; using default")
            }
            None => log::warn!("audio device {name} not found; using default"),
        }
    }

    DeviceSinkBuilder::from_default_device()
        .and_then(|b| b.with_error_callback(on_error).open_sink_or_fallback())
        .or_else(|_| DeviceSinkBuilder::open_default_sink())
        .map_err(|e| format!("could not open default audio device: {e}"))
}

/// Rebuilds the player for an already loaded track on `sink`, keeping its position.
/// Unseekable streams (e.g. raw ADTS `.aac`) log a warning and restart from 0 instead
/// of aborting playback to `Idle`.
fn reload_player(
    sink: &MixerDeviceSink,
    state: &LocalAudioState,
    volume: u8,
    dsp: &Arc<SharedDspParams>,
) -> Result<Player, String> {
    let path = state.path.as_deref().ok_or("no local track loaded")?;
    let source = open_source(path, dsp)?;
    let player = Player::connect_new(sink.mixer());
    player.set_volume(f32::from(volume) / 100.0);
    player.pause();
    player.append(source);
    if state.position_ms > 0
        && let Err(e) = player.try_seek(Duration::from_millis(u64::from(state.position_ms)))
    {
        log::warn!(
            "could not restore playback position {}ms for {} ({e:?}); restarting at 0ms",
            state.position_ms,
            path.display()
        );
    }
    if state.status == LocalPlaybackStatus::Playing {
        player.play();
    }
    Ok(player)
}

/// Promotes a pre-queued gapless track if `rodio` has already finished Track 1 (`p.len() <= 1`).
/// `rodio 0.23.0` wraps every appended source in its own `TrackPosition` starting at 0, so we
/// check `p.len() <= 1` *before* reading `p.get_pos()` and never carry a cumulative offset.
fn promote_gapless_if_ready(
    player: &Option<Player>,
    queued_next: &mut Option<PathBuf>,
    state: &mut LocalAudioState,
    state_tx: &watch::Sender<LocalAudioState>,
) -> bool {
    let Some(ref p) = *player else {
        return false;
    };
    if queued_next.is_some() && p.len() <= 1 && state.status == LocalPlaybackStatus::Playing {
        if let Some(next_path) = queued_next.take() {
            let raw_pos_ms = p.get_pos().as_millis().min(u128::from(u32::MAX)) as u32;
            state.generation = state.generation.saturating_add(1);
            state.path = Some(next_path);
            // Dying Track 1 may still be sitting in rodio's shared position until Track 2's
            // PeriodicAccess ticks; ignore implausibly high timestamps during that handoff.
            state.position_ms = if raw_pos_ms < 2_000 { raw_pos_ms } else { 0 };
            let _ = state_tx.send(state.clone());
            return true;
        }
    }
    false
}

fn audio_thread(
    cmd_rx: mpsc::Receiver<AudioCmd>,
    state_tx: watch::Sender<LocalAudioState>,
    dsp: Arc<SharedDspParams>,
) {
    let mut sink: Option<MixerDeviceSink> = None;
    let mut player: Option<Player> = None;
    let mut fading_out: Option<(Player, std::time::Instant, Duration, f32)> = None;
    let mut fading_in: Option<(std::time::Instant, Duration)> = None;
    let mut queued_next: Option<PathBuf> = None;
    let mut crossfade_secs: u8 = 0;
    let mut state = LocalAudioState::default();
    let mut volume: u8 = 85;
    let mut device: Option<String> = None;
    let device_lost = Arc::new(AtomicBool::new(false));

    loop {
        let timeout = if fading_out.is_some() || fading_in.is_some() {
            Duration::from_millis(40)
        } else if player.is_some() && state.status == LocalPlaybackStatus::Playing {
            Duration::from_millis(120)
        } else {
            Duration::from_secs(2)
        };

        let next_cmd = match cmd_rx.recv_timeout(timeout) {
            Ok(cmd) => Some(cmd),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        // Always detect gapless promotion BEFORE processing commands like Seek,
        // ClearQueuedNext, Pause, or device reopen so commands target the active track.
        let _ = promote_gapless_if_ready(&player, &mut queued_next, &mut state, &state_tx);

        let mut reopen = sink.is_some() && device_lost.load(Ordering::Acquire);
        if let Some(cmd) = next_cmd {
            match cmd {
                AudioCmd::Shutdown => break,
                AudioCmd::SetVolume(vol) => {
                    volume = vol.min(100);
                    let target_vol = f32::from(volume) / 100.0;
                    if let Some((ref old_p, started, dur, ref mut start_vol)) = fading_out {
                        *start_vol = start_vol.min(target_vol);
                        let frac = (started.elapsed().as_secs_f32() / dur.as_secs_f32().max(0.05))
                            .clamp(0.0, 1.0);
                        old_p.set_volume(*start_vol * (1.0 - frac));
                    }
                    if let Some(ref p) = player {
                        let applied = if let Some((started, dur)) = fading_in {
                            let frac = (started.elapsed().as_secs_f32()
                                / dur.as_secs_f32().max(0.05))
                            .clamp(0.0, 1.0);
                            target_vol * frac
                        } else {
                            target_vol
                        };
                        p.set_volume(applied);
                    }
                }
                AudioCmd::SetOutputDevice(name) => {
                    if device != name {
                        device = name;
                        reopen = sink.is_some();
                    }
                }
                AudioCmd::SetCrossfadeSecs(secs) => {
                    crossfade_secs = secs.min(12);
                }
                AudioCmd::ClearQueuedNext => {
                    if queued_next.take().is_some()
                        && let Some(ref current_p) = player
                        && current_p.len() > 1
                        && let Some(old) = player.take()
                    {
                        state.position_ms =
                            old.get_pos().as_millis().min(u128::from(u32::MAX)) as u32;
                        old.stop();
                        if let Some(ref active_sink) = sink
                            && state.path.is_some()
                            && state.status != LocalPlaybackStatus::Idle
                        {
                            match reload_player(active_sink, &state, volume, &dsp) {
                                Ok(reloaded) => player = Some(reloaded),
                                Err(err) => {
                                    log::warn!("failed to evict gapless queued track: {err}");
                                    state.status = LocalPlaybackStatus::Idle;
                                    state.path = None;
                                    state.position_ms = 0;
                                    let _ = state_tx.send(state.clone());
                                }
                            }
                        }
                    }
                }
                AudioCmd::Stop => {
                    if let Some(p) = player.take() {
                        p.stop();
                    }
                    if let Some((old, _, _, _)) = fading_out.take() {
                        old.stop();
                    }
                    fading_in = None;
                    queued_next = None;
                    state.status = LocalPlaybackStatus::Idle;
                    state.position_ms = 0;
                    state.path = None;
                    let _ = state_tx.send(state.clone());
                }
                AudioCmd::Pause(reply) => {
                    if let Some((old_fade, _, _, _)) = fading_out.take() {
                        old_fade.stop();
                    }
                    fading_in = None;
                    if let Some(ref p) = player {
                        p.pause();
                        p.set_volume(f32::from(volume) / 100.0);
                        state.status = LocalPlaybackStatus::Paused;
                        state.position_ms =
                            p.get_pos().as_millis().min(u128::from(u32::MAX)) as u32;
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
                        if queued_next.is_some() {
                            return Ok(());
                        }
                        let path = path_from_local_uri(&uri_or_path)
                            .ok_or_else(|| format!("invalid local audio URI: {uri_or_path}"))?;
                        if !path.is_file() {
                            return Err(format!("local file not found: {}", path.display()));
                        }
                        let source = open_source(&path, &dsp)?;
                        active_player.append(source);
                        queued_next = Some(path);
                        Ok(())
                    })();
                    let _ = reply.send(res);
                }
                AudioCmd::Play {
                    uri_or_path,
                    volume: play_vol,
                    crossfade_ms,
                    reply,
                } => {
                    let res = (|| -> Result<(), String> {
                        // Validate, open sink, and decode the target BEFORE tearing down
                        // any currently playing track or active crossfade handle.
                        let path = path_from_local_uri(&uri_or_path)
                            .ok_or_else(|| format!("invalid local audio URI: {uri_or_path}"))?;
                        if !path.is_file() {
                            return Err(format!("local file not found: {}", path.display()));
                        }
                        if reopen {
                            // Need a fresh sink before connecting the new player.
                            if let Some((old_fade, _, _, _)) = fading_out.take() {
                                old_fade.stop();
                            }
                            fading_in = None;
                            if let Some(old) = player.take() {
                                old.stop();
                            }
                            sink = None;
                            reopen = false;
                        }
                        if sink.is_none() {
                            sink = Some(open_sink(device.as_deref(), &device_lost)?);
                        }
                        let source = open_source(&path, &dsp)?;

                        volume = play_vol.min(100);
                        let effective_xfade_ms = crossfade_ms
                            .unwrap_or_else(|| u32::from(crossfade_secs).saturating_mul(1_000))
                            .min(12_000);
                        let xfade_dur = Duration::from_millis(u64::from(effective_xfade_ms));

                        if let Some((old_fade, _, _, _)) = fading_out.take() {
                            old_fade.stop();
                        }
                        fading_in = None;
                        queued_next = None;

                        let prev_playing = state.status == LocalPlaybackStatus::Playing;
                        if let Some(old) = player.take() {
                            if effective_xfade_ms > 0 && prev_playing {
                                let start_vol = old.volume().clamp(0.0, 1.0);
                                fading_out =
                                    Some((old, std::time::Instant::now(), xfade_dur, start_vol));
                            } else {
                                old.stop();
                            }
                        }

                        let new_player = Player::connect_new(
                            sink.as_ref().expect("sink initialized above").mixer(),
                        );
                        if fading_out.is_some() && effective_xfade_ms > 0 {
                            new_player.set_volume(0.0);
                            fading_in = Some((std::time::Instant::now(), xfade_dur));
                        } else {
                            new_player.set_volume(f32::from(volume) / 100.0);
                        }
                        new_player.append(source);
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

        // The device was changed in Settings or disappeared: move playback over.
        if reopen {
            if let Some((old_fade, _, _, _)) = fading_out.take() {
                old_fade.stop();
            }
            fading_in = None;
            queued_next = None;
            if let Some(old) = player.take() {
                if state.status != LocalPlaybackStatus::Idle && !device_lost.load(Ordering::Acquire)
                {
                    state.position_ms = old.get_pos().as_millis().min(u128::from(u32::MAX)) as u32;
                }
                old.stop();
            }
            sink = None;
            if state.path.is_some() && state.status != LocalPlaybackStatus::Idle {
                let moved = open_sink(device.as_deref(), &device_lost).and_then(|opened| {
                    let next = reload_player(&opened, &state, volume, &dsp)?;
                    sink = Some(opened);
                    Ok(next)
                });
                match moved {
                    Ok(next) => player = Some(next),
                    Err(err) => {
                        log::warn!("local playback stopped after an audio device change: {err}");
                        state.status = LocalPlaybackStatus::Idle;
                        state.path = None;
                        state.position_ms = 0;
                    }
                }
                let _ = state_tx.send(state.clone());
            }
        }

        // Step crossfade ramps if active.
        if let Some((ref old_p, started, dur, start_vol)) = fading_out {
            let frac =
                (started.elapsed().as_secs_f32() / dur.as_secs_f32().max(0.05)).clamp(0.0, 1.0);
            if frac >= 1.0 || old_p.empty() {
                if let Some((done_p, _, _, _)) = fading_out.take() {
                    done_p.stop();
                }
            } else {
                old_p.set_volume(start_vol * (1.0 - frac));
            }
        }
        if let Some((started, dur)) = fading_in {
            let frac =
                (started.elapsed().as_secs_f32() / dur.as_secs_f32().max(0.05)).clamp(0.0, 1.0);
            let target_vol = f32::from(volume) / 100.0;
            if let Some(ref p) = player {
                p.set_volume(target_vol * frac);
            }
            if frac >= 1.0 {
                fading_in = None;
            }
        }

        // Poll progress, gapless promotion & completion while a local track is loaded.
        if !promote_gapless_if_ready(&player, &mut queued_next, &mut state, &state_tx)
            && let Some(ref p) = player
        {
            let pos_ms = p.get_pos().as_millis().min(u128::from(u32::MAX)) as u32;
            if p.empty() && state.status == LocalPlaybackStatus::Playing {
                state.status = LocalPlaybackStatus::Idle;
                state.position_ms = pos_ms;
                state.finished_generation = state.generation;
                player = None;
                queued_next = None;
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
    use rodio::Source;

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
    fn write_wav(path: &Path, seconds: u32) {
        let rate: u32 = 8_000;
        let data_len = rate * seconds * 2;
        let mut buf = Vec::with_capacity(44 + data_len as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_len).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16_u32.to_le_bytes());
        buf.extend_from_slice(&1_u16.to_le_bytes());
        buf.extend_from_slice(&1_u16.to_le_bytes());
        buf.extend_from_slice(&rate.to_le_bytes());
        buf.extend_from_slice(&(rate * 2).to_le_bytes());
        buf.extend_from_slice(&2_u16.to_le_bytes());
        buf.extend_from_slice(&16_u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_len.to_le_bytes());
        for n in 0..rate * seconds {
            // The sample value encodes the second it belongs to.
            buf.extend_from_slice(&((n / rate + 1) as i16 * 1_000).to_le_bytes());
        }
        std::fs::write(path, buf).unwrap();
    }

    #[test]
    fn local_files_can_seek_backwards() {
        let path = std::env::temp_dir().join(format!("spite_seek_{}.wav", std::process::id()));
        write_wav(&path, 6);
        let mut source = open_source(&path, &Arc::new(SharedDspParams::default())).unwrap();
        let second_of = |sample: f32| (sample * 32_768.0 / 1_000.0).round() as i32;

        source.try_seek(Duration::from_millis(4_500)).unwrap();
        assert_eq!(second_of(source.next().unwrap()), 5);
        source.try_seek(Duration::from_millis(1_500)).unwrap();
        assert_eq!(second_of(source.next().unwrap()), 2);

        let _ = std::fs::remove_file(&path);
    }
}
