use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncWriteExt;

use crate::process::{configure_hidden, configure_hidden_std};

const VAULT_SERVICE: &str = "spitefy";
const LEGACY_VAULT_SERVICE: &str = "spite-fy";
const VAULT_USER: &str = "soloist-api-key";

/// Official Spotify Soloist archive specification for the current platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlatformBuild {
    pub url: &'static str,
    pub binary_name: &'static str,
}

/// Official Spotify CDN download specification for this platform, or `None`
/// when Spotify does not publish a Soloist build for this target.
pub const fn platform_build() -> Option<PlatformBuild> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        Some(PlatformBuild {
            url: "https://soloist-builds.spotifycdn.com/soloist_release_windows_x86_64.zip",
            binary_name: "soloist.exe",
        })
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some(PlatformBuild {
            url: "https://soloist-builds.spotifycdn.com/soloist_release_osx_arm64.tar.gz",
            binary_name: "soloist",
        })
    }
    #[cfg(not(any(
        all(windows, target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
    )))]
    {
        None
    }
}

fn vault() -> Result<keyring::Entry, String> {
    vault_for(VAULT_SERVICE)
}

fn legacy_vault() -> Result<keyring::Entry, String> {
    vault_for(LEGACY_VAULT_SERVICE)
}

fn vault_for(service: &str) -> Result<keyring::Entry, String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        keyring::Entry::new(service, VAULT_USER)
            .map_err(|_| "native credential store unavailable".to_owned())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = service;
        Err("native credential store unavailable on this platform".to_owned())
    }
}

/// Abstraction over the Soloist API key secret store so tests can run
/// without reading or mutating the developer's live OS credential store.
pub(crate) trait KeyVault: Send + Sync {
    fn load(&self) -> Result<Option<String>, String>;
    fn save(&self, key: &str) -> Result<(), String>;
    fn erase(&self) -> Result<(), String>;
}

pub(crate) struct OsKeyringVault;

impl KeyVault for OsKeyringVault {
    fn load(&self) -> Result<Option<String>, String> {
        load_api_key_sync()
    }

    fn save(&self, key: &str) -> Result<(), String> {
        save_api_key_sync(key)
    }

    fn erase(&self) -> Result<(), String> {
        erase_api_key_sync()
    }
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryKeyVault {
    secret: parking_lot::Mutex<Option<String>>,
}

#[cfg(test)]
impl KeyVault for MemoryKeyVault {
    fn load(&self) -> Result<Option<String>, String> {
        Ok(self.secret.lock().clone())
    }

    fn save(&self, key: &str) -> Result<(), String> {
        *self.secret.lock() = Some(key.to_owned());
        Ok(())
    }

    fn erase(&self) -> Result<(), String> {
        *self.secret.lock() = None;
        Ok(())
    }
}

pub(crate) fn load_api_key_sync() -> Result<Option<String>, String> {
    match vault()?.get_password() {
        Ok(key) if !key.trim().is_empty() => Ok(Some(key)),
        Ok(_) | Err(keyring::Error::NoEntry) => match legacy_vault()?.get_password() {
            Ok(key) if !key.trim().is_empty() => {
                let _ = vault().and_then(|v| v.set_password(&key).map_err(|_| String::new()));
                Ok(Some(key))
            }
            Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err("could not read the stored Soloist API key".to_owned()),
        },
        Err(_) => Err("could not read the stored Soloist API key".to_owned()),
    }
}

pub(crate) fn save_api_key_sync(key: &str) -> Result<(), String> {
    vault()?
        .set_password(key)
        .map_err(|_| "could not save the Soloist API key to the system credential store".to_owned())
}

pub(crate) fn erase_api_key_sync() -> Result<(), String> {
    if let Ok(legacy) = legacy_vault() {
        let _ = legacy.delete_credential();
    }
    match vault()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err("could not remove the stored Soloist API key".to_owned()),
    }
}

pub(crate) async fn vault_blocking<T: Send + 'static>(
    join_error: &'static str,
    op: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(op)
        .await
        .map_err(|_| join_error.to_owned())?
}

#[cfg(windows)]
pub fn extract_binary_from_archive(
    archive_bytes: &[u8],
    binary_name: &str,
    dest: &Path,
) -> Result<(), String> {
    let cursor = std::io::Cursor::new(archive_bytes);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|e| format!("could not open Spotify Soloist zip archive: {e}"))?;
    let mut found = None;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("could not read archive entry: {e}"))?;
        let name = entry.name().rsplit(['/', '\\']).next().unwrap_or("");
        if name.eq_ignore_ascii_case(binary_name) && !entry.is_dir() {
            found = Some(i);
            break;
        }
    }
    let index =
        found.ok_or_else(|| format!("Spotify Soloist archive did not contain {binary_name}"))?;
    let mut entry = archive
        .by_index(index)
        .map_err(|e| format!("could not open {binary_name} in archive: {e}"))?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create Soloist directory: {e}"))?;
    }
    let tmp = unique_temp_path(dest);
    let mut file = std::fs::File::create(&tmp)
        .map_err(|e| format!("could not write temporary Soloist binary: {e}"))?;
    let copy_res = std::io::copy(&mut entry, &mut file).and_then(|n| file.flush().map(|()| n));
    drop(file);
    let written = match copy_res {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("could not extract Soloist binary: {e}"));
        }
    };
    if written == 0 {
        let _ = std::fs::remove_file(&tmp);
        return Err("Extracted Soloist binary was empty".to_owned());
    }
    replace_file(&tmp, dest)
}

