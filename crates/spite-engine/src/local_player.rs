//! Local audio decoder (`symphonia`) and desktop output (`cpal`) with
//! soft volume, 10-band EQ, WSOLA/varispeed rate control, equal-power crossfade,
//! ReplayGain, hot-swappable WASAPI output device, and 24-band spectrum analysis (MIT).

use std::collections::VecDeque;
use std::f32::consts::FRAC_PI_2;
use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use parking_lot::Mutex;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, Decoder, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::audio_devices::find_cpal_output_device;
use crate::dsp::{
    DspSettings, MicroFade, StereoEq, WsolaStretcher, extract_replaygain_linear, soft_limit,
};
use crate::spectrum;

#[derive(Clone, Debug)]
pub enum LocalPlayerEvent {
    Playing { path: PathBuf, duration_ms: u32 },
    Crossfaded { path: PathBuf, duration_ms: u32 },
    Paused,
    Position { position_ms: u32, duration_ms: u32 },
    Finished,
    Error(String),
}

enum PlayerCmd {
    Play { path: PathBuf, volume: u8 },
    Pause,
    Resume,
    Seek(u32),
    SetVolume(u8),
    UpdateDsp(DspSettings),
    SetOutputDevice(Option<String>),
    StageNextCrossfade(Option<PathBuf>),
    Stop,
    Shutdown,
}

/// Asynchronous controller for local audio file playback.
#[derive(Clone)]
pub struct LocalPlayer {
    cmd_tx: Sender<PlayerCmd>,
    volume: Arc<AtomicU8>,
}

impl LocalPlayer {
    pub fn start(
        initial_dsp: DspSettings,
        initial_output_device: Option<String>,
    ) -> (Self, UnboundedReceiver<LocalPlayerEvent>) {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ev_tx, ev_rx) = unbounded_channel();
        let volume = Arc::new(AtomicU8::new(80));
        let worker_vol = Arc::clone(&volume);
        let dsp = initial_dsp.clamped();
        let dev = initial_output_device.filter(|s| !s.trim().is_empty());

        if let Err(err) = std::thread::Builder::new()
            .name("spite-local-audio".to_owned())
            .spawn(move || worker_loop(cmd_rx, ev_tx, worker_vol, dsp, dev))
        {
            log::error!("failed to spawn local audio worker: {err}");
        }

        (Self { cmd_tx, volume }, ev_rx)
    }

    pub fn play(&self, path: PathBuf, volume: u8) {
        self.volume.store(volume.min(100), Ordering::Relaxed);
        let _ = self.cmd_tx.send(PlayerCmd::Play {
            path,
            volume: volume.min(100),
        });
    }

    pub fn pause(&self) {
        let _ = self.cmd_tx.send(PlayerCmd::Pause);
    }

    pub fn resume(&self) {
        let _ = self.cmd_tx.send(PlayerCmd::Resume);
    }

    pub fn seek(&self, position_ms: u32) {
        let _ = self.cmd_tx.send(PlayerCmd::Seek(position_ms));
    }

    pub fn set_volume(&self, percent: u8) {
        let clamped = percent.min(100);
        self.volume.store(clamped, Ordering::Relaxed);
        let _ = self.cmd_tx.send(PlayerCmd::SetVolume(clamped));
    }

    pub fn update_dsp(&self, dsp: DspSettings) {
        let _ = self.cmd_tx.send(PlayerCmd::UpdateDsp(dsp.clamped()));
    }

    pub fn set_output_device(&self, name: Option<String>) {
        let _ = self.cmd_tx.send(PlayerCmd::SetOutputDevice(name));
    }

    pub fn stage_next_crossfade(&self, path: Option<PathBuf>) {
        let _ = self.cmd_tx.send(PlayerCmd::StageNextCrossfade(path));
    }

    pub fn stop(&self) {
        let _ = self.cmd_tx.send(PlayerCmd::Stop);
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(PlayerCmd::Shutdown);
    }
}

/// Converts slider percentage `0..=100` to perceptual quadratic gain `0.0..=1.0`.
#[inline]
pub fn volume_gain(percent: u8) -> f32 {
    let norm = (percent.min(100) as f32) / 100.0;
    norm * norm
}

