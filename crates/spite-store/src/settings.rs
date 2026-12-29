use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::db::StoreError;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalEqSettings {
    pub enabled: bool,
    pub bands_db: [f32; 10],
    pub preamp_db: f32,
    pub replaygain_enabled: bool,
    pub preset: String,
}

impl Default for LocalEqSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            bands_db: [0.0; 10],
            preamp_db: 0.0,
            replaygain_enabled: false,
            preset: "flat".to_owned(),
        }
    }
}

/// User-facing application settings persisted atomically as human-readable JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub spotify_client_id: String,
    pub soloist_enabled: bool,
    pub soloist_cache_limit_mb: u64,
    pub audio_output_device_id: Option<String>,
    pub volume: u8,
    pub listenbrainz_username: String,
    pub theme_id: String,
    pub floating_player_bar: bool,
    pub dynamic_accent: bool,
    pub sidebar_collapsed: bool,
    pub setup_completed: bool,
    pub appearance_mode: String,
    pub react_to_cover: bool,
    pub accent_source: String,
    pub window_backdrop: String,
    pub renderer: String,
    pub player_bar_mode: String,
    pub sidebar_width: f32,
    pub pinned_playlists: Vec<String>,
    pub centered_search: bool,
    pub classic_titlebar: bool,
    pub bg_speed: f32,
    pub bg_brightness: f32,
    #[serde(default = "default_true")]
    pub autoplay_enabled: bool,
    #[serde(default)]
    pub discovery_popularity: String,
    #[serde(default = "default_recency_window")]
    pub discovery_recency_window: String,
    #[serde(default = "default_true")]
    pub reccobeats_enabled: bool,
    #[serde(default)]
    pub lastfm_api_key: String,
    #[serde(default)]
    pub close_to_tray: bool,
    #[serde(default)]
    pub discord_rpc_enabled: bool,
    #[serde(default)]
    pub scrobble_listenbrainz: bool,
    #[serde(default)]
    pub scrobble_lastfm: bool,
    #[serde(default)]
    pub discord_client_id: String,
    #[serde(default)]
    pub local_music_dirs: Vec<String>,
    #[serde(default = "default_true")]
    pub smtc_enabled: bool,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub last_update_check_epoch: u64,
    #[serde(default)]
    pub dismissed_update_tag: String,
    #[serde(default = "default_true")]
    pub release_radar_notifications: bool,
    #[serde(default)]
    pub keybindings: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub global_hotkeys: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub local_eq: LocalEqSettings,
    #[serde(default = "default_true")]
    pub gapless_playback: bool,
    #[serde(default)]
    pub crossfade_secs: u8,
    #[serde(default)]
    pub mono_audio: bool,
    #[serde(default = "default_normalization_level")]
    pub normalization_level: String,
    #[serde(default = "default_true")]
    pub allow_explicit: bool,
    #[serde(default = "default_true")]
    pub show_unavailable_tracks: bool,
    #[serde(default)]
    pub compact_track_rows: bool,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    #[serde(default)]
    pub track_change_notifications: bool,
    #[serde(default = "default_startup_mode")]
    pub startup_mode: String,
    #[serde(default = "default_proxy_mode")]
    pub proxy_mode: String,
    #[serde(default)]
    pub proxy_url: String,
}

fn default_true() -> bool {
    true
}

fn default_recency_window() -> String {
    "current".to_owned()
}

fn default_normalization_level() -> String {
    "normal".to_owned()
}

fn default_ui_scale() -> f32 {
    1.0
}

fn default_startup_mode() -> String {
    "off".to_owned()
}

fn default_proxy_mode() -> String {
    "system".to_owned()
}

