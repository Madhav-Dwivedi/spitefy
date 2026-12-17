//! On-demand WASAPI loopback capture feeding the 24-band spectrum analyzer
//! while Spotify Soloist audio is playing (MIT).

use std::sync::mpsc::{self, Sender};

#[cfg(windows)]
use cpal::traits::{DeviceTrait, StreamTrait};
#[cfg(windows)]
use cpal::{SampleFormat, Stream, StreamConfig};

#[cfg(windows)]
use crate::audio_devices::find_cpal_output_device;
use crate::spectrum;

enum LoopbackCmd {
    SetActive(bool),
    SetOutputDevice(Option<String>),
    Shutdown,
}

/// Manages an on-demand system audio loopback stream for live visualization.
pub struct LoopbackTap {
    tx: Sender<LoopbackCmd>,
}

impl LoopbackTap {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel();
        if let Err(err) = std::thread::Builder::new()
            .name("spite-loopback".to_owned())
            .spawn(move || worker_loop(rx))
        {
            log::warn!("failed to spawn loopback worker: {err}");
        }
        Self { tx }
    }

    pub fn set_active(&self, active: bool) {
        let _ = self.tx.send(LoopbackCmd::SetActive(active));
    }

    pub fn set_output_device(&self, name: Option<String>) {
        let _ = self.tx.send(LoopbackCmd::SetOutputDevice(name));
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(LoopbackCmd::Shutdown);
    }
}

/// Converts multi-channel interleaved samples into interleaved stereo `[L, R, ...]`.
pub fn frames_to_stereo_f32(input: &[f32], channels: usize, out: &mut Vec<f32>) {
    out.clear();
    if channels == 0 || input.is_empty() {
        return;
    }
    if channels == 2 {
        out.extend_from_slice(input);
        return;
    }
    if channels == 1 {
        out.reserve(input.len() * 2);
        for &s in input {
            out.push(s);
            out.push(s);
        }
        return;
    }
    let frames = input.len() / channels;
    out.reserve(frames * 2);
    for frame in input.chunks_exact(channels) {
        out.push(frame[0]);
        out.push(frame[1]);
    }
}

#[cfg(windows)]
fn worker_loop(rx: mpsc::Receiver<LoopbackCmd>) {
    let mut stream: Option<Stream> = None;
    let mut want_active = false;
    let mut preferred_device: Option<String> = None;

    for cmd in rx {
        match cmd {
            LoopbackCmd::SetActive(active) => {
                if active == want_active {
                    continue;
                }
                want_active = active;
                if active {
                    if stream.is_none() {
                        stream = start_loopback(preferred_device.as_deref());
                    }
                } else {
                    stream = None;
                }
            }
            LoopbackCmd::SetOutputDevice(name) => {
                preferred_device = name.filter(|s| !s.trim().is_empty());
                if want_active {
                    drop(stream.take());
                    stream = start_loopback(preferred_device.as_deref());
                }
            }
            LoopbackCmd::Shutdown => {
                drop(stream.take());
                break;
            }
        }
    }
}

#[cfg(windows)]
fn start_loopback(preferred_device: Option<&str>) -> Option<Stream> {
    match open_loopback_stream(preferred_device) {
        Ok(s) => {
            if let Err(err) = s.play() {
                log::warn!("failed to start WASAPI loopback stream: {err}");
                None
            } else {
                Some(s)
            }
        }
        Err(err) => {
            log::debug!("WASAPI loopback unavailable: {err}");
            None
        }
    }
}

#[cfg(not(windows))]
fn worker_loop(rx: mpsc::Receiver<LoopbackCmd>) {
    while let Ok(cmd) = rx.recv() {
        if matches!(cmd, LoopbackCmd::Shutdown) {
            break;
        }
    }
}

#[cfg(windows)]
fn open_loopback_stream(preferred_device: Option<&str>) -> Result<Stream, String> {
    let device = find_cpal_output_device(preferred_device)
        .ok_or_else(|| "no audio output device".to_owned())?;
    let supported = device
        .default_output_config()
        .map_err(|e| format!("no default output config: {e}"))?;

    let sample_rate = supported.sample_rate().0;
    let channels = supported.channels().max(1) as usize;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();

    let mut analyzer = spectrum::Analyzer::new(sample_rate);
    let mut f32_scratch: Vec<f32> = Vec::with_capacity(2048);
    let mut stereo_scratch: Vec<f32> = Vec::with_capacity(2048);

    let err_fn = |err| {
        log::debug!("WASAPI loopback stream error: {err}");
    };

    match sample_format {
        SampleFormat::F32 => device
            .build_input_stream(
                &config,
                move |data: &[f32], _| {
                    if !spectrum::is_visualizer_active() {
                        analyzer.decay_silence(data.len() / channels.max(1));
                        return;
                    }
                    frames_to_stereo_f32(data, channels, &mut stereo_scratch);
                    analyzer.push_stereo_f32(&stereo_scratch);
                },
                err_fn,
                None,
            )
            .map_err(|e| format!("failed to build f32 loopback stream: {e}")),
        SampleFormat::I16 => device
            .build_input_stream(
                &config,
                move |data: &[i16], _| {
                    if !spectrum::is_visualizer_active() {
                        analyzer.decay_silence(data.len() / channels.max(1));
                        return;
                    }
                    f32_scratch.clear();
                    f32_scratch.extend(data.iter().map(|&v| f32::from(v) / 32768.0));
                    frames_to_stereo_f32(&f32_scratch, channels, &mut stereo_scratch);
                    analyzer.push_stereo_f32(&stereo_scratch);
                },
                err_fn,
                None,
            )
            .map_err(|e| format!("failed to build i16 loopback stream: {e}")),
        SampleFormat::U16 => device
            .build_input_stream(
                &config,
                move |data: &[u16], _| {
                    if !spectrum::is_visualizer_active() {
                        analyzer.decay_silence(data.len() / channels.max(1));
                        return;
                    }
                    f32_scratch.clear();
                    f32_scratch.extend(data.iter().map(|&v| (f32::from(v) - 32768.0) / 32768.0));
                    frames_to_stereo_f32(&f32_scratch, channels, &mut stereo_scratch);
                    analyzer.push_stereo_f32(&stereo_scratch);
                },
                err_fn,
                None,
            )
            .map_err(|e| format!("failed to build u16 loopback stream: {e}")),
        other => Err(format!("unsupported loopback sample format: {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_to_stereo_f32_handles_mono_stereo_and_multichannel() {
        let mut out = Vec::new();
        frames_to_stereo_f32(&[0.25, -0.5], 1, &mut out);
        assert_eq!(out, vec![0.25, 0.25, -0.5, -0.5]);

        frames_to_stereo_f32(&[0.1, 0.2, 0.3, 0.4], 2, &mut out);
        assert_eq!(out, vec![0.1, 0.2, 0.3, 0.4]);

        frames_to_stereo_f32(&[0.5, -0.5, 0.9, 0.9, 0.9, 0.9], 6, &mut out);
        assert_eq!(out, vec![0.5, -0.5]);
    }
}
