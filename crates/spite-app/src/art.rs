//! Perceptual album-art accent extraction and 64x64 blurred backdrop generation.

use egui::Color32;

pub const BACKDROP_SIZE: u32 = 64;

#[derive(Clone, Debug)]
pub struct ProcessedArt {
    /// 64x64 RGBA8 blurred and dark-tinted image ready for GPU backdrop upload.
    pub rgba_64x64: Vec<u8>,
    /// Perceptually lifted accent color suitable for dark UI controls and text.
    pub accent: Color32,
    /// Mean luminance of the cover in 0..=1.
    pub brightness: f32,
}

const READABLE_KNEE: f32 = 0.2;
const READABLE_CAP: f32 = 0.3;

pub fn idle() -> ProcessedArt {
    let n = BACKDROP_SIZE as usize;
    let mut rgba = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 / n as f32, y as f32 / n as f32);
            let r = 24.0 + 48.0 * (1.0 - fy) * fx;
            let g = 28.0 + 44.0 * fy;
            let b = 34.0 + 52.0 * fy * (1.0 - fx);
            rgba.extend_from_slice(&[r as u8, g as u8, b as u8, 255]);
        }
    }
    ProcessedArt {
        rgba_64x64: rgba,
        accent: Color32::from_rgb(30, 215, 96),
        brightness: 0.14,
    }
}

pub fn readable_dim(shown: f32) -> f32 {
    if !shown.is_finite() || shown <= READABLE_KNEE {
        return 1.0;
    }
    let room = READABLE_CAP - READABLE_KNEE;
    let eased = READABLE_KNEE + room * (1.0 - (-(shown - READABLE_KNEE) / room).exp());
    eased / shown
}

/// Extracts a legible accent color and generates a 64x64 smoothed backdrop texture from RGBA8 cover bytes.
pub fn process_cover_rgba(width: u32, height: u32, rgba: &[u8]) -> ProcessedArt {
    let size = BACKDROP_SIZE as usize;
    let total = size * size;
    if width == 0 || height == 0 || rgba.len() < (width as usize * height as usize * 4) {
        return ProcessedArt {
            rgba_64x64: vec![0; total * 4],
            accent: Color32::from_rgb(148, 152, 164),
            brightness: 0.0,
        };
    }

    // 1. Box-downsample to 64x64 for fast perceptual analysis and blur.
    let mut small = vec![0.0_f32; total * 4];
    for sy in 0..size {
        let y0 = (sy as u64 * height as u64 / size as u64) as u32;
        let y1 = (((sy as u64 + 1) * height as u64 / size as u64) as u32)
            .max(y0 + 1)
            .min(height);
        for sx in 0..size {
            let x0 = (sx as u64 * width as u64 / size as u64) as u32;
            let x1 = (((sx as u64 + 1) * width as u64 / size as u64) as u32)
                .max(x0 + 1)
                .min(width);
            let mut sum = [0.0_f32; 4];
            let mut count = 0.0_f32;
            for py in y0..y1 {
                for px in x0..x1 {
                    let idx = ((py * width + px) * 4) as usize;
                    let a = rgba[idx + 3] as f32 / 255.0;
                    sum[0] += rgba[idx] as f32 * a;
                    sum[1] += rgba[idx + 1] as f32 * a;
                    sum[2] += rgba[idx + 2] as f32 * a;
                    sum[3] += rgba[idx + 3] as f32;
                    count += 1.0;
                }
            }
            let out_idx = (sy * size + sx) * 4;
            if count > 0.0 {
                small[out_idx] = sum[0] / count;
                small[out_idx + 1] = sum[1] / count;
                small[out_idx + 2] = sum[2] / count;
                small[out_idx + 3] = 255.0;
            }
        }
    }

    // 2. Perceptual 12-hue-bucket accent extraction.
    const BINS: usize = 12;
    let mut bin_weight = [0.0_f32; BINS];
    let mut bin_rgb = [[0.0_f32; 3]; BINS];
    let mut total_vivid_weight = 0.0_f32;

    let mut total_luma = 0.0_f32;
    for px in small.as_chunks::<4>().0 {
        let r = px[0] / 255.0;
        let g = px[1] / 255.0;
        let b = px[2] / 255.0;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        total_luma += luma;

        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = max_c - min_c;
        if max_c < 0.08 || chroma < 0.06 {
            continue;
        }
        let sat = chroma / max_c;
        let luma_weight = 1.0 - (luma - 0.55).abs().min(0.55) * 1.1;
        let score = sat * chroma * luma_weight.max(0.15);
        if score < 0.025 {
            continue;
        }

        let hue = if (max_c - r).abs() < 1e-6 {
            ((g - b) / chroma).rem_euclid(6.0)
        } else if (max_c - g).abs() < 1e-6 {
            (b - r) / chroma + 2.0
        } else {
            (r - g) / chroma + 4.0
        };
        let bin = ((hue / 6.0) * BINS as f32).floor() as usize % BINS;
        bin_weight[bin] += score;
        bin_rgb[bin][0] += r * score;
        bin_rgb[bin][1] += g * score;
        bin_rgb[bin][2] += b * score;
        total_vivid_weight += score;
    }

    let mut is_grayscale = true;
    let mut raw_accent = [0.64_f32, 0.65, 0.68];

    if total_vivid_weight > 0.5
        && let Some((best_bin, &best_w)) = bin_weight
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
        && best_w > 0.02 * total_vivid_weight
    {
        is_grayscale = false;
        raw_accent = [
            bin_rgb[best_bin][0] / best_w,
            bin_rgb[best_bin][1] / best_w,
            bin_rgb[best_bin][2] / best_w,
        ];
    }

    // Lift accent luminance so it stays crisp and legible against dark UI surfaces (>=4.5:1).
    let accent_luma = 0.2126 * raw_accent[0] + 0.7152 * raw_accent[1] + 0.0722 * raw_accent[2];
    let min_luma = 0.42_f32;
    let lifted = if accent_luma < min_luma && accent_luma > 0.01 {
        let boost = (min_luma / accent_luma).min(3.5);
        [
            (raw_accent[0] * boost).min(1.0),
            (raw_accent[1] * boost).min(1.0),
            (raw_accent[2] * boost).min(1.0),
        ]
    } else if accent_luma <= 0.01 {
        [0.58, 0.60, 0.66]
    } else {
        raw_accent
    };

    let accent = Color32::from_rgb(
        (lifted[0] * 255.0).round() as u8,
        (lifted[1] * 255.0).round() as u8,
        (lifted[2] * 255.0).round() as u8,
    );

    // 3. Gently pull near-black areas toward the dimmed accent so dark covers bloom softly.
    if !is_grayscale {
        let tint = [
            raw_accent[0] * 110.0,
            raw_accent[1] * 110.0,
            raw_accent[2] * 110.0,
        ];
        for px in small.as_chunks_mut::<4>().0 {
            let luma = (0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]) / 255.0;
            let pull = (1.0 - luma * 2.2).clamp(0.0, 0.45);
            px[0] = px[0] * (1.0 - pull) + tint[0] * pull;
            px[1] = px[1] * (1.0 - pull) + tint[1] * pull;
            px[2] = px[2] * (1.0 - pull) + tint[2] * pull;
        }
    }

    // 4. Three-pass separable box blur (approximates smooth Gaussian blur over 64x64 buffer).
    let b1 = box_blur_rgba(&small, size, size, 3);
    let b2 = box_blur_rgba(&b1, size, size, 3);
    let blurred = box_blur_rgba(&b2, size, size, 3);
    let mut out = Vec::with_capacity(total * 4);
    for ch in blurred {
        out.push(ch.clamp(0.0, 255.0).round() as u8);
    }

    let brightness = (total_luma / total.max(1) as f32).clamp(0.0, 1.0);
    ProcessedArt {
        rgba_64x64: out,
        accent,
        brightness,
    }
}