/// Converts mono or multi-channel samples into interleaved stereo `[L, R, ...]`.
fn to_stereo_interleaved(samples: &[f32], channels: usize) -> Vec<f32> {
    if channels == 0 {
        return Vec::new();
    }
    if channels == 2 {
        return samples.to_vec();
    }
    if channels == 1 {
        let mut out = Vec::with_capacity(samples.len() * 2);
        for &s in samples {
            out.push(s);
            out.push(s);
        }
        return out;
    }
    let frames = samples.len() / channels;
    let mut out = Vec::with_capacity(frames * 2);
    for frame in samples.chunks_exact(channels) {
        out.push(frame[0]);
        out.push(frame[1]);
    }
    out
}

/// Streaming linear resampler for interleaved stereo `f32` audio.
#[derive(Clone, Debug)]
pub struct StereoResampler {
    src_rate: u32,
    dst_rate: u32,
    pos: f64,
    prev_frame: [f32; 2],
    has_prev: bool,
}

impl StereoResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            src_rate: src_rate.max(1),
            dst_rate: dst_rate.max(1),
            pos: 0.0,
            prev_frame: [0.0, 0.0],
            has_prev: false,
        }
    }

    pub fn reset(&mut self) {
        self.pos = 0.0;
        self.prev_frame = [0.0, 0.0];
        self.has_prev = false;
    }

    pub fn process(&mut self, input_stereo: &[f32]) -> Vec<f32> {
        self.process_with_pitch_speed(input_stereo, 1.0)
    }

    pub fn process_with_pitch_speed(&mut self, input_stereo: &[f32], speed: f32) -> Vec<f32> {
        let frames = input_stereo.len() / 2;
        if frames == 0 {
            return Vec::new();
        }
        let speed = speed.clamp(0.5, 2.0);
        if self.src_rate == self.dst_rate && (speed - 1.0).abs() < 0.005 {
            return input_stereo[..frames * 2].to_vec();
        }

        let step = ((self.src_rate as f64) * f64::from(speed)) / (self.dst_rate as f64);
        let mut out = Vec::with_capacity(((frames as f64 / step) as usize + 4) * 2);

        let frame_at = |idx: usize| -> [f32; 2] {
            [input_stereo[idx * 2], input_stereo[idx * 2 + 1]]
        };

        while self.pos < frames as f64 {
            let (f0, f1, frac) = if self.pos < 0.0 {
                let f0 = if self.has_prev {
                    self.prev_frame
                } else {
                    frame_at(0)
                };
                let f1 = frame_at(0);
                (f0, f1, (self.pos + 1.0) as f32)
            } else {
                let i0 = self.pos.floor() as usize;
                let frac = (self.pos - i0 as f64) as f32;
                let f0 = frame_at(i0);
                let f1 = if i0 + 1 < frames {
                    frame_at(i0 + 1)
                } else {
                    break;
                };
                (f0, f1, frac)
            };
            out.push(f0[0] + (f1[0] - f0[0]) * frac);
            out.push(f0[1] + (f1[1] - f0[1]) * frac);
            self.pos += step;
        }

        self.prev_frame = frame_at(frames - 1);
        self.has_prev = true;
        self.pos -= frames as f64;
        out
    }
}

struct SharedAudio {
    samples: VecDeque<f32>,
}

struct StreamSink {
    shared: Arc<Mutex<SharedAudio>>,
    paused: Arc<AtomicBool>,
    volume: Arc<AtomicU8>,
    fade_trigger: Arc<AtomicBool>,
    dsp_shared: Arc<Mutex<DspSettings>>,
    dsp_rev: Arc<AtomicU64>,
    _stream: Stream,
    dst_rate: u32,
}