#[cfg(not(windows))]
pub fn extract_binary_from_archive(
    archive_bytes: &[u8],
    binary_name: &str,
    dest: &Path,
) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let gz = flate2::read::GzDecoder::new(std::io::Cursor::new(archive_bytes));
    let mut archive = tar::Archive::new(gz);
    let entries = archive
        .entries()
        .map_err(|e| format!("could not read Spotify Soloist tar archive: {e}"))?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create Soloist directory: {e}"))?;
    }
    let tmp = unique_temp_path(dest);
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("could not read archive entry: {e}"))?;
        let matches = {
            let path = entry
                .path()
                .map_err(|e| format!("could not read entry path: {e}"))?;
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == binary_name)
        };
        if !matches || !entry.header().entry_type().is_file() {
            continue;
        }
        let mut file = std::fs::File::create(&tmp)
            .map_err(|e| format!("could not write temporary Soloist binary: {e}"))?;
        let copy_res = std::io::copy(&mut entry, &mut file).and_then(|n| file.flush().map(|()| n));
        drop(file);
        let written = match copy_res {
            Ok(n) => n,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("could not extract Soloist binary: {e}"));
            }
        };
        if written == 0 {
            let _ = std::fs::remove_file(&tmp);
            return Err("Extracted Soloist binary was empty".to_owned());
        }
        if let Err(e) = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("could not mark Soloist executable: {e}"));
        }
        return replace_file(&tmp, dest);
    }
    Err(format!(
        "Spotify Soloist archive did not contain {binary_name}"
    ))
}

fn unique_temp_path(dest: &Path) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let stem = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("soloist");
    dest.with_file_name(format!("{stem}.{pid}.{seq}.new"))
}

fn replace_file(tmp: &Path, dest: &Path) -> Result<(), String> {
    match std::fs::rename(tmp, dest) {
        Ok(()) => Ok(()),
        Err(_) => {
            if dest.exists() {
                let _ = std::fs::remove_file(dest);
            }
            std::fs::rename(tmp, dest).map_err(|e| {
                let _ = std::fs::remove_file(tmp);
                format!("could not install Soloist binary: {e}")
            })
        }
    }
}

/// Probes `soloist --version` synchronously on startup or after install.
pub fn probe_version_sync(binary: &Path) -> Option<String> {
    if !binary.is_file() {
        return None;
    }
    let mut cmd = std::process::Command::new(binary);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    configure_hidden_std(&mut cmd);
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    let line = raw.lines().next()?.trim();
    if line.is_empty() {
        None
    } else {
        Some(line.to_owned())
    }
}

/// Runs `soloist setup-api-key --data-dir <data_dir>` piping the API key via
/// stdin so it never appears in process command lines or logs.
pub(crate) async fn apply_api_key_to_data_dir(
    binary: &Path,
    data_dir: &Path,
    marker: &Path,
    api_key: &str,
) -> Result<(), String> {
    tokio::fs::create_dir_all(data_dir)
        .await
        .map_err(|e| format!("could not create Soloist data directory: {e}"))?;
    let mut cmd = tokio::process::Command::new(binary);
    cmd.arg("setup-api-key")
        .arg("--data-dir")
        .arg(data_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    configure_hidden(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("could not start Soloist to save the API key: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let mut payload = String::with_capacity(api_key.len() + 1);
        payload.push_str(api_key);
        payload.push('\n');
        stdin
            .write_all(payload.as_bytes())
            .await
            .map_err(|e| format!("could not pass API key to Soloist: {e}"))?;
        let _ = stdin.shutdown().await;
    }
    let output = tokio::time::timeout(Duration::from_secs(15), child.wait_with_output())
        .await
        .map_err(|_| "Timed out while configuring Spotify Soloist API key.".to_owned())?
        .map_err(|e| format!("could not finish Soloist API key setup: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("Soloist rejected the API key");
        return Err(format!("Soloist API key setup failed: {}", detail.trim()));
    }
    let _ = tokio::fs::write(marker, b"1").await;
    Ok(())
}

pub(crate) fn response_release_tag(response: &reqwest::Response) -> Option<String> {
    if let Some(etag) = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(format!("etag:{etag}"));
    }
    response
        .headers()
        .get(reqwest::header::LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|lm| format!("lm:{lm}"))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::Cursor;
    use zip::write::SimpleFileOptions;

    #[test]
    fn extracts_binary_from_synthetic_zip() {
        let tmp_dir =
            std::env::temp_dir().join(format!("spite_soloist_extract_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let mut buf = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buf);
            writer
                .start_file("nested/soloist.exe", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"MZ_FAKE_BINARY").unwrap();
            writer.finish().unwrap();
        }
        let dest = tmp_dir.join("bin").join("soloist.exe");
        extract_binary_from_archive(&buf.into_inner(), "soloist.exe", &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"MZ_FAKE_BINARY");
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
