//! Real-time Local Audio DSP: 10-band biquad graphic equalizer, ReplayGain scaling,
//! and soft-clipping limiter wrapping any `rodio::Source<Item = f32>`.

use std::f32::consts::PI;
use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use rodio::Source;
use serde::{Deserialize, Serialize};

pub const EQ_BAND_FREQS_HZ: [f32; 10] = [
    32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

/// Target loudness level when ReplayGain normalization is enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NormalizationLevel {
    Quiet,
    #[default]
    Normal,
    Loud,
}

impl NormalizationLevel {
    pub const ALL: [Self; 3] = [Self::Quiet, Self::Normal, Self::Loud];

    pub fn from_key(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "quiet" | "low" => Self::Quiet,
            "loud" | "high" => Self::Loud,
            _ => Self::Normal,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Quiet => "quiet",
            Self::Normal => "normal",
            Self::Loud => "loud",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Quiet => "Quiet (-19 LUFS)",
            Self::Normal => "Normal (-14 LUFS)",
            Self::Loud => "Loud (-11 LUFS)",
        }
    }

    pub fn offset_db(self) -> f32 {
        match self {
            Self::Quiet => -5.0,
            Self::Normal => 0.0,
            Self::Loud => 3.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqConfig {
    pub enabled: bool,
    pub bands_db: [f32; 10],
    pub preamp_db: f32,
    /// Applies the per-track gain read from the file's ReplayGain tags.
    pub replaygain_enabled: bool,
    /// Target loudness offset applied when `replaygain_enabled` is true.
    pub normalization_level: NormalizationLevel,
    /// Downmixes multi-channel audio to mono.
    pub mono_downmix: bool,
}

impl Default for EqConfig {
    fn default() -> Self {
        Self::flat()
    }
}

impl EqConfig {
    pub fn flat() -> Self {
        Self {
            enabled: false,
            bands_db: [0.0; 10],
            preamp_db: 0.0,
            replaygain_enabled: false,
            normalization_level: NormalizationLevel::Normal,
            mono_downmix: false,
        }
    }

    pub fn bass_boost() -> Self {
        Self {
            enabled: true,
            bands_db: [5.5, 4.5, 3.0, 1.0, 0.0, 0.0, 0.5, 1.0, 1.0, 0.5],
            preamp_db: -2.0,
            replaygain_enabled: false,
            normalization_level: NormalizationLevel::Normal,
            mono_downmix: false,
        }
    }

    pub fn vocal() -> Self {
        Self {
            enabled: true,
            bands_db: [-2.0, -1.0, 0.0, 1.5, 3.0, 3.5, 2.5, 1.0, 0.0, -1.0],
            preamp_db: -1.0,
            replaygain_enabled: false,
            normalization_level: NormalizationLevel::Normal,
            mono_downmix: false,
        }
    }

    pub fn electronic() -> Self {
        Self {
            enabled: true,
            bands_db: [4.5, 3.5, 1.0, -1.0, -1.5, 0.5, 2.0, 3.0, 3.5, 4.0],
            preamp_db: -2.0,
            replaygain_enabled: false,
            normalization_level: NormalizationLevel::Normal,
            mono_downmix: false,
        }
    }

    pub fn clamped(mut self) -> Self {
        for b in &mut self.bands_db {
            *b = if b.is_finite() {
                b.clamp(-12.0, 12.0)
            } else {
                0.0
            };
        }
        self.preamp_db = if self.preamp_db.is_finite() {
            self.preamp_db.clamp(-12.0, 12.0)
        } else {
            0.0
        };
        self
    }
}

/// Shared lock-minimized DSP parameter holder updated live from UI/core.
pub struct SharedDspParams {
    generation: AtomicU64,
    config: Mutex<EqConfig>,
}

impl Default for SharedDspParams {
    fn default() -> Self {
        Self::new(EqConfig::flat())
    }
}

impl SharedDspParams {
    pub fn new(cfg: EqConfig) -> Self {
        Self {
            generation: AtomicU64::new(1),
            config: Mutex::new(cfg.clamped()),
        }
    }

    pub fn update(&self, cfg: EqConfig) {
        *self.config.lock() = cfg.clamped();
        self.generation.fetch_add(1, Ordering::Release);
    }

    pub fn snapshot(&self) -> (u64, EqConfig) {
        let rev = self.generation.load(Ordering::Acquire);
        let cfg = self.config.lock().clone();
        (rev, cfg)
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    const UNITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    fn peaking(sample_rate: f32, freq_hz: f32, q: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 0.01 || freq_hz >= sample_rate * 0.45 {
            return Self::UNITY;
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq_hz / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct BiquadState {
    z1: f32,
    z2: f32,
}

impl BiquadState {
    #[inline]
    fn process(&mut self, x: f32, c: &BiquadCoeffs) -> f32 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }
}

#[inline]
fn db_to_linear(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// Level above which boosted samples are compressed instead of clipped.
const LIMIT_KNEE: f32 = 0.95;

/// Soft limiter that is transparent below `LIMIT_KNEE` and approaches 1.0 above it.
/// Value and slope are continuous at the knee, so loud passages do not crackle.
#[inline]
fn soft_limit(sample: f32) -> f32 {
    if !sample.is_finite() {
        return 0.0;
    }
    let level = sample.abs();
    if level <= LIMIT_KNEE {
        return sample;
    }
    let headroom = 1.0 - LIMIT_KNEE;
    let limited = LIMIT_KNEE + headroom * ((level - LIMIT_KNEE) / headroom).tanh();
    limited.copysign(sample)
}

/// `rodio::Source` wrapper applying live 10-band EQ, ReplayGain, and soft limiting.
pub struct DspSource<S> {
    inner: S,
    params: Arc<SharedDspParams>,
    applied_gen: u64,
    config: EqConfig,
    track_gain_db: f32,
    gain: f32,
    coeffs: [BiquadCoeffs; 10],
    states: Vec<[BiquadState; 10]>,
    channels: usize,
    channel_idx: usize,
    sample_rate: f32,
    mono_frame_sample: f32,
    mono_frame_valid: bool,
    pending_frame: Vec<f32>,
}

impl<S: Source<Item = f32>> DspSource<S> {
    /// `track_gain_db` is the ReplayGain of this file (0.0 when it has no tag).
    pub fn new(inner: S, params: Arc<SharedDspParams>, track_gain_db: f32) -> Self {
        let channels = inner.channels().get().max(1) as usize;
        let sample_rate = inner.sample_rate().get().max(8000) as f32;
        let (applied_gen, config) = params.snapshot();
        let coeffs = compute_coeffs(sample_rate, &config);
        let track_gain_db = if track_gain_db.is_finite() {
            track_gain_db.clamp(-18.0, 18.0)
        } else {
            0.0
        };
        let gain = compute_gain(track_gain_db, &config);
        Self {
            inner,
            params,
            applied_gen,
            config,
            track_gain_db,
            gain,
            coeffs,
            states: vec![[BiquadState::default(); 10]; channels],
            channels,
            channel_idx: 0,
            sample_rate,
            mono_frame_sample: 0.0,
            mono_frame_valid: false,
            pending_frame: Vec::with_capacity(channels),
        }
    }

    fn refresh_if_needed(&mut self) {
        let cur_channels = self.inner.channels().get().max(1) as usize;
        let cur_rate = self.inner.sample_rate().get().max(8000) as f32;
        let format_changed =
            cur_channels != self.channels || (cur_rate - self.sample_rate).abs() > 1.0;
        if format_changed {
            self.channels = cur_channels;
            self.sample_rate = cur_rate;
            self.states = vec![[BiquadState::default(); 10]; cur_channels];
            self.pending_frame.reserve(cur_channels);
            self.coeffs = compute_coeffs(self.sample_rate, &self.config);
        }
        if self.params.generation() != self.applied_gen {
            let (rev, cfg) = self.params.snapshot();
            let eq_toggled = self.config.enabled != cfg.enabled;
            self.applied_gen = rev;
            self.config = cfg;
            if eq_toggled {
                self.states = vec![[BiquadState::default(); 10]; self.channels];
            }
            self.coeffs = compute_coeffs(self.sample_rate, &self.config);
            self.gain = compute_gain(self.track_gain_db, &self.config);
        }
    }
}

/// Linear gain from ReplayGain plus normalization level & EQ preamp, or 1.0 when unity.
fn compute_gain(track_gain_db: f32, cfg: &EqConfig) -> f32 {
    let mut db = 0.0;
    if cfg.replaygain_enabled {
        db += track_gain_db + cfg.normalization_level.offset_db();
    }
    if cfg.enabled {
        db += cfg.preamp_db;
    }
    if db.abs() < 0.01 {
        1.0
    } else {
        db_to_linear(db)
    }
}

fn compute_coeffs(sample_rate: f32, cfg: &EqConfig) -> [BiquadCoeffs; 10] {
    let mut out = [BiquadCoeffs::UNITY; 10];
    if !cfg.enabled {
        return out;
    }
    for (idx, &freq) in EQ_BAND_FREQS_HZ.iter().enumerate() {
        out[idx] = BiquadCoeffs::peaking(sample_rate, freq, 1.41, cfg.bands_db[idx]);
    }
    out
}

impl<S: Source<Item = f32>> Iterator for DspSource<S> {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        let ch = self.channel_idx;
        if ch == 0 {
            self.refresh_if_needed();
            self.mono_frame_valid = false;
        }

        let mut sample = if self.config.mono_downmix && self.channels >= 2 {
            if ch == 0 {
                let first = self.inner.next()?;
                self.pending_frame.clear();
                self.pending_frame.push(first);
                for _ in 1..self.channels {
                    if let Some(s) = self.inner.next() {
                        self.pending_frame.push(s);
                    }
                }
                let sum: f32 = self.pending_frame.iter().copied().sum();
                self.mono_frame_sample = sum / (self.pending_frame.len().max(1) as f32);
                self.mono_frame_valid = true;
            }
            if !self.mono_frame_valid {
                return None;
            }
            self.mono_frame_sample
        } else {
            self.inner.next()?
        };

        self.channel_idx = (self.channel_idx + 1) % self.channels;

        if !sample.is_finite() {
            sample = 0.0;
        }
        if !self.config.enabled && self.gain == 1.0 {
            return Some(sample);
        }
        sample *= self.gain;

        if self.config.enabled {
            for (state, coeffs) in self.states[ch].iter_mut().zip(&self.coeffs) {
                sample = state.process(sample, coeffs);
            }
        }

        Some(soft_limit(sample))
    }
}

impl<S: Source<Item = f32>> Source for DspSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> NonZero<u16> {
        self.inner.channels()
    }

    fn sample_rate(&self) -> NonZero<u32> {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        let prev_ch = self.channel_idx;
        let prev_mono = self.mono_frame_valid;
        // SymphoniaDecoder::try_seek preserves `active_channel` so downstream rodio stays
        // frame-aligned on odd PeriodicAccess strides (e.g. 44.1 kHz stereo = 441 samples/5ms).
        // Only reset biquad state after the seek actually succeeds, and preserve channel_idx.
        self.inner.try_seek(pos)?;
        for ch_states in &mut self.states {
            *ch_states = [BiquadState::default(); 10];
        }
        if self.config.mono_downmix && self.channels >= 2 && prev_ch > 0 && prev_mono {
            // In mono downmix mode, `self.inner` was already read through to ch == 0
            // during the preceding `ch == 0` call, so `self.inner.try_seek` keeps it at ch == 0.
            // Finish the remaining slots of the interrupted frame cleanly before reading
            // the post-seek frame at the next `ch == 0` call.
            self.mono_frame_sample = 0.0;
            self.mono_frame_valid = true;
            self.channel_idx = prev_ch;
        } else {
            self.mono_frame_valid = false;
            self.channel_idx = prev_ch;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    #[test]
    fn flat_eq_passes_samples_unchanged() {
        let samples: Vec<f32> = vec![0.1, -0.25, 0.5, -0.4, 0.99, -1.0];
        let buf = SamplesBuffer::new(
            NonZero::new(2).unwrap(),
            NonZero::new(44_100).unwrap(),
            samples.clone(),
        );
        let params = Arc::new(SharedDspParams::new(EqConfig::flat()));
        let out: Vec<f32> = DspSource::new(buf, params, 6.0).collect();
        for (a, b) in samples.iter().zip(out.iter()) {
            assert!((a - b).abs() < 1e-5, "expected {a}, got {b}");
        }
    }

    #[test]
    fn replaygain_and_soft_limiter_bound_output() {
        let samples = vec![0.8_f32; 64];
        let buf = SamplesBuffer::new(
            NonZero::new(1).unwrap(),
            NonZero::new(44_100).unwrap(),
            samples,
        );
        let mut cfg = EqConfig::flat();
        cfg.replaygain_enabled = true;
        let params = Arc::new(SharedDspParams::new(cfg));
        // +12 dB is ~4x gain, which pushes well past 1.0.
        let out: Vec<f32> = DspSource::new(buf, params, 12.0).collect();
        assert!(out.iter().all(|&s| s.abs() <= 1.0));
        assert!(out[0] > 0.95);
    }
    #[test]
    fn soft_limiter_is_continuous_and_monotonic_through_the_knee() {
        let mut prev = soft_limit(0.0);
        for step in 1..=4_000 {
            let cur = soft_limit(step as f32 / 1_000.0);
            assert!(cur >= prev, "limiter dropped from {prev} to {cur}");
            assert!(cur - prev < 0.002, "limiter jumped from {prev} to {cur}");
            assert!(cur <= 1.0);
            prev = cur;
        }
        assert_eq!(soft_limit(-2.0), -soft_limit(2.0));
    }

    #[test]
    fn replaygain_uses_the_track_gain_only_when_enabled() {
        let render = |enabled: bool, gain_db: f32| -> f32 {
            let buf = SamplesBuffer::new(
                NonZero::new(1).unwrap(),
                NonZero::new(44_100).unwrap(),
                vec![0.5_f32; 8],
            );
            let mut cfg = EqConfig::flat();
            cfg.replaygain_enabled = enabled;
            DspSource::new(buf, Arc::new(SharedDspParams::new(cfg)), gain_db)
                .next()
                .unwrap()
        };
        assert_eq!(render(false, -6.0), 0.5);
        assert_eq!(render(true, 0.0), 0.5);
        assert!((render(true, -6.0206) - 0.25).abs() < 1e-3);
    }

    #[test]
    fn mono_downmix_and_normalization_levels_work() {
        let stereo = vec![0.8_f32, 0.2, -0.4, 0.4];
        let buf = SamplesBuffer::new(
            NonZero::new(2).unwrap(),
            NonZero::new(44_100).unwrap(),
            stereo,
        );
        let mut cfg = EqConfig::flat();
        cfg.mono_downmix = true;
        let out: Vec<f32> = DspSource::new(buf, Arc::new(SharedDspParams::new(cfg)), 0.0).collect();
        assert_eq!(out.len(), 4);
        assert!((out[0] - 0.5).abs() < 1e-5);
        assert!((out[1] - 0.5).abs() < 1e-5);
        assert!((out[2] - 0.0).abs() < 1e-5);
        assert!((out[3] - 0.0).abs() < 1e-5);

        let level_sample = |level: NormalizationLevel| -> f32 {
            let b = SamplesBuffer::new(
                NonZero::new(1).unwrap(),
                NonZero::new(44_100).unwrap(),
                vec![0.4_f32; 4],
            );
            let mut c = EqConfig::flat();
            c.replaygain_enabled = true;
            c.normalization_level = level;
            DspSource::new(b, Arc::new(SharedDspParams::new(c)), 0.0)
                .next()
                .unwrap()
        };
        assert!(level_sample(NormalizationLevel::Quiet) < level_sample(NormalizationLevel::Normal));
        assert!(level_sample(NormalizationLevel::Normal) < level_sample(NormalizationLevel::Loud));
    }
}
