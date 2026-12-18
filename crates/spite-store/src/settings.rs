use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::db::StoreError;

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
}

fn default_true() -> bool {
    true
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
            theme_id: "apple-music".to_owned(),
            floating_player_bar: default_true(),
            dynamic_accent: default_true(),
            sidebar_collapsed: false,
            setup_completed: false,
        }
    }
}

impl AppSettings {
    pub fn load_or_default(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), StoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json.as_bytes())?;
        if std::fs::rename(&tmp, path).is_err() {
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }
            if let Err(err) = std::fs::rename(&tmp, path) {
                let _ = std::fs::remove_file(&tmp);
                return Err(StoreError::Io(err));
            }
        }
        Ok(())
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
            theme_id: "apple-music".into(),
            floating_player_bar: false,
            dynamic_accent: true,
            sidebar_collapsed: true,
            setup_completed: true,
        };
        original.save_atomic(&path).unwrap();
        let loaded = AppSettings::load_or_default(&path);
        assert_eq!(original, loaded);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
