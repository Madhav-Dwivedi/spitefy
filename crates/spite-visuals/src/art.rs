//! Perceptual album-art accent extraction and 64x64 blurred backdrop generation (MIT).

use egui::Color32;

pub const BACKDROP_SIZE: u32 = 64;

#[derive(Clone, Debug)]
pub struct ProcessedArt {
    /// 64x64 RGBA8 blurred and dark-tinted image ready for GPU backdrop upload.
    pub rgba_64x64: Vec<u8>,
    /// Perceptually lifted accent color suitable for dark UI controls/text.
    pub accent: Color32,
    /// Mean perceived luminance of the artwork (0.0..=1.0).
    pub brightness: f32,
}

/// Extracts a legible accent color and generates a 64x64 smoothed backdrop texture from RGBA8 cover bytes.
pub fn process_cover_rgba(width: u32, height: u32, rgba: &[u8]) -> ProcessedArt {
    let size = BACKDROP_SIZE as usize;
    let total = size * size;
    if width == 0 || height == 0 || rgba.len() < (width as usize * height as usize * 4) {
        return ProcessedArt {
            rgba_64x64: vec![0; total * 4],
            accent: Color32::from_rgb(148, 152, 164),
            brightness: 0.2,
        };
    }

    // 1. Box-downsample to 64x64 for fast perceptual analysis + blur.
    let mut small = vec![0.0_f32; total * 4];
    for sy in 0..size {
        let y0 = (sy as u64 * height as u64 / size as u64) as u32;
        let y1 = (((sy as u64 + 1) * height as u64 / size as u64) as u32).max(y0 + 1).min(height);
        for sx in 0..size {
            let x0 = (sx as u64 * width as u64 / size as u64) as u32;
            let x1 = (((sx as u64 + 1) * width as u64 / size as u64) as u32).max(x0 + 1).min(width);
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

    // 2. Perceptual hue-bucketed accent extraction.
    const BINS: usize = 12;
    let mut bin_weight = [0.0_f32; BINS];
    let mut bin_rgb = [[0.0_f32; 3]; BINS];
    let mut total_vivid_weight = 0.0_f32;
    let mut luma_sum = 0.0_f32;

    for px in small.chunks_exact(4) {
        let r = px[0] / 255.0;
        let g = px[1] / 255.0;
        let b = px[2] / 255.0;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        luma_sum += luma;

        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = max_c - min_c;
        if max_c < 0.08 || chroma < 0.06 {
            continue;
        }
        let sat = chroma / max_c;
        // Favor mid-bright vivid pixels over near-black or blown-out white noise.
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

    let brightness = (luma_sum / total as f32).clamp(0.0, 1.0);
    let mut is_grayscale = true;
    let mut raw_accent = [0.64_f32, 0.65, 0.68];

    if total_vivid_weight > 0.5 {
        if let Some((best_bin, &best_w)) = bin_weight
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
    }

    // Lift accent luminance for legible contrast against dark UI surfaces.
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

    // 3. Pull near-black regions softly toward dimmed accent (gives dark covers ambient glow).
    if !is_grayscale {
        let tint = [raw_accent[0] * 110.0, raw_accent[1] * 110.0, raw_accent[2] * 110.0];
        for px in small.chunks_exact_mut(4) {
            let luma = (0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]) / 255.0;
            let pull = (1.0 - luma * 2.2).clamp(0.0, 0.45);
            px[0] = px[0] * (1.0 - pull) + tint[0] * pull;
            px[1] = px[1] * (1.0 - pull) + tint[1] * pull;
            px[2] = px[2] * (1.0 - pull) + tint[2] * pull;
        }
    }

    // 4. Two-pass separable Gaussian blur (radius 6) over 64x64 buffer.
    let blurred = gaussian_blur_rgba(&small, size, size, 6);
    let mut out = Vec::with_capacity(total * 4);
    for ch in blurred {
        out.push(ch.clamp(0.0, 255.0).round() as u8);
    }

    ProcessedArt {
        rgba_64x64: out,
        accent,
        brightness,
    }
}

fn gaussian_blur_rgba(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    let sigma = (radius as f32) * 0.5;
    let mut kernel = Vec::with_capacity(radius * 2 + 1);
    let mut ksum = 0.0_f32;
    for i in -(radius as isize)..=(radius as isize) {
        let v = (-(i * i) as f32 / (2.0 * sigma * sigma)).exp();
        kernel.push(v);
        ksum += v;
    }
    for v in &mut kernel {
        *v /= ksum;
    }

    let mut tmp = vec![0.0_f32; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0_f32; 4];
            for (k_idx, &kw) in kernel.iter().enumerate() {
                let sx = (x as isize + k_idx as isize - radius as isize)
                    .clamp(0, w as isize - 1) as usize;
                let idx = (y * w + sx) * 4;
                acc[0] += src[idx] * kw;
                acc[1] += src[idx + 1] * kw;
                acc[2] += src[idx + 2] * kw;
                acc[3] += src[idx + 3] * kw;
            }
            let out_idx = (y * w + x) * 4;
            tmp[out_idx..out_idx + 4].copy_from_slice(&acc);
        }
    }

    let mut dst = vec![0.0_f32; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0_f32; 4];
            for (k_idx, &kw) in kernel.iter().enumerate() {
                let sy = (y as isize + k_idx as isize - radius as isize)
                    .clamp(0, h as isize - 1) as usize;
                let idx = (sy * w + x) * 4;
                acc[0] += tmp[idx] * kw;
                acc[1] += tmp[idx + 1] * kw;
                acc[2] += tmp[idx + 2] * kw;
                acc[3] += tmp[idx + 3] * kw;
            }
            let out_idx = (y * w + x) * 4;
            dst[out_idx..out_idx + 4].copy_from_slice(&acc);
        }
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vivid_red_cover_yields_reddish_accent() {
        let mut rgba = vec![0_u8; 64 * 64 * 4];
        for px in rgba.chunks_exact_mut(4) {
            px[0] = 220;
            px[1] = 35;
            px[2] = 45;
            px[3] = 255;
        }
        let art = process_cover_rgba(64, 64, &rgba);
        assert_eq!(art.rgba_64x64.len(), 64 * 64 * 4);
        assert!(art.accent.r() > 160);
        assert!(art.accent.r() > art.accent.g().saturating_add(80));
        assert!(art.accent.r() > art.accent.b().saturating_add(80));
    }

    #[test]
    fn monochrome_cover_yields_neutral_accent() {
        let mut rgba = vec![0_u8; 32 * 32 * 4];
        for (i, px) in rgba.chunks_exact_mut(4).enumerate() {
            let v = ((i * 7) % 180 + 30) as u8;
            px[0] = v;
            px[1] = v;
            px[2] = v;
            px[3] = 255;
        }
        let art = process_cover_rgba(32, 32, &rgba);
        assert_eq!(art.rgba_64x64.len(), 64 * 64 * 4);
        let diff_rg = art.accent.r().abs_diff(art.accent.g());
        let diff_gb = art.accent.g().abs_diff(art.accent.b());
        assert!(diff_rg <= 12 && diff_gb <= 12);
    }
}