fn box_blur_rgba(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    let span = (radius * 2 + 1) as f32;
    let mut tmp = vec![0.0_f32; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0_f32; 4];
            for dx in -(radius as isize)..=(radius as isize) {
                let sx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                let idx = (y * w + sx) * 4;
                acc[0] += src[idx];
                acc[1] += src[idx + 1];
                acc[2] += src[idx + 2];
                acc[3] += src[idx + 3];
            }
            let out_idx = (y * w + x) * 4;
            tmp[out_idx] = acc[0] / span;
            tmp[out_idx + 1] = acc[1] / span;
            tmp[out_idx + 2] = acc[2] / span;
            tmp[out_idx + 3] = acc[3] / span;
        }
    }

    let mut dst = vec![0.0_f32; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0_f32; 4];
            for dy in -(radius as isize)..=(radius as isize) {
                let sy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                let idx = (sy * w + x) * 4;
                acc[0] += tmp[idx];
                acc[1] += tmp[idx + 1];
                acc[2] += tmp[idx + 2];
                acc[3] += tmp[idx + 3];
            }
            let out_idx = (y * w + x) * 4;
            dst[out_idx] = acc[0] / span;
            dst[out_idx + 1] = acc[1] / span;
            dst[out_idx + 2] = acc[2] / span;
            dst[out_idx + 3] = acc[3] / span;
        }
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vivid_red_and_blue_covers_extract_matching_accents() {
        let mut red = vec![0_u8; 64 * 64 * 4];
        for px in red.as_chunks_mut::<4>().0 {
            px[0] = 220;
            px[1] = 35;
            px[2] = 45;
            px[3] = 255;
        }
        let art_r = process_cover_rgba(64, 64, &red);
        assert_eq!(art_r.rgba_64x64.len(), 64 * 64 * 4);
        assert!(art_r.accent.r() > 160);
        assert!(art_r.accent.r() > art_r.accent.b().saturating_add(70));

        let mut blue = vec![0_u8; 64 * 64 * 4];
        for px in blue.as_chunks_mut::<4>().0 {
            px[0] = 30;
            px[1] = 90;
            px[2] = 235;
            px[3] = 255;
        }
        let art_b = process_cover_rgba(64, 64, &blue);
        assert_eq!(art_b.rgba_64x64.len(), 64 * 64 * 4);
        assert!(art_b.accent.b() > art_b.accent.r().saturating_add(70));
    }
}