impl StreamSink {
    fn open(
        preferred_device: Option<&str>,
        volume: Arc<AtomicU8>,
        dsp: &DspSettings,
    ) -> Result<Self, String> {
        let device = find_cpal_output_device(preferred_device)
            .ok_or_else(|| "No audio output device available".to_owned())?;
        let default_cfg = device
            .default_output_config()
            .map_err(|e| format!("Failed to read audio device config: {e}"))?;

        let dst_rate = default_cfg.sample_rate().0;
        let channels = default_cfg.channels().max(1);
        let sample_format = default_cfg.sample_format();
        let stream_cfg = StreamConfig {
            channels,
            sample_rate: cpal::SampleRate(dst_rate),
            buffer_size: cpal::BufferSize::Default,
        };

        let shared = Arc::new(Mutex::new(SharedAudio {
            samples: VecDeque::with_capacity(dst_rate as usize * 2),
        }));
        let paused = Arc::new(AtomicBool::new(false));
        let fade_trigger = Arc::new(AtomicBool::new(true));
        let dsp_shared = Arc::new(Mutex::new(dsp.clone()));
        let dsp_rev = Arc::new(AtomicU64::new(1));

        let stream = build_cpal_stream(
            &device,
            &stream_cfg,
            sample_format,
            Arc::clone(&shared),
            Arc::clone(&paused),
            Arc::clone(&volume),
            Arc::clone(&fade_trigger),
            Arc::clone(&dsp_shared),
            Arc::clone(&dsp_rev),
            dst_rate,
        )?;
        stream
            .play()
            .map_err(|e| format!("Failed to start audio stream: {e}"))?;

        Ok(Self {
            shared,
            paused,
            volume,
            fade_trigger,
            dsp_shared,
            dsp_rev,
            _stream: stream,
            dst_rate,
        })
    }

    fn update_dsp(&self, dsp: &DspSettings) {
        *self.dsp_shared.lock() = dsp.clone();
        self.dsp_rev.fetch_add(1, Ordering::Release);
    }

    fn trigger_fade(&self) {
        self.fade_trigger.store(true, Ordering::Release);
    }

    fn buffered_frames(&self) -> usize {
        self.shared.lock().samples.len() / 2
    }
}

struct DecoderSource {
    path: PathBuf,
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    src_rate: u32,
    duration_ms: u32,
    replaygain_linear: f32,
    resampler: StereoResampler,
    stretcher: WsolaStretcher,
    wsola_scratch: Vec<f32>,
    decoded_out: VecDeque<f32>,
    seek_base_ms: u32,
    decoded_src_frames: u64,
    eof_reached: bool,
}

