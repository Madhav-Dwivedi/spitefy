//! Local audio DSP pipeline: 10-band ISO peaking EQ + preamp + soft limiter,
//! pitch-preserving WSOLA time-stretching, ReplayGain parser, and anti-click fades (MIT).

use std::f32::consts::PI;
use std::path::Path;

use lofty::prelude::{ItemKey, TaggedFileExt};
use serde::{Deserialize, Serialize};

pub const EQ_BANDS: usize = 10;
pub const EQ_FREQS_HZ: [f32; EQ_BANDS] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
pub const EQ_LABELS: [&str; EQ_BANDS] = [
    "31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];

const EQ_Q: f32 = std::f32::consts::SQRT_2;
const LIMITER_THRESHOLD: f32 = 0.92;
const LIMITER_CEILING: f32 = 0.995;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqPreset {
    pub name: String,
    pub gains_db: [f32; EQ_BANDS],
    pub preamp_db: f32,
}

pub fn builtin_eq_presets() -> Vec<EqPreset> {
    vec![
        EqPreset {
            name: "Flat".to_owned(),
            gains_db: [0.0; EQ_BANDS],
            preamp_db: 0.0,
        },
        EqPreset {
            name: "Bass Boost".to_owned(),
            gains_db: [5.5, 4.5, 3.0, 1.5, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0],
            preamp_db: -2.5,
        },
        EqPreset {
            name: "Vocal".to_owned(),
            gains_db: [-2.0, -1.5, -0.5, 1.5, 3.5, 4.0, 3.0, 1.5, 0.0, -1.0],
            preamp_db: -1.5,
        },
        EqPreset {
            name: "Rock".to_owned(),
            gains_db: [4.0, 3.0, 1.5, -1.0, -1.5, 0.5, 2.5, 3.5, 4.0, 4.5],
            preamp_db: -2.0,
        },
        EqPreset {
            name: "Electronic".to_owned(),
            gains_db: [5.0, 4.0, 1.5, -1.0, -2.0, 0.5, 2.0, 3.0, 4.5, 5.0],
            preamp_db: -2.5,
        },
        EqPreset {
            name: "Acoustic".to_owned(),
            gains_db: [2.5, 2.0, 1.0, 0.5, 1.5, 1.5, 2.5, 3.0, 2.5, 1.5],
            preamp_db: -1.0,
        },
        EqPreset {
            name: "Late Night".to_owned(),
            gains_db: [-3.5, -2.0, 0.0, 1.5, 2.5, 2.0, 1.5, 0.5, -1.5, -2.5],
            preamp_db: -1.0,
        },
    ]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DspSettings {
    pub eq_enabled: bool,
    pub eq_preset: String,
    pub eq_gains_db: [f32; EQ_BANDS],
    pub preamp_db: f32,
    pub speed: f32,
    pub link_pitch: bool,
    pub crossfade_secs: f32,
    pub replaygain_enabled: bool,
}

impl Default for DspSettings {
    fn default() -> Self {
        Self {
            eq_enabled: false,
            eq_preset: "Flat".to_owned(),
            eq_gains_db: [0.0; EQ_BANDS],
            preamp_db: 0.0,
            speed: 1.0,
            link_pitch: false,
            crossfade_secs: 0.0,
            replaygain_enabled: false,
        }
    }
}

impl DspSettings {
    pub fn clamped(mut self) -> Self {
        for g in &mut self.eq_gains_db {
            *g = g.clamp(-12.0, 12.0);
        }
        self.preamp_db = self.preamp_db.clamp(-12.0, 12.0);
        self.speed = self.speed.clamp(0.5, 2.0);
        self.crossfade_secs = self.crossfade_secs.clamp(0.0, 12.0);
        self
    }
}

#[derive(Clone, Copy)]
struct BiquadCoeffs {
    active: bool,
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Default for BiquadCoeffs {
    fn default() -> Self {
        Self {
            active: false,
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }
}

impl BiquadCoeffs {
    fn peaking(freq_hz: f32, gain_db: f32, q: f32, sample_rate: f32) -> Self {
        if gain_db.abs() < 0.05 || freq_hz <= 0.0 || sample_rate <= 0.0 || freq_hz >= sample_rate * 0.48 {
            return Self::default();
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq_hz / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Self {
            active: true,
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos_w0) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    fn mag_sq_at(&self, w: f32) -> f32 {
        if !self.active {
            return 1.0;
        }
        let cos1 = w.cos();
        let sin1 = w.sin();
        let cos2 = (2.0 * w).cos();
        let sin2 = (2.0 * w).sin();
        let num_re = self.b0 + self.b1 * cos1 + self.b2 * cos2;
        let num_im = -self.b1 * sin1 - self.b2 * sin2;
        let den_re = 1.0 + self.a1 * cos1 + self.a2 * cos2;
        let den_im = -self.a1 * sin1 - self.a2 * sin2;
        let num = num_re * num_re + num_im * num_im;
        let den = (den_re * den_re + den_im * den_im).max(1e-12);
        num / den
    }
}

#[derive(Clone, Copy, Default)]
struct BiquadState {
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl BiquadState {
    #[inline]
    fn process(&mut self, c: &BiquadCoeffs, x: f32) -> f32 {
        let mut y = c.b0 * x + c.b1 * self.x1 + c.b2 * self.x2 - c.a1 * self.y1 - c.a2 * self.y2;
        if y.abs() < 1e-20 || !y.is_finite() {
            y = 0.0;
        }
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// 10-band ISO stereo peaking equalizer with preamp gain.
pub struct StereoEq {
    sample_rate: f32,
    preamp_linear: f32,
    coeffs: [BiquadCoeffs; EQ_BANDS],
    left: [BiquadState; EQ_BANDS],
    right: [BiquadState; EQ_BANDS],
}

impl StereoEq {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000) as f32,
            preamp_linear: 1.0,
            coeffs: [BiquadCoeffs::default(); EQ_BANDS],
            left: [BiquadState::default(); EQ_BANDS],
            right: [BiquadState::default(); EQ_BANDS],
        }
    }

    pub fn configure(&mut self, sample_rate: u32, gains_db: &[f32; EQ_BANDS], preamp_db: f32) {
        let sr = sample_rate.max(8_000) as f32;
        self.sample_rate = sr;
        self.preamp_linear = 10.0_f32.powf(preamp_db.clamp(-12.0, 12.0) / 20.0);
        for i in 0..EQ_BANDS {
            self.coeffs[i] =
                BiquadCoeffs::peaking(EQ_FREQS_HZ[i], gains_db[i].clamp(-12.0, 12.0), EQ_Q, sr);
        }
    }

    pub fn reset(&mut self) {
        self.left = [BiquadState::default(); EQ_BANDS];
        self.right = [BiquadState::default(); EQ_BANDS];
    }

    #[inline]
    pub fn process_frame(&mut self, l: f32, r: f32) -> (f32, f32) {
        let mut out_l = l * self.preamp_linear;
        let mut out_r = r * self.preamp_linear;
        for i in 0..EQ_BANDS {
            let c = &self.coeffs[i];
            if c.active {
                out_l = self.left[i].process(c, out_l);
                out_r = self.right[i].process(c, out_r);
            }
        }
        (out_l, out_r)
    }
}

/// Computes the combined analytical frequency response in dB at `freq_hz`.
pub fn magnitude_db_at(
    freq_hz: f32,
    sample_rate: f32,
    gains_db: &[f32; EQ_BANDS],
    preamp_db: f32,
) -> f32 {
    let sr = sample_rate.max(8_000.0);
    let w = 2.0 * PI * freq_hz.clamp(10.0, sr * 0.49) / sr;
    let mut total_sq = 1.0_f32;
    for i in 0..EQ_BANDS {
        let c = BiquadCoeffs::peaking(EQ_FREQS_HZ[i], gains_db[i].clamp(-12.0, 12.0), EQ_Q, sr);
        total_sq *= c.mag_sq_at(w);
    }
    preamp_db.clamp(-12.0, 12.0) + 10.0 * total_sq.max(1e-12).log10()
}

/// Smooth soft-knee limiter protecting output above `0.92` from digital clipping.
#[inline]
pub fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let ax = x.abs();
    if ax <= LIMITER_THRESHOLD {
        return x;
    }
    let headroom = LIMITER_CEILING - LIMITER_THRESHOLD;
    let shaped = LIMITER_THRESHOLD + headroom * ((ax - LIMITER_THRESHOLD) / headroom).tanh();
    shaped.copysign(x)
}

/// Short linear fade-in envelope preventing clicks on start, resume, and seek.
pub struct MicroFade {
    remaining: u32,
    total: u32,
}

impl Default for MicroFade {
    fn default() -> Self {
        Self {
            remaining: 0,
            total: 1,
        }
    }
}

impl MicroFade {
    pub fn trigger_ms(&mut self, sample_rate: u32, ms: u32) {
        let frames = ((u64::from(sample_rate.max(8_000)) * u64::from(ms)) / 1000).max(1) as u32;
        self.total = frames;
        self.remaining = frames;
    }

    #[inline]
    pub fn next_gain(&mut self) -> f32 {
        if self.remaining == 0 {
            return 1.0;
        }
        let done = self.total - self.remaining;
        self.remaining -= 1;
        ((done + 1) as f32 / self.total as f32).clamp(0.0, 1.0)
    }
}

/// Pitch-preserving stereo WSOLA time-stretcher operating on interleaved `[L, R, ...]` samples.
pub struct WsolaStretcher {
    window_frames: usize,
    hop_out: usize,
    search_radius: usize,
    hann: Vec<f32>,
    buf: Vec<f32>, // interleaved stereo pending input frames
    overlap: Vec<f32>,
    in_pos: f64,
}

impl WsolaStretcher {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.clamp(8_000, 192_000) as f32;
        let mut window_frames = (sr * 0.040).round() as usize;
        if window_frames % 2 != 0 {
            window_frames += 1;
        }
        window_frames = window_frames.max(256);
        let hop_out = window_frames / 2;
        let search_radius = ((sr * 0.010).round() as usize).max(32);

        let hann = (0..window_frames)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / window_frames as f32).cos()))
            .collect();

        Self {
            window_frames,
            hop_out,
            search_radius,
            hann,
            buf: Vec::new(),
            overlap: vec![0.0; hop_out * 2],
            in_pos: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.buf.clear();
        self.overlap.fill(0.0);
        self.in_pos = 0.0;
    }

    pub fn process(&mut self, input_stereo: &[f32], speed: f32, out_stereo: &mut Vec<f32>) {
        out_stereo.clear();
        let speed = speed.clamp(0.5, 2.0);
        if (speed - 1.0).abs() < 0.005 {
            if !self.buf.is_empty() {
                self.buf.clear();
                self.overlap.fill(0.0);
                self.in_pos = 0.0;
            }
            out_stereo.extend_from_slice(input_stereo);
            return;
        }

        self.buf.extend_from_slice(input_stereo);
        let avail_frames = self.buf.len() / 2;
        if avail_frames < self.window_frames + self.search_radius + 4 {
            return;
        }

        let max_start = avail_frames - self.window_frames;
        let mut consumed_until = 0usize;

        while (self.in_pos as usize) + self.search_radius <= max_start {
            let nominal = self.in_pos.round() as usize;
            let best = if consumed_until == 0 && nominal < self.search_radius {
                nominal.min(max_start)
            } else {
                self.find_best_offset(nominal, max_start)
            };

            // Emit hop_out frames by overlapping previous second half + new first half,
            // then store new second half for next hop. Normalize by Hann^0.5/sum cleanly:
            // Since consecutive Hann windows at 50% overlap sum cleanly to 1.0, weighting input
            // directly by Hann works cleanly without division!
            for i in 0..self.hop_out {
                let b_idx = (best + i) * 2;
                let w = self.hann[i];
                let o_idx = i * 2;
                out_stereo.push(self.overlap[o_idx] + self.buf[b_idx] * w);
                out_stereo.push(self.overlap[o_idx + 1] + self.buf[b_idx + 1] * w);

                let tail_i = i + self.hop_out;
                let t_idx = (best + tail_i) * 2;
                let tw = self.hann[tail_i];
                self.overlap[o_idx] = self.buf[t_idx] * tw;
                self.overlap[o_idx + 1] = self.buf[t_idx + 1] * tw;
            }

            self.in_pos += (self.hop_out as f64) * f64::from(speed);
            let safe_drop = (self.in_pos as usize).saturating_sub(self.search_radius + 2);
            consumed_until = safe_drop.min(max_start);
        }

        if consumed_until > 0 {
            self.buf.drain(..consumed_until * 2);
            self.in_pos -= consumed_until as f64;
        }
    }

    fn find_best_offset(&self, nominal: usize, max_start: usize) -> usize {
        let min_off = nominal.saturating_sub(self.search_radius);
        let max_off = (nominal + self.search_radius).min(max_start);
        if min_off >= max_off {
            return nominal.min(max_start);
        }

        // Correlate candidate first hop with buffered `overlap` tail from previous window.
        let mut best_off = nominal.min(max_off);
        let mut best_score = f32::NEG_INFINITY;
        let cmp_len = self.hop_out.min(self.overlap.len() / 2);

        for cand in min_off..=max_off {
            let mut dot = 0.0_f32;
            let mut norm_a = 1e-6_f32;
            let mut norm_b = 1e-6_f32;
            let mut i = 0;
            // Step by 4 frames for fast correlation without perceptible quality loss.
            while i < cmp_len {
                let o_idx = i * 2;
                let ov = self.overlap[o_idx] + self.overlap[o_idx + 1];
                let b_idx = (cand + i) * 2;
                let bv = self.buf[b_idx] + self.buf[b_idx + 1];
                dot += ov * bv;
                norm_a += ov * ov;
                norm_b += bv * bv;
                i += 4;
            }
            let score = dot / (norm_a * norm_b).sqrt();
            if score > best_score {
                best_score = score;
                best_off = cand;
            }
        }
        best_off
    }
}

/// Reads `REPLAYGAIN_TRACK_GAIN` / `REPLAYGAIN_TRACK_PEAK` tags and returns a safe linear multiplier.
pub fn extract_replaygain_linear(path: &Path) -> f32 {
    let Ok(tagged) = lofty::probe::Probe::open(path).and_then(|p| p.read()) else {
        return 1.0;
    };
    let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) else {
        return 1.0;
    };

    let gain_str = tag
        .get_string(&ItemKey::ReplayGainTrackGain)
        .or_else(|| tag.get_string(&ItemKey::Unknown("REPLAYGAIN_TRACK_GAIN".to_owned())))
        .or_else(|| tag.get_string(&ItemKey::Unknown("R128_TRACK_GAIN".to_owned())));

    let Some(raw_db) = gain_str.and_then(parse_db_value) else {
        return 1.0;
    };

    let mut linear = 10.0_f32.powf(raw_db.clamp(-18.0, 6.0) / 20.0);
    if let Some(peak_str) = tag
        .get_string(&ItemKey::ReplayGainTrackPeak)
        .or_else(|| tag.get_string(&ItemKey::Unknown("REPLAYGAIN_TRACK_PEAK".to_owned())))
        && let Ok(peak) = peak_str.trim().parse::<f32>()
        && peak > 0.01
    {
        linear = linear.min(1.0 / peak);
    }

    linear.clamp(0.1, 2.0)
}

fn parse_db_value(raw: &str) -> Option<f32> {
    let cleaned = raw
        .trim()
        .trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.' && c != '-' && c != '+')
        .trim();
    cleaned.parse::<f32>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaking_eq_boosts_target_band_and_magnitude_curve_matches() {
        let mut gains = [0.0_f32; EQ_BANDS];
        gains[5] = 6.0; // 1000 Hz

        let db_1k = magnitude_db_at(1000.0, 48_000.0, &gains, 0.0);
        let db_62 = magnitude_db_at(62.0, 48_000.0, &gains, 0.0);
        assert!((db_1k - 6.0).abs() < 0.25, "expected ~6dB at 1kHz, got {db_1k}");
        assert!(db_62.abs() < 0.3, "expected ~0dB at 62Hz, got {db_62}");

        let flat_with_preamp = magnitude_db_at(500.0, 48_000.0, &[0.0; EQ_BANDS], -3.5);
        assert!((flat_with_preamp + 3.5).abs() < 0.01);

        let mut eq = StereoEq::new(48_000);
        eq.configure(48_000, &gains, 0.0);
        let mut peak = 0.0_f32;
        for n in 0..4800 {
            let x = (2.0 * PI * 1000.0 * n as f32 / 48_000.0).sin() * 0.25;
            let (l, _) = eq.process_frame(x, x);
            if n > 1000 {
                peak = peak.max(l.abs());
            }
        }
        assert!(peak > 0.45, "1kHz sine should gain ~2x amplitude, got peak {peak}");
    }

    #[test]
    fn soft_limiter_preserves_linear_region_and_caps_overload() {
        assert_eq!(soft_limit(0.5), 0.5);
        assert_eq!(soft_limit(-0.9), -0.9);
        let over = soft_limit(3.5);
        assert!(over > 0.92 && over < 1.0, "expected soft ceiling, got {over}");
        let neg_over = soft_limit(-4.0);
        assert!(neg_over < -0.92 && neg_over > -1.0);
    }

    #[test]
    fn wsola_stretcher_scales_duration_at_half_and_double_speed() {
        let sr = 48_000;
        let total_in_frames = 48_000;
        let mut input = Vec::with_capacity(total_in_frames * 2);
        for n in 0..total_in_frames {
            let s = (2.0 * PI * 220.0 * n as f32 / sr as f32).sin() * 0.4;
            input.push(s);
            input.push(s);
        }

        let mut wsola_slow = WsolaStretcher::new(sr);
        let mut out_slow = Vec::new();
        wsola_slow.process(&input, 0.5, &mut out_slow);
        let slow_frames = out_slow.len() / 2;
        assert!(
            slow_frames > 85_000 && slow_frames < 100_000,
            "0.5x should ~double frame count, got {slow_frames}"
        );
        assert!(out_slow.iter().all(|s| s.is_finite() && s.abs() < 1.2));

        let mut wsola_fast = WsolaStretcher::new(sr);
        let mut out_fast = Vec::new();
        wsola_fast.process(&input, 2.0, &mut out_fast);
        let fast_frames = out_fast.len() / 2;
        assert!(
            fast_frames > 20_000 && fast_frames < 27_000,
            "2.0x should ~halve frame count, got {fast_frames}"
        );
        assert!(out_fast.iter().all(|s| s.is_finite() && s.abs() < 1.2));
    }

    #[test]
    fn parse_db_handles_standard_replaygain_formats() {
        assert_eq!(parse_db_value("-6.42 dB"), Some(-6.42));
        assert_eq!(parse_db_value("+1.5 dB"), Some(1.5));
        assert_eq!(parse_db_value("0"), Some(0.0));
        assert_eq!(parse_db_value("invalid"), None);
    }
}