/// Validates a proxy mode (`system`, `none`, `manual`) and URL (`http://`, `https://`, `socks5://`, `socks5h://`).
pub fn validate_proxy_config(mode: &str, url: &str) -> Result<(), String> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "system" | "none" => Ok(()),
        "manual" => {
            let trimmed = url.trim();
            if trimmed.is_empty() {
                return Err(
                    "Enter a proxy URL (e.g. http://127.0.0.1:8080 or socks5://127.0.0.1:1080)."
                        .to_owned(),
                );
            }
            let lower = trimmed.to_ascii_lowercase();
            let valid_scheme = lower.starts_with("http://")
                || lower.starts_with("https://")
                || lower.starts_with("socks5://")
                || lower.starts_with("socks5h://");
            if !valid_scheme {
                return Err(
                    "Proxy URL must start with http://, https://, socks5://, or socks5h://."
                        .to_owned(),
                );
            }
            if trimmed.chars().any(char::is_whitespace) {
                return Err("Proxy URL must not contain spaces.".to_owned());
            }
            let parsed = url::Url::parse(trimmed)
                .map_err(|err| format!("Invalid proxy URL: {err}"))?;
            if parsed.host_str().is_none_or(|h| h.is_empty()) {
                return Err("Proxy URL must include a valid host (e.g. 127.0.0.1:8080).".to_owned());
            }
            Ok(())
        }
        other => Err(format!("Unknown proxy mode '{other}'.")),
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            spotify_client_id: String::new(),
            soloist_enabled: true,
            soloist_cache_limit_mb: 2048,
            audio_output_device_id: None,
            volume: 85,
            listenbrainz_username: String::new(),
            theme_id: "spitefy".to_owned(),
            floating_player_bar: default_true(),
            dynamic_accent: default_true(),
            sidebar_collapsed: false,
            setup_completed: false,
            appearance_mode: "system".to_owned(),
            react_to_cover: default_true(),
            accent_source: "theme".to_owned(),
            window_backdrop: "none".to_owned(),
            renderer: "opengl".to_owned(),
            player_bar_mode: "theme".to_owned(),
            sidebar_width: 240.0,
            pinned_playlists: Vec::new(),
            centered_search: false,
            classic_titlebar: false,
            bg_speed: 1.0,
            bg_brightness: 1.0,
            autoplay_enabled: default_true(),
            discovery_popularity: "balanced".to_owned(),
            discovery_recency_window: default_recency_window(),
            reccobeats_enabled: default_true(),
            lastfm_api_key: String::new(),
            close_to_tray: false,
            discord_rpc_enabled: false,
            scrobble_listenbrainz: false,
            scrobble_lastfm: false,
            discord_client_id: String::new(),
            local_music_dirs: Vec::new(),
            smtc_enabled: default_true(),
            auto_check_updates: default_true(),
            last_update_check_epoch: 0,
            dismissed_update_tag: String::new(),
            release_radar_notifications: default_true(),
            keybindings: std::collections::BTreeMap::new(),
            global_hotkeys: std::collections::BTreeMap::new(),
            local_eq: LocalEqSettings::default(),
            gapless_playback: default_true(),
            crossfade_secs: 0,
            mono_audio: false,
            normalization_level: default_normalization_level(),
            allow_explicit: default_true(),
            show_unavailable_tracks: default_true(),
            compact_track_rows: false,
            ui_scale: default_ui_scale(),
            track_change_notifications: false,
            startup_mode: default_startup_mode(),
            proxy_mode: default_proxy_mode(),
            proxy_url: String::new(),
        }
    }
}