impl DecoderSource {
    fn open(path: &PathBuf, dst_rate: u32) -> Result<Self, String> {
        let file =
            File::open(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());

        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }

        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions {
                    enable_gapless: true,
                    ..Default::default()
                },
                &MetadataOptions::default(),
            )
            .map_err(|e| format!("Unsupported or unreadable audio file: {e}"))?;

        let format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or_else(|| "No playable audio track in file".to_owned())?;

        let track_id = track.id;
        let src_rate = track.codec_params.sample_rate.unwrap_or(44_100).max(1);
        let duration_ms = match (track.codec_params.n_frames, track.codec_params.sample_rate) {
            (Some(n_frames), Some(sr)) if sr > 0 => {
                ((n_frames as u128 * 1000) / u128::from(sr)).min(u32::MAX as u128) as u32
            }
            _ => 0,
        };

        let decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| format!("Audio decoder error: {e}"))?;

        let replaygain_linear = extract_replaygain_linear(path);

        Ok(Self {
            path: path.clone(),
            format,
            decoder,
            track_id,
            src_rate,
            duration_ms,
            replaygain_linear,
            resampler: StereoResampler::new(src_rate, dst_rate),
            stretcher: WsolaStretcher::new(dst_rate),
            wsola_scratch: Vec::with_capacity(4096),
            decoded_out: VecDeque::with_capacity(dst_rate as usize),
            seek_base_ms: 0,
            decoded_src_frames: 0,
            eof_reached: false,
        })
    }

    fn effective_gain(&self, dsp: &DspSettings) -> f32 {
        if dsp.replaygain_enabled {
            self.replaygain_linear
        } else {
            1.0
        }
    }

    fn set_dst_rate(&mut self, dst_rate: u32) {
        self.resampler = StereoResampler::new(self.src_rate, dst_rate);
        self.stretcher = WsolaStretcher::new(dst_rate);
        self.decoded_out.clear();
    }

    fn decoded_position_ms(&self) -> u32 {
        let delta_ms =
            ((self.decoded_src_frames as u128 * 1000) / u128::from(self.src_rate.max(1))) as u32;
        self.seek_base_ms.saturating_add(delta_ms)
    }

    fn audible_position_ms(&self, pending_sink_frames: usize, dst_rate: u32, speed: f32) -> u32 {
        let decoded_ms = self.decoded_position_ms();
        let pending_total_frames = pending_sink_frames + (self.decoded_out.len() / 2);
        let pending_src_ms = ((pending_total_frames as f64 / f64::from(dst_rate.max(1)))
            * 1000.0
            * f64::from(speed.clamp(0.5, 2.0)))
        .round() as u32;
        let pos = decoded_ms.saturating_sub(pending_src_ms);
        if self.duration_ms > 0 {
            pos.min(self.duration_ms)
        } else {
            pos
        }
    }

    fn decode_next_packet(&mut self, dsp: &DspSettings) -> Result<(), String> {
        let packet = match self.format.next_packet() {
            Ok(pkt) => pkt,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                self.eof_reached = true;
                return Ok(());
            }
            Err(SymphoniaError::ResetRequired) => {
                self.decoder.reset();
                return Ok(());
            }
            Err(err) => {
                self.eof_reached = true;
                return Err(format!("Audio stream read error: {err}"));
            }
        };

        if packet.track_id() != self.track_id {
            return Ok(());
        }

        match self.decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                let channels = spec.channels.count().max(1);
                let src_frames = decoded.frames() as u64;
                self.decoded_src_frames = self.decoded_src_frames.saturating_add(src_frames);

                let mut sample_buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                sample_buf.copy_interleaved_ref(decoded);
                let stereo = to_stereo_interleaved(sample_buf.samples(), channels);

                if dsp.link_pitch {
                    let resampled = self.resampler.process_with_pitch_speed(&stereo, dsp.speed);
                    if !resampled.is_empty() {
                        self.decoded_out.extend(resampled);
                    }
                } else {
                    let resampled = self.resampler.process(&stereo);
                    if (dsp.speed - 1.0).abs() < 0.005 {
                        if !resampled.is_empty() {
                            self.decoded_out.extend(resampled);
                        }
                    } else {
                        self.stretcher
                            .process(&resampled, dsp.speed, &mut self.wsola_scratch);
                        if !self.wsola_scratch.is_empty() {
                            self.decoded_out.extend(self.wsola_scratch.iter().copied());
                        }
                    }
                }
                Ok(())
            }
            Err(SymphoniaError::DecodeError(_)) | Err(SymphoniaError::IoError(_)) => Ok(()),
            Err(SymphoniaError::ResetRequired) => {
                self.decoder.reset();
                Ok(())
            }
            Err(err) => Err(format!("Audio decode error: {err}")),
        }
    }
}

struct CrossfadeMix {
    incoming: DecoderSource,
    total_frames: usize,
    done_frames: usize,
}

struct ActivePlayback {
    sink: StreamSink,
    primary: DecoderSource,
    crossfade: Option<CrossfadeMix>,
    last_pos_emit: Instant,
}

