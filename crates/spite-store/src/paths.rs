use std::path::PathBuf;

use directories::ProjectDirs;

/// Canonical application storage directories.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub soloist_root: PathBuf,
    pub db_path: PathBuf,
    pub settings_path: PathBuf,
    pub themes_dir: PathBuf,
}

impl AppPaths {
    /// Resolves OS-standard directories for `spitefy` and automatically performs
    /// a one-time, zero-loss migration from legacy `spite-fy` directories if present.
    pub fn discover() -> Result<Self, std::io::Error> {
        let proj = ProjectDirs::from("", "spitefy", "spitefy").ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "could not resolve OS application directories",
            )
        })?;
        let config_dir = proj.config_dir().to_path_buf();
        let data_dir = proj.data_local_dir().to_path_buf();
        let cache_dir = proj.cache_dir().to_path_buf();
        let paths = Self {
            logs_dir: data_dir.join("logs"),
            soloist_root: data_dir.join("soloist"),
            db_path: data_dir.join("spite_v2.db"),
            settings_path: config_dir.join("settings_v2.json"),
            themes_dir: data_dir.join("themes"),
            config_dir,
            data_dir,
            cache_dir,
        };
        if let Some(legacy_proj) = ProjectDirs::from("", "spite-fy", "spite-fy") {
            let legacy_config = legacy_proj.config_dir();
            let legacy_data = legacy_proj.data_local_dir();
            migrate_legacy_files(legacy_config, legacy_data, &paths);
        }
        Ok(paths)
    }

    /// Creates an isolated directory layout rooted at `root` (for tests and sandboxes).
    pub fn in_dir(root: PathBuf) -> Self {
        Self {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
            logs_dir: root.join("data").join("logs"),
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
        std::fs::create_dir_all(&self.logs_dir)?;
        std::fs::create_dir_all(&self.themes_dir)?;
        Ok(())
    }
}

fn migrate_legacy_files(
    legacy_config: &std::path::Path,
    legacy_data: &std::path::Path,
    target: &AppPaths,
) {
    if !target.settings_path.exists() {
        let src_settings = legacy_config.join("settings_v2.json");
        if src_settings.is_file() {
            if let Some(parent) = target.settings_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::copy(&src_settings, &target.settings_path);
        }
    }

    if !target.db_path.exists() {
        let src_db = legacy_data.join("spite_v2.db");
        if src_db.is_file() {
            if let Some(parent) = target.db_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::copy(&src_db, &target.db_path).is_ok() {
                for suffix in ["-wal", "-shm"] {
                    let src_sidecar = legacy_data.join(format!("spite_v2.db{suffix}"));
                    if src_sidecar.is_file() {
                        let dst_sidecar = target.data_dir.join(format!("spite_v2.db{suffix}"));
                        if !dst_sidecar.exists() {
                            let _ = std::fs::copy(&src_sidecar, &dst_sidecar);
                        }
                    }
                }
            }
        }
    }

    let _ = copy_dir_missing(&legacy_data.join("soloist"), &target.soloist_root);
    let _ = copy_dir_missing(&legacy_data.join("themes"), &target.themes_dir);
}

/// Recursively copies files from `src` into `dst` without overwriting any
/// existing destination files.
pub fn copy_dir_missing(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    if !src.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_missing(&src_path, &dst_path)?;
        } else if file_type.is_file() && !dst_path.exists() {
            let _ = std::fs::copy(&src_path, &dst_path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_legacy_files_without_overwriting_existing() {
        let base = std::env::temp_dir().join(format!("spitefy_mig_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let legacy_root = base.join("old");
        let new_root = base.join("new");
        let legacy = AppPaths::in_dir(legacy_root);
        let target = AppPaths::in_dir(new_root);

        legacy.ensure_dirs().unwrap();
        std::fs::create_dir_all(legacy.soloist_root.join("bin")).unwrap();
        std::fs::write(&legacy.settings_path, br#"{"theme_id":"midnight"}"#).unwrap();
        std::fs::write(&legacy.db_path, b"sqlite-legacy").unwrap();
        std::fs::write(legacy.soloist_root.join("bin").join("soloist.exe"), b"bin").unwrap();
        std::fs::write(legacy.themes_dir.join("custom.theme"), b"accent = #112233").unwrap();

        // Pre-populate one theme file in target to ensure it is NOT overwritten.
        target.ensure_dirs().unwrap();
        std::fs::write(target.themes_dir.join("custom.theme"), b"accent = #ffffff").unwrap();

        migrate_legacy_files(&legacy.config_dir, &legacy.data_dir, &target);

        assert_eq!(
            std::fs::read_to_string(&target.settings_path).unwrap(),
            r#"{"theme_id":"midnight"}"#
        );
        assert_eq!(std::fs::read(&target.db_path).unwrap(), b"sqlite-legacy");
        assert_eq!(
            std::fs::read(target.soloist_root.join("bin").join("soloist.exe")).unwrap(),
            b"bin"
        );
        assert_eq!(
            std::fs::read_to_string(target.themes_dir.join("custom.theme")).unwrap(),
            "accent = #ffffff"
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
