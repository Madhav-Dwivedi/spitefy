//! Lock-free 24-band audio spectrum analyzer for real-time visualizers and beat reactivity.
//! Runs on the audio output callback only when `set_visualizer_active(true)` is set.

use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const SPECTRUM_BARS: usize = 24;
const LOW_HZ: f32 = 40.0;
const HIGH_HZ: f32 = 16_000.0;
const WINDOW_FRAMES: u32 = 1024;
const FLOOR_DB: f32 = 60.0;

static VISUALIZER_ACTIVE: AtomicBool = AtomicBool::new(false);
static BARS: [AtomicU32; SPECTRUM_BARS] = [const { AtomicU32::new(0) }; SPECTRUM_BARS];
static BASS_ENERGY: AtomicU32 = AtomicU32::new(0);

pub fn set_visualizer_active(active: bool) {
    let was = VISUALIZER_ACTIVE.swap(active, Ordering::Relaxed);
    if was && !active {
        reset();
    }
}

#[inline]
pub fn is_visualizer_active() -> bool {
    VISUALIZER_ACTIVE.load(Ordering::Relaxed)
}

pub fn reset() {
    for bar in &BARS {
        bar.store(0, Ordering::Relaxed);
    }
    BASS_ENERGY.store(0, Ordering::Relaxed);
}

/// Returns `(24 log-spaced bars in 0..=1, smoothed bass energy in 0..=1)`.
pub fn snapshot() -> ([f32; SPECTRUM_BARS], f32) {
    let bars = std::array::from_fn(|i| f32::from_bits(BARS[i].load(Ordering::Relaxed)));
    let bass = f32::from_bits(BASS_ENERGY.load(Ordering::Relaxed));
    (bars, bass)
}

#[derive(Clone, Copy, Default)]
struct BandPass {
    b0: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl BandPass {
    fn new(center_hz: f32, q: f32, sample_rate: f32) -> Self {
        let w = 2.0 * PI * center_hz / sample_rate;
        let alpha = w.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            a1: -2.0 * w.cos() / a0,
            a2: (1.0 - alpha) / a0,
            ..Default::default()
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let mut y = self.b0 * (x - self.x2) - self.a1 * self.y1 - self.a2 * self.y2;
        if y.abs() < 1e-20 {
            y = 0.0;
        }
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

pub struct Analyzer {
    bands: [BandPass; SPECTRUM_BARS],
    power: [f32; SPECTRUM_BARS],
    smoothed: [f32; SPECTRUM_BARS],
    bass_smoothed: f32,
    frames: u32,
}

impl Analyzer {
    pub fn new(sample_rate: u32) -> Self {
        let rate = (sample_rate.max(8_000)) as f32;
        let high = HIGH_HZ.min(rate * 0.45);
        let step = (high / LOW_HZ).powf(1.0 / (SPECTRUM_BARS - 1) as f32);
        let q = step.sqrt() / (step - 1.0);
        let bands = std::array::from_fn(|i| BandPass::new(LOW_HZ * step.powi(i as i32), q, rate));
        Self {
            bands,
            power: [0.0; SPECTRUM_BARS],
            smoothed: [0.0; SPECTRUM_BARS],
            bass_smoothed: 0.0,
            frames: 0,
        }
    }

    pub fn push_stereo_f32(&mut self, interleaved_stereo: &[f32]) {
        for pair in interleaved_stereo.chunks_exact(2) {
            let mono = (pair[0] + pair[1]) * 0.5;
            self.push_mono(mono);
        }
    }

    #[inline]
    fn push_mono(&mut self, sample: f32) {
        for (band, p) in self.bands.iter_mut().zip(&mut self.power) {
            let y = band.process(sample);
            *p += y * y;
        }
        self.frames += 1;
        if self.frames >= WINDOW_FRAMES {
            self.flush_window();
        }
    }

    fn flush_window(&mut self) {
        self.frames = 0;
        let mut bass_sum = 0.0_f32;
        for (idx, ((p, smoothed), out)) in self
            .power
            .iter_mut()
            .zip(&mut self.smoothed)
            .zip(BARS.iter())
            .enumerate()
        {
            let rms_sq = (*p / WINDOW_FRAMES as f32 * 2.0).max(1e-12);
            let db = 10.0 * rms_sq.log10();
            let norm = ((db + FLOOR_DB) / FLOOR_DB).clamp(0.0, 1.0);
            let k = if norm > *smoothed { 0.55 } else { 0.16 };
            *smoothed += (norm - *smoothed) * k;
            out.store(smoothed.to_bits(), Ordering::Relaxed);
            if idx < 4 {
                bass_sum += *smoothed;
            }
            *p = 0.0;
        }
        let bass_target = (bass_sum * 0.25).clamp(0.0, 1.0);
        let k = if bass_target > self.bass_smoothed { 0.45 } else { 0.14 };
        self.bass_smoothed += (bass_target - self.bass_smoothed) * k;
        BASS_ENERGY.store(self.bass_smoothed.to_bits(), Ordering::Relaxed);
    }

    pub fn decay_silence(&mut self, frame_count: usize) {
        if self.smoothed.iter().all(|&v| v < 0.002) && self.bass_smoothed < 0.002 {
            return;
        }
        self.frames = self.frames.saturating_add(frame_count as u32);
        if self.frames >= WINDOW_FRAMES {
            self.frames = 0;
            for (smoothed, out) in self.smoothed.iter_mut().zip(BARS.iter()) {
                *smoothed *= 0.80;
                if *smoothed < 0.001 {
                    *smoothed = 0.0;
                }
                out.store(smoothed.to_bits(), Ordering::Relaxed);
            }
            self.bass_smoothed *= 0.80;
            if self.bass_smoothed < 0.001 {
                self.bass_smoothed = 0.0;
            }
            BASS_ENERGY.store(self.bass_smoothed.to_bits(), Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analyze_sine(hz: f32) -> [f32; SPECTRUM_BARS] {
        let mut analyzer = Analyzer::new(48_000);
        let mut buf = Vec::with_capacity(48_000 * 2);
        for n in 0..48_000 {
            let s = (2.0 * PI * hz * n as f32 / 48_000.0).sin() * 0.6;
            buf.push(s);
            buf.push(s);
        }
        analyzer.push_stereo_f32(&buf);
        analyzer.smoothed
    }

    #[test]
    fn sine_440hz_peaks_in_mid_low_band_and_not_extremes() {
        let bars = analyze_sine(440.0);
        let (peak_idx, peak_val) = bars
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        assert!(peak_val > 0.5, "expected strong 440Hz response, got {peak_val}");
        assert!(
            (6..=11).contains(&peak_idx),
            "440Hz should peak around bands 6..=11, peaked at {peak_idx} ({bars:?})"
        );
        assert!(bars[0] < peak_val * 0.5);
        assert!(bars[SPECTRUM_BARS - 1] < peak_val * 0.5);
    }

    #[test]
    fn silence_decays_to_zero() {
        let mut analyzer = Analyzer::new(48_000);
        let mut buf = Vec::with_capacity(16_384 * 2);
        for n in 0..16_384 {
            let s = (2.0 * PI * 100.0 * n as f32 / 48_000.0).sin() * 0.5;
            buf.push(s);
            buf.push(s);
        }
        analyzer.push_stereo_f32(&buf);
        assert!(analyzer.bass_smoothed > 0.1);
        for _ in 0..40 {
            analyzer.decay_silence(WINDOW_FRAMES as usize);
        }
        assert!(analyzer.bass_smoothed < 0.01);
        assert!(analyzer.smoothed.iter().all(|&v| v < 0.01));
    }
}