#[allow(clippy::too_many_arguments)]
fn build_cpal_stream(
    device: &cpal::Device,
    config: &StreamConfig,
    sample_format: SampleFormat,
    shared: Arc<Mutex<SharedAudio>>,
    paused: Arc<AtomicBool>,
    volume: Arc<AtomicU8>,
    fade_trigger: Arc<AtomicBool>,
    dsp_shared: Arc<Mutex<DspSettings>>,
    dsp_rev: Arc<AtomicU64>,
    dst_rate: u32,
) -> Result<Stream, String> {
    let channels = config.channels.max(1) as usize;
    let err_fn = |err| log::warn!("cpal output stream error: {err}");

    match sample_format {
        SampleFormat::F32 => build_typed_stream::<f32>(
            device,
            config,
            channels,
            shared,
            paused,
            volume,
            fade_trigger,
            dsp_shared,
            dsp_rev,
            dst_rate,
            err_fn,
        ),
        SampleFormat::I16 => build_typed_stream::<i16>(
            device,
            config,
            channels,
            shared,
            paused,
            volume,
            fade_trigger,
            dsp_shared,
            dsp_rev,
            dst_rate,
            err_fn,
        ),
        SampleFormat::U16 => build_typed_stream::<u16>(
            device,
            config,
            channels,
            shared,
            paused,
            volume,
            fade_trigger,
            dsp_shared,
            dsp_rev,
            dst_rate,
            err_fn,
        ),
        other => Err(format!("Unsupported cpal sample format: {other:?}")),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_typed_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    shared: Arc<Mutex<SharedAudio>>,
    paused: Arc<AtomicBool>,
    volume: Arc<AtomicU8>,
    fade_trigger: Arc<AtomicBool>,
    dsp_shared: Arc<Mutex<DspSettings>>,
    dsp_rev: Arc<AtomicU64>,
    dst_rate: u32,
    err_fn: impl FnMut(cpal::StreamError) + Send + 'static,
) -> Result<Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let mut analyzer = spectrum::Analyzer::new(dst_rate);
    let mut eq = StereoEq::new(dst_rate);
    let mut eq_enabled = false;
    let mut applied_rev = 0_u64;
    let mut micro_fade = MicroFade::default();
    let mut scratch_stereo = Vec::<f32>::new();

    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                let frame_count = data.len() / channels;
                if paused.load(Ordering::Relaxed) {
                    for s in data.iter_mut() {
                        *s = T::from_sample(0.0_f32);
                    }
                    analyzer.decay_silence(frame_count);
                    return;
                }

                let cur_rev = dsp_rev.load(Ordering::Acquire);
                if cur_rev != applied_rev
                    && let Some(guard) = dsp_shared.try_lock()
                {
                    applied_rev = cur_rev;
                    eq_enabled = guard.eq_enabled;
                    if eq_enabled {
                        eq.configure(dst_rate, &guard.eq_gains_db, guard.preamp_db);
                    } else {
                        eq.reset();
                    }
                }

                if fade_trigger.swap(false, Ordering::AcqRel) {
                    micro_fade.trigger_ms(dst_rate, 15);
                }

                let vol = volume_gain(volume.load(Ordering::Relaxed));
                scratch_stereo.clear();
                let mut consumed_frames = 0_usize;

                {
                    let mut guard = shared.lock();
                    for _ in 0..frame_count {
                        let (mut l, mut r) = if let (Some(l), Some(r)) =
                            (guard.samples.pop_front(), guard.samples.pop_front())
                        {
                            consumed_frames += 1;
                            (l, r)
                        } else {
                            (0.0, 0.0)
                        };

                        let fg = micro_fade.next_gain();
                        l *= vol * fg;
                        r *= vol * fg;

                        if eq_enabled {
                            (l, r) = eq.process_frame(l, r);
                        }

                        l = soft_limit(l);
                        r = soft_limit(r);
                        scratch_stereo.push(l);
                        scratch_stereo.push(r);
                    }
                }

                if spectrum::is_visualizer_active() {
                    if consumed_frames > 0 {
                        analyzer.push_stereo_f32(&scratch_stereo);
                    } else {
                        analyzer.decay_silence(frame_count);
                    }
                }

                for (idx, frame_out) in data.chunks_mut(channels).enumerate() {
                    let l = scratch_stereo[idx * 2];
                    let r = scratch_stereo[idx * 2 + 1];
                    if channels == 1 {
                        frame_out[0] = T::from_sample((l + r) * 0.5);
                    } else {
                        frame_out[0] = T::from_sample(l);
                        frame_out[1] = T::from_sample(r);
                        for ch in &mut frame_out[2..] {
                            *ch = T::from_sample(0.0_f32);
                        }
                    }
                }
            },
            err_fn,
            None,
        )
        .map_err(|e| format!("Failed to build audio output stream: {e}"))
}

