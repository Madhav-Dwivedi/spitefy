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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqConfig {
    pub enabled: bool,
    pub bands_db: [f32; 10],
    pub preamp_db: f32,
    pub replaygain_db: f32,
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
            replaygain_db: 0.0,
        }
    }

    pub fn bass_boost() -> Self {
        Self {
            enabled: true,
            bands_db: [5.5, 4.5, 3.0, 1.0, 0.0, 0.0, 0.5, 1.0, 1.0, 0.5],
            preamp_db: -2.0,
            replaygain_db: 0.0,
        }
    }

    pub fn vocal() -> Self {
        Self {
            enabled: true,
            bands_db: [-2.0, -1.0, 0.0, 1.5, 3.0, 3.5, 2.5, 1.0, 0.0, -1.0],
            preamp_db: -1.0,
            replaygain_db: 0.0,
        }
    }

    pub fn electronic() -> Self {
        Self {
            enabled: true,
            bands_db: [4.5, 3.5, 1.0, -1.0, -1.5, 0.5, 2.0, 3.0, 3.5, 4.0],
            preamp_db: -2.0,
            replaygain_db: 0.0,
        }
    }

    pub fn clamped(mut self) -> Self {
        for b in &mut self.bands_db {
            *b = b.clamp(-12.0, 12.0);
        }
        self.preamp_db = self.preamp_db.clamp(-12.0, 12.0);
        self.replaygain_db = self.replaygain_db.clamp(-18.0, 18.0);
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

#[inline]
fn soft_limit(sample: f32) -> f32 {
    if sample.abs() <= 0.98 {
        sample
    } else {
        sample.tanh()
    }
}

/// `rodio::Source` wrapper applying live 10-band EQ, ReplayGain, and soft limiting.
pub struct DspSource<S> {
    inner: S,
    params: Arc<SharedDspParams>,
    applied_gen: u64,
    config: EqConfig,
    coeffs: [BiquadCoeffs; 10],
    states: Vec<[BiquadState; 10]>,
    channels: usize,
    channel_idx: usize,
    sample_rate: f32,
}

impl<S: Source<Item = f32>> DspSource<S> {
    pub fn new(inner: S, params: Arc<SharedDspParams>) -> Self {
        let channels = inner.channels().get().max(1) as usize;
        let sample_rate = inner.sample_rate().get().max(8000) as f32;
        let (applied_gen, config) = params.snapshot();
        let coeffs = compute_coeffs(sample_rate, &config);
        Self {
            inner,
            params,
            applied_gen,
            config,
            coeffs,
            states: vec![[BiquadState::default(); 10]; channels],
            channels,
            channel_idx: 0,
            sample_rate,
        }
    }

    fn refresh_if_needed(&mut self) {
        if self.params.generation() != self.applied_gen {
            let (rev, cfg) = self.params.snapshot();
            self.applied_gen = rev;
            self.config = cfg;
            self.coeffs = compute_coeffs(self.sample_rate, &self.config);
        }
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
        let mut sample = self.inner.next()?;
        let ch = self.channel_idx;
        self.channel_idx = (self.channel_idx + 1) % self.channels;
        if ch == 0 {
            self.refresh_if_needed();
        }

        let gain_db = self.config.replaygain_db
            + if self.config.enabled {
                self.config.preamp_db
            } else {
                0.0
            };
        if gain_db.abs() >= 0.01 {
            sample *= db_to_linear(gain_db);
        }

        if self.config.enabled {
            let st = &mut self.states[ch];
            for band in 0..10 {
                sample = st[band].process(sample, &self.coeffs[band]);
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
        for ch_states in &mut self.states {
            *ch_states = [BiquadState::default(); 10];
        }
        self.channel_idx = 0;
        self.inner.try_seek(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    #[test]
    fn flat_eq_passes_samples_unchanged() {
        let samples: Vec<f32> = vec![0.1, -0.25, 0.5, -0.4, 0.2, 0.0];
        let buf = SamplesBuffer::new(NonZero::new(2).unwrap(), NonZero::new(44_100).unwrap(), samples.clone());
        let params = Arc::new(SharedDspParams::new(EqConfig::flat()));
        let out: Vec<f32> = DspSource::new(buf, params).collect();
        for (a, b) in samples.iter().zip(out.iter()) {
            assert!((a - b).abs() < 1e-5, "expected {a}, got {b}");
        }
    }

    #[test]
    fn replaygain_and_soft_limiter_bound_output() {
        let samples = vec![0.8_f32; 64];
        let buf = SamplesBuffer::new(NonZero::new(1).unwrap(), NonZero::new(44_100).unwrap(), samples);
        let mut cfg = EqConfig::flat();
        cfg.replaygain_db = 12.0; // ~4x gain -> pushes well past 1.0
        let params = Arc::new(SharedDspParams::new(cfg));
        let out: Vec<f32> = DspSource::new(buf, params).collect();
        assert!(out.iter().all(|&s| s.abs() <= 1.0));
        assert!(out[0] > 0.95);
    }
}
