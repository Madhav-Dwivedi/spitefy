//! Data-driven JSON theme presets for spite-fy (MIT).

use std::path::Path;

use egui::Color32;
use serde::{Deserialize, Serialize};

use crate::shader::BackdropStyle;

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
            dim: 0.24,
            warp_intensity: 0.0,
            alpha: 0.35,
            saturation: 1.15,
            contrast: 1.0,
            speed: 0.35,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct NowPlayingConfig {
    pub style: BackdropStyle,
    pub dim: f32,
    pub warp_intensity: f32,
    pub saturation: f32,
    pub contrast: f32,
    pub speed: f32,
    pub bass_reactivity: f32,
    pub spinning_record: bool,
    pub fullbleed_cover: bool,
}

impl Default for NowPlayingConfig {
    fn default() -> Self {
        Self {
            style: BackdropStyle::Kawarp,
            dim: 0.46,
            warp_intensity: 0.32,
            saturation: 1.35,
            contrast: 1.08,
            speed: 0.65,
            bass_reactivity: 0.35,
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
    pub bounce: bool,
    pub centered: bool,
}

impl Default for LyricsThemeConfig {
    fn default() -> Self {
        Self {
            font_size: 28.0,
            active_scale: 1.10,
            glow_strength: 0.65,
            bounce: true,
            centered: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PaletteConfig {
    pub default_accent: [u8; 3],
    pub corner_radius: f32,
    pub dark_surface_alpha: u8,
    pub light_surface_alpha: u8,
    pub visualizer_bars: bool,
}

impl Default for PaletteConfig {
    fn default() -> Self {
        Self {
            default_accent: [30, 215, 96],
            corner_radius: 10.0,
            dark_surface_alpha: 155,
            light_surface_alpha: 190,
            visualizer_bars: true,
        }
    }
}

impl PaletteConfig {
    pub fn default_accent_color(&self) -> Color32 {
        let [r, g, b] = self.default_accent;
        Color32::from_rgb(r, g, b)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemePreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub supports_mica: bool,
    pub browse_backdrop: BrowseBackdropConfig,
    pub now_playing: NowPlayingConfig,
    pub lyrics: LyricsThemeConfig,
    pub palette: PaletteConfig,
}

impl Default for ThemePreset {
    fn default() -> Self {
        Self {
            id: "fluent-mica".to_owned(),
            name: "Fluent (Mica)".to_owned(),
            description: String::new(),
            supports_mica: true,
            browse_backdrop: BrowseBackdropConfig::default(),
            now_playing: NowPlayingConfig::default(),
            lyrics: LyricsThemeConfig::default(),
            palette: PaletteConfig::default(),
        }
    }
}

const BUILTIN_THEME_SOURCES: &[&str] = &[
    include_str!("../../../themes/fluent-mica.json"),
    include_str!("../../../themes/apple-music.json"),
    include_str!("../../../themes/spicy.json"),
    include_str!("../../../themes/spinning-record.json"),
    include_str!("../../../themes/recover.json"),
];

pub fn builtin_presets() -> Vec<ThemePreset> {
    BUILTIN_THEME_SOURCES
        .iter()
        .filter_map(|raw| match serde_json::from_str::<ThemePreset>(raw) {
            Ok(preset) => Some(preset),
            Err(err) => {
                log::error!("invalid builtin theme JSON: {err}");
                None
            }
        })
        .collect()
}

/// Loads all builtin presets plus any valid `*.json` overrides/additions from `custom_dir`.
pub fn load_all_presets(custom_dir: &Path) -> Vec<ThemePreset> {
    let mut presets = builtin_presets();
    let mut index_by_id: std::collections::HashMap<String, usize> = presets
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.clone(), i))
        .collect();

    if let Ok(entries) = std::fs::read_dir(custom_dir) {
        let mut paths: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")))
            .collect();
        paths.sort();

        for path in paths {
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            match serde_json::from_str::<ThemePreset>(&raw) {
                Ok(preset) if !preset.id.trim().is_empty() => {
                    if let Some(&idx) = index_by_id.get(&preset.id) {
                        presets[idx] = preset;
                    } else {
                        index_by_id.insert(preset.id.clone(), presets.len());
                        presets.push(preset);
                    }
                }
                Ok(_) => log::warn!("ignoring custom theme with empty id: {}", path.display()),
                Err(err) => log::warn!("invalid custom theme {}: {err}", path.display()),
            }
        }
    }

    presets
}

pub fn find_preset<'a>(presets: &'a [ThemePreset], id: &str) -> &'a ThemePreset {
    presets
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| &presets[0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_five_builtin_themes_deserialize_with_unique_ids() {
        let presets = builtin_presets();
        assert_eq!(presets.len(), 5);
        let ids: HashSet<&str> = presets.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids.len(), 5);
        for expected in [
            "fluent-mica",
            "apple-music",
            "spicy",
            "spinning-record",
            "recover",
        ] {
            assert!(ids.contains(expected), "missing preset {expected}");
        }
    }
}