impl AppSettings {
    pub fn load_or_default(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(raw) => match serde_json::from_str::<Self>(&raw) {
                Ok(parsed) => parsed,
                Err(err) => {
                    log::warn!(
                        "corrupt settings file at {}: {err}; backing up to .json.corrupt and using defaults",
                        path.display()
                    );
                    let backup = path.with_extension("json.corrupt");
                    if let Err(copy_err) = std::fs::copy(path, &backup) {
                        log::warn!("failed to back up corrupt settings file: {copy_err}");
                    }
                    Self::default()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(err) => {
                log::warn!("could not read settings file at {}: {err}", path.display());
                Self::default()
            }
        }
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), StoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("json.{}.{seq}.tmp", std::process::id()));
        {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(json.as_bytes())?;
            file.sync_all()?;
        }
        let mut last_err = None;
        for attempt in 0..5_u32 {
            match std::fs::rename(&tmp, path) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    last_err = Some(err);
                    if attempt < 4 {
                        std::thread::sleep(Duration::from_millis(10 * u64::from(attempt + 1)));
                    }
                }
            }
        }
        let _ = std::fs::remove_file(&tmp);
        Err(StoreError::Io(last_err.unwrap_or_else(|| {
            std::io::Error::other("atomic settings rename failed")
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_settings_atomically() {
        let dir = std::env::temp_dir().join(format!("spite_settings_rt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings_v2.json");

        let original = AppSettings {
            spotify_client_id: "0123456789abcdef0123456789abcdef".into(),
            soloist_enabled: true,
            soloist_cache_limit_mb: 4096,
            audio_output_device_id: Some("dev-1".into()),
            volume: 72,
            listenbrainz_username: "listener".into(),
            theme_id: "spitefy".into(),
            floating_player_bar: false,
            dynamic_accent: true,
            sidebar_collapsed: true,
            setup_completed: true,
            appearance_mode: "light".into(),
            react_to_cover: false,
            accent_source: "#1ed760".into(),
            window_backdrop: "mica".into(),
            renderer: "wgpu".into(),
            player_bar_mode: "floating".into(),
            sidebar_width: 276.0,
            pinned_playlists: vec!["pl1".into(), "pl2".into()],
            centered_search: true,
            classic_titlebar: true,
            bg_speed: 1.25,
            bg_brightness: 0.9,
            autoplay_enabled: false,
            discovery_popularity: "deep".into(),
            discovery_recency_window: "balanced".into(),
            reccobeats_enabled: false,
            lastfm_api_key: "abc".into(),
            close_to_tray: true,
            discord_rpc_enabled: true,
            scrobble_listenbrainz: true,
            scrobble_lastfm: true,
            discord_client_id: "1346782940123456789".into(),
            local_music_dirs: vec![r"C:\Music".into()],
            smtc_enabled: false,
            auto_check_updates: false,
            last_update_check_epoch: 1700000000,
            dismissed_update_tag: "v0.3.0".into(),
            release_radar_notifications: false,
            keybindings: std::collections::BTreeMap::new(),
            global_hotkeys: std::collections::BTreeMap::new(),
            local_eq: LocalEqSettings::default(),
            gapless_playback: false,
            crossfade_secs: 4,
            mono_audio: true,
            normalization_level: "loud".into(),
            allow_explicit: false,
            show_unavailable_tracks: false,
            compact_track_rows: true,
            ui_scale: 1.1,
            track_change_notifications: true,
            startup_mode: "minimized".into(),
            proxy_mode: "manual".into(),
            proxy_url: "socks5://127.0.0.1:1080".into(),
        };
        original.save_atomic(&path).unwrap();
        let loaded = AppSettings::load_or_default(&path);
        assert_eq!(original, loaded);

        // Overwrite existing file atomically without deleting target beforehand.
        let mut updated = original.clone();
        updated.volume = 50;
        updated.autoplay_enabled = true;
        updated.save_atomic(&path).unwrap();
        let reloaded = AppSettings::load_or_default(&path);
        assert_eq!(updated, reloaded);

        // Corrupt settings file logs a warning, backs up to .json.corrupt, and returns defaults.
        std::fs::write(&path, "{not valid json").unwrap();
        let fallback = AppSettings::load_or_default(&path);
        assert_eq!(fallback, AppSettings::default());
        assert!(path.with_extension("json.corrupt").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_proxy_configs() {
        assert!(validate_proxy_config("system", "").is_ok());
        assert!(validate_proxy_config("none", "").is_ok());
        assert!(validate_proxy_config("manual", "http://127.0.0.1:8080").is_ok());
        assert!(validate_proxy_config("manual", "socks5://127.0.0.1:1080").is_ok());
        assert!(validate_proxy_config("manual", "").is_err());
        assert!(validate_proxy_config("manual", "ftp://127.0.0.1:21").is_err());
    }
}
