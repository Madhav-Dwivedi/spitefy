use std::path::PathBuf;

use directories::ProjectDirs;

/// Canonical application storage directories.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub soloist_root: PathBuf,
    pub db_path: PathBuf,
    pub settings_path: PathBuf,
    pub themes_dir: PathBuf,
}

impl AppPaths {
    /// Resolves OS-standard directories while keeping v1's Soloist directory
    /// (`%LOCALAPPDATA%\spite-fy\spite-fy\data\soloist` on Windows) so existing
    /// Soloist binaries and Connect pairings continue working seamlessly.
    pub fn discover() -> Result<Self, std::io::Error> {
        let proj = ProjectDirs::from("", "spite-fy", "spite-fy").ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "could not resolve OS application directories",
            )
        })?;
        let config_dir = proj.config_dir().to_path_buf();
        let data_dir = proj.data_local_dir().to_path_buf();
        let cache_dir = proj.cache_dir().to_path_buf();
        Ok(Self {
            soloist_root: data_dir.join("soloist"),
            db_path: data_dir.join("spite_v2.db"),
            settings_path: config_dir.join("settings_v2.json"),
            themes_dir: data_dir.join("themes"),
            config_dir,
            data_dir,
            cache_dir,
        })
    }

    /// Creates an isolated directory layout rooted at `root` (for tests and sandboxes).
    pub fn in_dir(root: PathBuf) -> Self {
        Self {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
            soloist_root: root.join("data").join("soloist"),
            db_path: root.join("data").join("spite_v2.db"),
            settings_path: root.join("config").join("settings_v2.json"),
            themes_dir: root.join("data").join("themes"),
        }
    }

    pub fn ensure_dirs(&self) -> Result<(), std::io::Error> {
        std::fs::create_dir_all(&self.config_dir)?;
        std::fs::create_dir_all(&self.data_dir)?;
        std::fs::create_dir_all(&self.cache_dir)?;
        std::fs::create_dir_all(&self.themes_dir)?;
        Ok(())
    }
}