#[allow(clippy::too_many_arguments)]
fn handle_cmd(
    cmd: PlayerCmd,
    active: &mut Option<ActivePlayback>,
    ev_tx: &UnboundedSender<LocalPlayerEvent>,
    global_volume: &Arc<AtomicU8>,
    dsp: &mut DspSettings,
    preferred_device: &mut Option<String>,
    staged_next: &mut Option<PathBuf>,
) -> bool {
    match cmd {
        PlayerCmd::Play { path, volume } => {
            global_volume.store(volume.min(100), Ordering::Relaxed);
            *staged_next = None;
            *active = None;
            match StreamSink::open(preferred_device.as_deref(), Arc::clone(global_volume), dsp) {
                Ok(sink) => match DecoderSource::open(&path, sink.dst_rate) {
                    Ok(primary) => {
                        let duration_ms = primary.duration_ms;
                        *active = Some(ActivePlayback {
                            sink,
                            primary,
                            crossfade: None,
                            last_pos_emit: Instant::now(),
                        });
                        let _ = ev_tx.send(LocalPlayerEvent::Playing { path, duration_ms });
                    }
                    Err(err) => {
                        let _ = ev_tx.send(LocalPlayerEvent::Error(err));
                    }
                },
                Err(err) => {
                    let _ = ev_tx.send(LocalPlayerEvent::Error(err));
                }
            }
        }
        PlayerCmd::Pause => {
            if let Some(pb) = active.as_mut() {
                pb.sink.paused.store(true, Ordering::Relaxed);
                pb.crossfade = None;
                let _ = ev_tx.send(LocalPlayerEvent::Paused);
            }
        }
        PlayerCmd::Resume => {
            if let Some(pb) = active.as_mut() {
                pb.sink.trigger_fade();
                pb.sink.paused.store(false, Ordering::Relaxed);
                pb.last_pos_emit = Instant::now();
                let pos = pb.primary.audible_position_ms(
                    pb.sink.buffered_frames(),
                    pb.sink.dst_rate,
                    dsp.speed,
                );
                let dur = pb.primary.duration_ms;
                let _ = ev_tx.send(LocalPlayerEvent::Position {
                    position_ms: pos,
                    duration_ms: dur,
                });
            }
        }
        PlayerCmd::Seek(target_ms) => {
            if let Some(pb) = active.as_mut() {
                let clamped = if pb.primary.duration_ms > 0 {
                    target_ms.min(pb.primary.duration_ms)
                } else {
                    target_ms
                };
                let seek_time = Time::from(Duration::from_millis(u64::from(clamped)));
                if let Err(err) = pb.primary.format.seek(
                    SeekMode::Accurate,
                    SeekTo::Time {
                        time: seek_time,
                        track_id: None,
                    },
                ) {
                    log::warn!("local seek error: {err}");
                } else {
                    pb.crossfade = None;
                    pb.primary.decoder.reset();
                    pb.primary.resampler.reset();
                    pb.primary.stretcher.reset();
                    pb.primary.decoded_out.clear();
                    pb.sink.shared.lock().samples.clear();
                    pb.sink.trigger_fade();
                    pb.primary.seek_base_ms = clamped;
                    pb.primary.decoded_src_frames = 0;
                    pb.primary.eof_reached = false;
                    pb.last_pos_emit = Instant::now();
                    let _ = ev_tx.send(LocalPlayerEvent::Position {
                        position_ms: clamped,
                        duration_ms: pb.primary.duration_ms,
                    });
                }
            }
        }
        PlayerCmd::SetVolume(v) => {
            let clamped = v.min(100);
            global_volume.store(clamped, Ordering::Relaxed);
            if let Some(pb) = active.as_ref() {
                pb.sink.volume.store(clamped, Ordering::Relaxed);
            }
        }
        PlayerCmd::UpdateDsp(next_dsp) => {
            *dsp = next_dsp.clamped();
            if let Some(pb) = active.as_ref() {
                pb.sink.update_dsp(dsp);
            }
        }
        PlayerCmd::SetOutputDevice(name) => {
            let clean = name.filter(|s| !s.trim().is_empty());
            if *preferred_device == clean {
                return true;
            }
            *preferred_device = clean;
            if let Some(pb) = active.as_mut() {
                let was_paused = pb.sink.paused.load(Ordering::Relaxed);
                match StreamSink::open(preferred_device.as_deref(), Arc::clone(global_volume), dsp)
                {
                    Ok(new_sink) => {
                        new_sink.paused.store(was_paused, Ordering::Relaxed);
                        if pb.sink.dst_rate != new_sink.dst_rate {
                            pb.primary.set_dst_rate(new_sink.dst_rate);
                            if let Some(cf) = pb.crossfade.as_mut() {
                                cf.incoming.set_dst_rate(new_sink.dst_rate);
                            }
                        } else {
                            let existing = std::mem::take(&mut pb.sink.shared.lock().samples);
                            *new_sink.shared.lock() = SharedAudio { samples: existing };
                        }
                        pb.sink = new_sink;
                    }
                    Err(err) => {
                        log::warn!("failed to switch local output device: {err}");
                    }
                }
            }
        }
        PlayerCmd::StageNextCrossfade(path) => {
            *staged_next = path;
        }
        PlayerCmd::Stop => {
            *staged_next = None;
            *active = None;
        }
        PlayerCmd::Shutdown => {
            *staged_next = None;
            *active = None;
            return false;
        }
    }
    true
}

