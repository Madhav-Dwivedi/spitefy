use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use spite_engine::dsp::{DspSettings, EqPreset};
use spite_visuals::backdrop::BackdropMode;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RendererMode {
    #[default]
    Wgpu,
    OpenGl,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub renderer: RendererMode,
    pub backdrop: BackdropMode,
    pub dark_mode: bool,
    pub soloist_cache_mb: u64,
    pub local_folders: Vec<PathBuf>,
    pub volume: u8,
    pub sidebar_collapsed: bool,
    pub right_drawer_open: bool,
    pub theme_id: String,
    pub use_dynamic_accent: bool,
    pub show_visualizer: bool,
    pub wasapi_loopback_visualizer: bool,
    pub close_to_tray: bool,
    pub minimize_to_tray: bool,
    pub global_hotkeys: bool,
    pub discord_rpc_enabled: bool,
    pub discord_client_id: String,
    pub listenbrainz_enabled: bool,
    pub lastfm_enabled: bool,
    pub audio_device_id: String,
    pub audio_device_name: String,
    pub dsp: DspSettings,
    pub custom_eq_presets: Vec<EqPreset>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            renderer: RendererMode::Wgpu,
            backdrop: BackdropMode::Mica,
            dark_mode: true,
            soloist_cache_mb: 1024,
            local_folders: Vec::new(),
            volume: 80,
            sidebar_collapsed: false,
            right_drawer_open: false,
            theme_id: "fluent-mica".to_owned(),
            use_dynamic_accent: true,
            show_visualizer: true,
            wasapi_loopback_visualizer: true,
            close_to_tray: true,
            minimize_to_tray: false,
            global_hotkeys: true,
            discord_rpc_enabled: false,
            discord_client_id: String::new(),
            listenbrainz_enabled: false,
            lastfm_enabled: false,
            audio_device_id: String::new(),
            audio_device_name: String::new(),
            dsp: DspSettings::default(),
            custom_eq_presets: Vec::new(),
        }
    }
}

pub fn data_dir() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("com", "spite-fy", "spite-fy") {
        return dirs.data_local_dir().to_path_buf();
    }
    std::env::temp_dir().join("spite-fy")
}

fn settings_path(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

pub fn load(dir: &Path) -> AppSettings {
    std::fs::read_to_string(settings_path(dir))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save(dir: &Path, settings: &AppSettings) {
    if let Err(err) = std::fs::create_dir_all(dir) {
        log::warn!("could not create settings directory: {err}");
        return;
    }
    match serde_json::to_string_pretty(settings) {
        Ok(json) => {
            if let Err(err) = std::fs::write(settings_path(dir), json) {
                log::warn!("could not write settings.json: {err}");
            }
        }
        Err(err) => log::warn!("could not serialize settings: {err}"),
    }
}
