use std::path::Path;

use egui::{Color32, CornerRadius, Margin, Stroke, Visuals, vec2};
use serde::{Deserialize, Serialize};

use crate::backdrop::BackdropStyle;
use crate::fonts;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowseBackdropConfig {
    pub style: BackdropStyle,
    pub dim: f32,
    pub warp_intensity: f32,
    pub alpha: f32,
    pub saturation: f32,
    pub contrast: f32,
    pub speed: f32,
}

impl Default for BrowseBackdropConfig {
    fn default() -> Self {
        Self {
            style: BackdropStyle::AccentGradient,
            dim: 0.16,
            warp_intensity: 0.0,
            alpha: 0.14,
            saturation: 1.05,
            contrast: 1.0,
            speed: 0.25,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct NowPlayingStageConfig {
    pub style: BackdropStyle,
    pub dim: f32,
    pub warp_intensity: f32,
    pub saturation: f32,
    pub contrast: f32,
    pub speed: f32,
    pub spinning_record: bool,
    pub fullbleed_cover: bool,
}

impl Default for NowPlayingStageConfig {
    fn default() -> Self {
        Self {
            style: BackdropStyle::Kawarp,
            dim: 0.48,
            warp_intensity: 0.34,
            saturation: 1.38,
            contrast: 1.10,
            speed: 0.55,
            spinning_record: false,
            fullbleed_cover: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LyricsThemeConfig {
    pub font_size: f32,
    pub active_scale: f32,
    pub glow_strength: f32,
    pub centered: bool,
}

impl Default for LyricsThemeConfig {
    fn default() -> Self {
        Self {
            font_size: 29.0,
            active_scale: 1.10,
            glow_strength: 0.0,
            centered: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemePaletteConfig {
    pub default_accent: [u8; 3],
    pub corner_radius: f32,
    pub dark_surface_alpha: u8,
}

impl Default for ThemePaletteConfig {
    fn default() -> Self {
        Self {
            default_accent: [30, 215, 96],
            corner_radius: 10.0,
            dark_surface_alpha: 205,
        }
    }
}

impl ThemePaletteConfig {
    pub fn default_accent_color(&self) -> Color32 {
        Color32::from_rgb(
            self.default_accent[0],
            self.default_accent[1],
            self.default_accent[2],
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemePreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub translucent_surfaces: bool,
    pub browse_backdrop: BrowseBackdropConfig,
    pub now_playing: NowPlayingStageConfig,
    pub lyrics: LyricsThemeConfig,
    pub palette: ThemePaletteConfig,
}

impl Default for ThemePreset {
    fn default() -> Self {
        Self::apple_music()
    }
}

impl ThemePreset {
    pub fn obsidian() -> Self {
        Self {
            id: "obsidian".to_owned(),
            name: "Obsidian".to_owned(),
            description: "Calm studio graphite surfaces with subtle album-accent wash.".to_owned(),
            translucent_surfaces: false,
            browse_backdrop: BrowseBackdropConfig {
                style: BackdropStyle::AccentGradient,
                dim: 0.16,
                warp_intensity: 0.0,
                alpha: 0.22,
                saturation: 1.05,
                contrast: 1.0,
                speed: 0.25,
            },
            now_playing: NowPlayingStageConfig {
                style: BackdropStyle::Kawarp,
                dim: 0.46,
                warp_intensity: 0.30,
                saturation: 1.32,
                contrast: 1.08,
                speed: 0.55,
                spinning_record: false,
                fullbleed_cover: false,
            },
            lyrics: LyricsThemeConfig {
                font_size: 28.0,
                active_scale: 1.09,
                glow_strength: 0.0,
                centered: false,
            },
            palette: ThemePaletteConfig {
                default_accent: [30, 215, 96],
                corner_radius: 10.0,
                dark_surface_alpha: 255,
            },
        }
    }

    pub fn apple_music() -> Self {
        Self {
            id: "apple-music".to_owned(),
            name: "Apple Music".to_owned(),
            description: "Slow-drifting album-art mesh gradient with bold left-aligned karaoke lyrics.".to_owned(),
            translucent_surfaces: true,
            browse_backdrop: BrowseBackdropConfig {
                style: BackdropStyle::Kawarp,
                dim: 0.18,
                warp_intensity: 0.16,
                alpha: 0.44,
                saturation: 1.24,
                contrast: 1.04,
                speed: 0.28,
            },
            now_playing: NowPlayingStageConfig {
                style: BackdropStyle::Kawarp,
                dim: 0.52,
                warp_intensity: 0.42,
                saturation: 1.48,
                contrast: 1.12,
                speed: 0.55,
                spinning_record: false,
                fullbleed_cover: false,
            },
            lyrics: LyricsThemeConfig {
                font_size: 30.0,
                active_scale: 1.10,
                glow_strength: 0.0,
                centered: false,
            },
            palette: ThemePaletteConfig {
                default_accent: [250, 72, 102],
                corner_radius: 12.0,
                dark_surface_alpha: 196,
            },
        }
    }

    pub fn spicy() -> Self {
        Self {
            id: "spicy".to_owned(),
            name: "Spicy".to_owned(),
            description: "High-saturation animated backdrop with centered stage karaoke lyrics.".to_owned(),
            translucent_surfaces: true,
            browse_backdrop: BrowseBackdropConfig {
                style: BackdropStyle::Kawarp,
                dim: 0.22,
                warp_intensity: 0.28,
                alpha: 0.50,
                saturation: 1.42,
                contrast: 1.10,
                speed: 0.55,
            },
            now_playing: NowPlayingStageConfig {
                style: BackdropStyle::Kawarp,
                dim: 0.56,
                warp_intensity: 0.58,
                saturation: 1.65,
                contrast: 1.18,
                speed: 0.92,
                spinning_record: false,
                fullbleed_cover: false,
            },
            lyrics: LyricsThemeConfig {
                font_size: 30.0,
                active_scale: 1.12,
                glow_strength: 0.25,
                centered: true,
            },
            palette: ThemePaletteConfig {
                default_accent: [255, 118, 56],
                corner_radius: 12.0,
                dark_surface_alpha: 184,
            },
        }
    }

    pub fn recover() -> Self {
        Self {
            id: "recover".to_owned(),
            name: "reCover".to_owned(),
            description: "Full-bleed crisp album artwork behind a cinematic dark scrim with sharp lyrics.".to_owned(),
            translucent_surfaces: true,
            browse_backdrop: BrowseBackdropConfig {
                style: BackdropStyle::CoverStatic,
                dim: 0.16,
                warp_intensity: 0.0,
                alpha: 0.40,
                saturation: 1.06,
                contrast: 1.04,
                speed: 0.0,
            },
            now_playing: NowPlayingStageConfig {
                style: BackdropStyle::CoverFullbleed,
                dim: 0.34,
                warp_intensity: 0.0,
                saturation: 1.12,
                contrast: 1.08,
                speed: 0.0,
                spinning_record: false,
                fullbleed_cover: true,
            },
            lyrics: LyricsThemeConfig {
                font_size: 30.0,
                active_scale: 1.08,
                glow_strength: 0.0,
                centered: false,
            },
            palette: ThemePaletteConfig {
                default_accent: [156, 207, 216],
                corner_radius: 8.0,
                dark_surface_alpha: 198,
            },
        }
    }

    pub fn spinning_record() -> Self {
        Self {
            id: "spinning-record".to_owned(),
            name: "Spinning Record".to_owned(),
            description: "Rotating vinyl turntable sleeve over warm ambient album lighting.".to_owned(),
            translucent_surfaces: true,
            browse_backdrop: BrowseBackdropConfig {
                style: BackdropStyle::CoverStatic,
                dim: 0.18,
                warp_intensity: 0.0,
                alpha: 0.42,
                saturation: 1.10,
                contrast: 1.04,
                speed: 0.0,
            },
            now_playing: NowPlayingStageConfig {
                style: BackdropStyle::Kawarp,
                dim: 0.42,
                warp_intensity: 0.24,
                saturation: 1.25,
                contrast: 1.10,
                speed: 0.35,
                spinning_record: true,
                fullbleed_cover: false,
            },
            lyrics: LyricsThemeConfig {
                font_size: 28.0,
                active_scale: 1.08,
                glow_strength: 0.0,
                centered: false,
            },
            palette: ThemePaletteConfig {
                default_accent: [235, 180, 92],
                corner_radius: 10.0,
                dark_surface_alpha: 194,
            },
        }
    }
}

pub fn builtin_presets() -> Vec<ThemePreset> {
    vec![
        ThemePreset::obsidian(),
        ThemePreset::apple_music(),
        ThemePreset::spicy(),
        ThemePreset::recover(),
        ThemePreset::spinning_record(),
    ]
}

pub fn load_presets(themes_dir: &Path) -> Vec<ThemePreset> {
    let mut list = builtin_presets();
    if let Ok(entries) = std::fs::read_dir(themes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&path)
                && let Ok(parsed) = serde_json::from_str::<ThemePreset>(&raw)
            {
                if let Some(slot) = list.iter_mut().find(|p| p.id == parsed.id) {
                    *slot = parsed;
                } else {
                    list.push(parsed);
                }
            }
        }
    }
    list
}

pub fn resolve_preset<'a>(presets: &'a [ThemePreset], id: &str) -> &'a ThemePreset {
    let canonical = match id.trim() {
        "" | "default" => "obsidian",
        other => other,
    };
    presets
        .iter()
        .find(|p| p.id == canonical)
        .or_else(|| presets.iter().find(|p| p.id == "apple-music"))
        .unwrap_or(&presets[0])
}

#[derive(Clone, Copy, Debug)]
pub struct ThemeTokens {
    pub accent: Color32,
    pub primary_btn_bg: Color32,
    pub primary_btn_fg: Color32,
    pub window_bg: Color32,
    pub sidebar_bg: Color32,
    pub titlebar_bg: Color32,
    pub card_bg: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub player_bar_bg: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub text_faint: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub corner_radius: f32,
}

#[cfg(test)]
pub fn contrast_fg_for(color: Color32) -> Color32 {
    let r = color.r() as f32 / 255.0;
    let g = color.g() as f32 / 255.0;
    let b = color.b() as f32 / 255.0;
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luma > 0.36 {
        Color32::from_rgb(17, 17, 19)
    } else {
        Color32::from_rgb(248, 248, 250)
    }
}

impl ThemeTokens {
    pub fn from_preset(preset: &ThemePreset, dynamic_accent: Option<Color32>) -> Self {
        let accent = dynamic_accent.unwrap_or_else(|| preset.palette.default_accent_color());
        let corner_radius = preset.palette.corner_radius.clamp(6.0, 16.0);
        let alpha = preset.palette.dark_surface_alpha.max(165);
        let translucent = preset.translucent_surfaces
            && preset.browse_backdrop.style != BackdropStyle::Solid;

        Self {
            accent,
            primary_btn_bg: Color32::from_rgb(237, 237, 239),
            primary_btn_fg: Color32::from_rgb(17, 17, 19),
            window_bg: if translucent {
                Color32::from_rgba_unmultiplied(15, 15, 18, alpha.saturating_sub(14))
            } else {
                Color32::from_rgb(13, 13, 15)
            },
            sidebar_bg: if translucent {
                Color32::from_rgba_unmultiplied(18, 18, 21, alpha)
            } else {
                Color32::from_rgb(18, 18, 21)
            },
            titlebar_bg: if translucent {
                Color32::from_rgba_unmultiplied(15, 15, 18, alpha.saturating_sub(4))
            } else {
                Color32::from_rgb(15, 15, 18)
            },
            card_bg: if translucent {
                Color32::from_rgba_unmultiplied(24, 24, 28, alpha.saturating_add(16))
            } else {
                Color32::from_rgb(23, 23, 27)
            },
            surface: if translucent {
                Color32::from_rgba_unmultiplied(30, 30, 35, alpha.saturating_add(24))
            } else {
                Color32::from_rgb(30, 30, 35)
            },
            surface_hover: if translucent {
                Color32::from_rgba_unmultiplied(43, 43, 49, alpha.saturating_add(34))
            } else {
                Color32::from_rgb(40, 40, 46)
            },
            player_bar_bg: if translucent {
                Color32::from_rgba_unmultiplied(20, 20, 24, alpha.saturating_add(36))
            } else {
                Color32::from_rgb(20, 20, 24)
            },
            border: Color32::from_rgba_unmultiplied(240, 240, 244, 18),
            border_strong: Color32::from_rgba_unmultiplied(240, 240, 244, 34),
            text: Color32::from_rgb(237, 237, 240),
            text_muted: Color32::from_rgb(160, 161, 168),
            text_faint: Color32::from_rgb(112, 114, 122),
            success: Color32::from_rgb(76, 195, 138),
            warning: Color32::from_rgb(229, 169, 60),
            danger: Color32::from_rgb(229, 72, 77),
            corner_radius,
        }
    }
}

pub fn apply_theme(ctx: &egui::Context, tokens: &ThemeTokens) {
    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.button_padding = vec2(12.0, 6.0);
    style.spacing.window_margin = Margin::same(16);
    style.spacing.interact_size = vec2(32.0, 28.0);

    let r = (tokens.corner_radius * 0.8).round() as u8;
    let mut vis = Visuals::dark();
    vis.override_text_color = Some(tokens.text);
    vis.panel_fill = tokens.window_bg;
    vis.window_fill = Color32::from_rgb(22, 22, 26);
    vis.window_stroke = Stroke::new(1.0, tokens.border_strong);
    vis.window_corner_radius = CornerRadius::same(12);
    vis.faint_bg_color = tokens.surface;
    vis.extreme_bg_color = Color32::from_rgb(12, 12, 14);
    vis.selection.bg_fill = Color32::from_rgba_unmultiplied(
        tokens.accent.r(),
        tokens.accent.g(),
        tokens.accent.b(),
        52,
    );
    vis.selection.stroke = Stroke::new(1.0, tokens.accent);
    vis.widgets.noninteractive.bg_fill = tokens.card_bg;
    vis.widgets.noninteractive.bg_stroke = Stroke::new(1.0, tokens.border);
    vis.widgets.noninteractive.fg_stroke = Stroke::new(1.0, tokens.text_muted);
    vis.widgets.noninteractive.corner_radius = CornerRadius::same(r);
    vis.widgets.inactive.bg_fill = tokens.surface;
    vis.widgets.inactive.bg_stroke = Stroke::new(1.0, tokens.border);
    vis.widgets.inactive.fg_stroke = Stroke::new(1.0, tokens.text);
    vis.widgets.inactive.corner_radius = CornerRadius::same(r);
    vis.widgets.hovered.bg_fill = tokens.surface_hover;
    vis.widgets.hovered.bg_stroke = Stroke::new(1.0, tokens.border_strong);
    vis.widgets.hovered.fg_stroke = Stroke::new(1.0, tokens.text);
    vis.widgets.hovered.corner_radius = CornerRadius::same(r);
    vis.widgets.active.bg_fill = tokens.surface_hover;
    vis.widgets.active.bg_stroke = Stroke::new(1.0, tokens.accent);
    vis.widgets.active.fg_stroke = Stroke::new(1.0, tokens.text);
    vis.widgets.active.corner_radius = CornerRadius::same(r);

    style.visuals = vis;
    ctx.set_global_style(style);
}

pub fn format_ms(ms: u32) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

pub fn status_pill(ui: &mut egui::Ui, label: &str, color: Color32) -> egui::Response {
    let bg = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 26);
    let border = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 110);
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(fonts::rich_semibold(label, 11.0, color));
        })
        .response
}

/// Official vector Spotify green emblem for required Spotify content attribution.
pub fn draw_spotify_mark(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let center = rect.center();
    let r = size * 0.5;
    painter.circle_filled(center, r, Color32::from_rgb(30, 215, 96));

    let dark = Color32::from_rgb(13, 13, 15);
    let stroke_w = (size * 0.11).max(1.2);
    for (y_off, half_w, arc) in [
        (-r * 0.24, r * 0.54, r * 0.12),
        (r * 0.04, r * 0.45, r * 0.10),
        (r * 0.30, r * 0.35, r * 0.08),
    ] {
        let mut pts = Vec::with_capacity(9);
        for step in 0..=8 {
            let t = (step as f32 / 8.0) * 2.0 - 1.0;
            let x = center.x + t * half_w;
            let y = center.y + y_off - (1.0 - t * t) * arc + t * (r * 0.05);
            pts.push(egui::pos2(x, y));
        }
        painter.add(egui::Shape::line(pts, Stroke::new(stroke_w, dark)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_builtin_and_legacy_presets() {
        let presets = builtin_presets();
        assert_eq!(resolve_preset(&presets, "default").id, "obsidian");
        assert_eq!(resolve_preset(&presets, "").id, "obsidian");
        assert_eq!(resolve_preset(&presets, "apple-music").id, "apple-music");
        assert_eq!(resolve_preset(&presets, "spicy").id, "spicy");
        assert_eq!(resolve_preset(&presets, "recover").id, "recover");
        assert_eq!(resolve_preset(&presets, "spinning-record").id, "spinning-record");
        assert_eq!(resolve_preset(&presets, "missing").id, "apple-music");
    }

    #[test]
    fn contrast_fg_picks_legible_ink() {
        let light_accent = Color32::from_rgb(30, 215, 96);
        assert_eq!(contrast_fg_for(light_accent), Color32::from_rgb(17, 17, 19));
        let dark_accent = Color32::from_rgb(40, 25, 110);
        assert_eq!(contrast_fg_for(dark_accent), Color32::from_rgb(248, 248, 250));
    }
}