fn fill_audio_buffers(
    pb: &mut ActivePlayback,
    dsp: &DspSettings,
    staged_next: &mut Option<PathBuf>,
    ev_tx: &UnboundedSender<LocalPlayerEvent>,
) -> Result<bool, String> {
    let dst_rate = pb.sink.dst_rate;
    let target_sink_frames = ((dst_rate as usize) * 35) / 100; // ~0.35s low-latency buffer

    // Check whether to begin equal-power crossfade into staged_next track
    if pb.crossfade.is_none()
        && dsp.crossfade_secs > 0.2
        && let Some(next_path) = staged_next.as_ref()
        && pb.primary.duration_ms > 0
        && !pb.primary.eof_reached
    {
        let pos_ms = pb
            .primary
            .audible_position_ms(pb.sink.buffered_frames(), dst_rate, dsp.speed);
        let rem_ms = pb.primary.duration_ms.saturating_sub(pos_ms);
        let cf_ms = (dsp.crossfade_secs * 1000.0).round() as u32;
        if rem_ms <= cf_ms && cf_ms >= 300 {
            let next_path = next_path.clone();
            match DecoderSource::open(&next_path, dst_rate) {
                Ok(incoming) => {
                    *staged_next = None;
                    let total_frames =
                        ((f64::from(dst_rate) * f64::from(dsp.crossfade_secs)).round() as usize)
                            .max(1);
                    pb.crossfade = Some(CrossfadeMix {
                        incoming,
                        total_frames,
                        done_frames: 0,
                    });
                }
                Err(err) => {
                    log::debug!("crossfade preload failed for {}: {err}", next_path.display());
                    *staged_next = None;
                }
            }
        }
    }

    let current_sink_frames = pb.sink.buffered_frames();
    if current_sink_frames >= target_sink_frames {
        return Ok(false);
    }

    let needed_frames = target_sink_frames - current_sink_frames;
    while !pb.primary.eof_reached && (pb.primary.decoded_out.len() / 2) < needed_frames {
        pb.primary.decode_next_packet(dsp)?;
    }

    if let Some(cf) = pb.crossfade.as_mut() {
        while !cf.incoming.eof_reached && (cf.incoming.decoded_out.len() / 2) < needed_frames {
            cf.incoming.decode_next_packet(dsp)?;
        }

        let avail_p = pb.primary.decoded_out.len() / 2;
        let avail_i = cf.incoming.decoded_out.len() / 2;
        let mix_frames = needed_frames.min(avail_p).min(avail_i);

        let g_out_base = pb.primary.effective_gain(dsp);
        let g_in_base = cf.incoming.effective_gain(dsp);
        if mix_frames > 0 {
            let mut guard = pb.sink.shared.lock();
            for _ in 0..mix_frames {
                let pl = pb.primary.decoded_out.pop_front().unwrap_or(0.0);
                let pr = pb.primary.decoded_out.pop_front().unwrap_or(0.0);
                let il = cf.incoming.decoded_out.pop_front().unwrap_or(0.0);
                let ir = cf.incoming.decoded_out.pop_front().unwrap_or(0.0);
                let t = (cf.done_frames as f32 / cf.total_frames as f32).clamp(0.0, 1.0);
                let angle = t * FRAC_PI_2;
                let w_out = angle.cos() * g_out_base;
                let w_in = angle.sin() * g_in_base;
                guard.samples.push_back(pl * w_out + il * w_in);
                guard.samples.push_back(pr * w_out + ir * w_in);
                cf.done_frames = (cf.done_frames + 1).min(cf.total_frames);
            }
        }

        let done = cf.done_frames >= cf.total_frames
            || (pb.primary.eof_reached && pb.primary.decoded_out.is_empty());
        if done {
            let promoted = pb.crossfade.take().expect("crossfade exists").incoming;
            let path = promoted.path.clone();
            let duration_ms = promoted.duration_ms;
            pb.primary = promoted;
            let _ = ev_tx.send(LocalPlayerEvent::Crossfaded { path, duration_ms });
        }
        return Ok(false);
    }

    let push_frames = needed_frames.min(pb.primary.decoded_out.len() / 2);
    if push_frames > 0 {
        let rg = pb.primary.effective_gain(dsp);
        let mut guard = pb.sink.shared.lock();
        for _ in 0..(push_frames * 2) {
            if let Some(s) = pb.primary.decoded_out.pop_front() {
                guard.samples.push_back(s * rg);
            }
        }
    }

    let finished = pb.primary.eof_reached
        && pb.primary.decoded_out.is_empty()
        && pb.sink.buffered_frames() == 0;
    Ok(finished)
}

fn worker_loop(
    cmd_rx: mpsc::Receiver<PlayerCmd>,
    ev_tx: UnboundedSender<LocalPlayerEvent>,
    volume: Arc<AtomicU8>,
    mut dsp: DspSettings,
    mut preferred_device: Option<String>,
) {
    let mut active: Option<ActivePlayback> = None;
    let mut staged_next: Option<PathBuf> = None;

    loop {
        let should_block = active
            .as_ref()
            .is_none_or(|pb| pb.sink.paused.load(Ordering::Relaxed));

        if should_block {
            match cmd_rx.recv() {
                Ok(cmd) => {
                    if !handle_cmd(
                        cmd,
                        &mut active,
                        &ev_tx,
                        &volume,
                        &mut dsp,
                        &mut preferred_device,
                        &mut staged_next,
                    ) {
                        break;
                    }
                }
                Err(_) => break,
            }
            continue;
        }

        let mut quit = false;
        while let Ok(cmd) = cmd_rx.try_recv() {
            if !handle_cmd(
                cmd,
                &mut active,
                &ev_tx,
                &volume,
                &mut dsp,
                &mut preferred_device,
                &mut staged_next,
            ) {
                quit = true;
                break;
            }
        }
        if quit {
            break;
        }

        let Some(pb) = active.as_mut() else {
            continue;
        };
        if pb.sink.paused.load(Ordering::Relaxed) {
            continue;
        }

        if pb.last_pos_emit.elapsed() >= Duration::from_millis(250) {
            pb.last_pos_emit = Instant::now();
            let pos = pb.primary.audible_position_ms(
                pb.sink.buffered_frames(),
                pb.sink.dst_rate,
                dsp.speed,
            );
            let _ = ev_tx.send(LocalPlayerEvent::Position {
                position_ms: pos,
                duration_ms: pb.primary.duration_ms,
            });
        }

        match fill_audio_buffers(pb, &dsp, &mut staged_next, &ev_tx) {
            Ok(true) => {
                active = None;
                let _ = ev_tx.send(LocalPlayerEvent::Finished);
                continue;
            }
            Ok(false) => {}
            Err(err) => {
                active = None;
                let _ = ev_tx.send(LocalPlayerEvent::Error(err));
                continue;
            }
        }

        match cmd_rx.recv_timeout(Duration::from_millis(12)) {
            Ok(cmd) => {
                if !handle_cmd(
                    cmd,
                    &mut active,
                    &ev_tx,
                    &volume,
                    &mut dsp,
                    &mut preferred_device,
                    &mut staged_next,
                ) {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_gain_uses_quadratic_curve_and_clamps() {
        assert_eq!(volume_gain(0), 0.0);
        assert!((volume_gain(50) - 0.25).abs() < 1e-6);
        assert!((volume_gain(100) - 1.0).abs() < 1e-6);
        assert!((volume_gain(200) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn stereo_resampler_upsamples_linearly_across_rates() {
        let mut resampler = StereoResampler::new(24_000, 48_000);
        // 4 stereo frames = 8 floats at 24 kHz -> ~6-7 output frames at 48 kHz
        let input = [0.0_f32, 0.0, 1.0, -1.0, 0.0, 0.0, -1.0, 1.0];
        let out = resampler.process(&input);
        assert_eq!(out.len() % 2, 0);
        assert!(out.len() >= 10, "expected upsampled output, got {}", out.len());
        // Midpoint between frame 0 (0.0, 0.0) and frame 1 (1.0, -1.0) should be ~(0.5, -0.5)
        assert!((out[2] - 0.5).abs() < 1e-5, "got {}", out[2]);
        assert!((out[3] + 0.5).abs() < 1e-5, "got {}", out[3]);
    }
}
