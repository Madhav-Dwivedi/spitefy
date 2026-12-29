//! In-app GitHub Releases updater for `spitefy` (Windows x64).
//!
//! Checks `Madhav-Dwivedi/spitefy` releases, compares semver tags, downloads the
//! Windows release archive + `SHA256SUMS.txt`, verifies the SHA-256 digest, and
//! stages a safe rename-in-place binary swap (`spitefy.exe` -> `spitefy.exe.old`).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::{ETAG, IF_NONE_MATCH};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/Madhav-Dwivedi/spitefy/releases/latest";
pub const UPDATE_CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: String,
    pub body_markdown: String,
    pub html_url: String,
    pub zip_url: String,
    pub zip_filename: String,
    pub checksums_url: Option<String>,
    pub published_at: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate {
        checked_at: u64,
    },
    Available(ReleaseInfo),
    Downloading {
        tag: String,
        received: u64,
        total: Option<u64>,
    },
    Verifying {
        tag: String,
    },
    ReadyToRestart {
        tag: String,
        relaunch_exe: PathBuf,
    },
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpToDate,
    NotModified,
    Available {
        release: Box<ReleaseInfo>,
        etag: Option<String>,
    },
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

pub fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Parses a `vX.Y.Z` or `X.Y.Z` semver string (ignoring any `-pre`/`+build` suffix).
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?.trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Returns `true` if `candidate` is strictly newer than `current` by semver.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

/// Parses a `SHA256SUMS.txt` manifest and extracts the expected 64-hex SHA-256 for `filename`.
pub fn parse_sha256sums(contents: &str, filename: &str) -> Option<String> {
    let target = filename.trim().to_ascii_lowercase();
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((hash, rest)) = trimmed.split_once(char::is_whitespace) else {
            continue;
        };
        let name = rest.trim().trim_start_matches('*').to_ascii_lowercase();
        let base = Path::new(&name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&name);
        if (name == target || base == target)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Computes the lowercase hex SHA-256 digest of a file on disk.
pub fn compute_file_sha256(path: &Path) -> Result<String, String> {
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<(), String> {
    let actual = compute_file_sha256(path)?;
    let expected = expected_hex.trim().to_ascii_lowercase();
    if actual != expected {
        return Err(format!(
            "SHA-256 checksum mismatch for {} (expected {expected}, got {actual})",
            path.display()
        ));
    }
    Ok(())
}

/// Checks GitHub Releases for a newer stable Windows x64 build.
pub async fn check_latest_release(
    http: &reqwest::Client,
    current_version: &str,
    etag: Option<&str>,
) -> Result<UpdateCheckOutcome, String> {
    check_latest_release_at(http, GITHUB_LATEST_RELEASE_URL, current_version, etag).await
}

pub(crate) async fn check_latest_release_at(
    http: &reqwest::Client,
    url: &str,
    current_version: &str,
    etag: Option<&str>,
) -> Result<UpdateCheckOutcome, String> {
    let mut req = http
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", format!("spitefy/{current_version}"))
        .timeout(Duration::from_secs(15));
    if let Some(tag) = etag.filter(|s| !s.trim().is_empty()) {
        req = req.header(IF_NONE_MATCH, tag);
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("failed to contact GitHub Releases: {e}"))?;

    if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(UpdateCheckOutcome::NotModified);
    }
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(UpdateCheckOutcome::UpToDate);
    }
    if !resp.status().is_success() {
        return Err(format!(
            "GitHub Releases returned HTTP {}",
            resp.status().as_u16()
        ));
    }

    let resp_etag = resp
        .headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let release: GhRelease = resp
        .json()
        .await
        .map_err(|e| format!("invalid GitHub release JSON: {e}"))?;

    if release.draft || release.prerelease || !is_newer_version(current_version, &release.tag_name) {
        return Ok(UpdateCheckOutcome::UpToDate);
    }

    let zip_asset = release
        .assets
        .iter()
        .find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.ends_with(".zip") && lower.contains("windows")
        })
        .ok_or_else(|| {
            format!(
                "Release {} does not contain a Windows x64 zip asset yet.",
                release.tag_name
            )
        })?;
    let checksums_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"));

    let version = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_owned();

    Ok(UpdateCheckOutcome::Available {
        release: Box::new(ReleaseInfo {
            tag: release.tag_name,
            version,
            body_markdown: release.body,
            html_url: release.html_url,
            zip_url: zip_asset.browser_download_url.clone(),
            zip_filename: zip_asset.name.clone(),
            checksums_url: checksums_asset.map(|a| a.browser_download_url.clone()),
            published_at: release.published_at,
        }),
        etag: resp_etag,
    })
}

/// Downloads the release zip + `SHA256SUMS.txt`, verifies integrity, extracts
/// `spitefy.exe` (and co-located `spite-cli.exe`), and performs a safe Windows
/// rename-in-place swap. Returns the path to relaunch.
fn is_safe_path_component(raw: &str) -> bool {
    if raw.is_empty() || raw.contains(['/', '\\', ':', '\0']) {
        return false;
    }
    let mut comps = Path::new(raw).components();
    matches!(comps.next(), Some(std::path::Component::Normal(_))) && comps.next().is_none()
}

fn is_trusted_github_download_url(raw: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(raw) else {
        return false;
    };
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    matches!(
        parsed.host_str(),
        Some("github.com")
            | Some("objects.githubusercontent.com")
            | Some("release-assets.githubusercontent.com")
            | Some("raw.githubusercontent.com")
    )
}

const MAX_UPDATE_ARCHIVE_BYTES: u64 = 200 * 1024 * 1024;

pub async fn download_and_stage_windows(
    http: &reqwest::Client,
    release: &ReleaseInfo,
    updates_dir: &Path,
    current_exe: &Path,
    mut on_state: impl FnMut(UpdateState),
) -> Result<PathBuf, String> {
    if !is_safe_path_component(&release.tag) {
        return Err(format!("refusing unsafe release tag '{}'", release.tag));
    }
    if !is_safe_path_component(&release.zip_filename) {
        return Err(format!(
            "refusing unsafe release asset name '{}'",
            release.zip_filename
        ));
    }
    if !is_trusted_github_download_url(&release.zip_url) {
        return Err("refusing to download update archive from untrusted URL".to_owned());
    }
    let stage_dir = updates_dir.join(&release.tag);
    tokio::fs::create_dir_all(&stage_dir)
        .await
        .map_err(|e| format!("failed to create update staging directory: {e}"))?;

    let zip_path = stage_dir.join(&release.zip_filename);

    // 1. Download zip archive with progress updates.
    let resp = http
        .get(&release.zip_url)
        .header("User-Agent", format!("spitefy/{}", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .map_err(|e| format!("failed to download update archive: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "update archive download returned HTTP {}",
            resp.status().as_u16()
        ));
    }
    let total = resp.content_length();
    if total.is_some_and(|len| len > MAX_UPDATE_ARCHIVE_BYTES) {
        return Err("update archive exceeds maximum allowed size (200 MB)".to_owned());
    }
    on_state(UpdateState::Downloading {
        tag: release.tag.clone(),
        received: 0,
        total,
    });

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("failed reading update archive body: {e}"))?;
    let received = bytes.len() as u64;
    if received > MAX_UPDATE_ARCHIVE_BYTES {
        return Err("update archive exceeds maximum allowed size (200 MB)".to_owned());
    }
    on_state(UpdateState::Downloading {
        tag: release.tag.clone(),
        received,
        total: total.or(Some(received)),
    });
    tokio::fs::write(&zip_path, &bytes)
        .await
        .map_err(|e| format!("failed writing update archive: {e}"))?;

    // 2. Verify the SHA-256 checksum. Every release publishes one, so a missing file means the
    //    release is incomplete or was tampered with.
    on_state(UpdateState::Verifying {
        tag: release.tag.clone(),
    });
    let sums_url = release.checksums_url.as_ref().ok_or_else(|| {
        format!(
            "{} has no SHA256SUMS.txt, so the download cannot be verified",
            release.tag
        )
    })?;
    if !is_trusted_github_download_url(sums_url) {
        return Err("refusing to download SHA256SUMS.txt from untrusted URL".to_owned());
    }
    let sums_resp = http
        .get(sums_url)
        .header("User-Agent", format!("spitefy/{}", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("failed to download SHA256SUMS.txt: {e}"))?;
    if !sums_resp.status().is_success() {
        return Err(format!(
            "SHA256SUMS.txt download returned HTTP {}",
            sums_resp.status().as_u16()
        ));
    }
    let sums_text = sums_resp
        .text()
        .await
        .map_err(|e| format!("failed to read SHA256SUMS.txt: {e}"))?;
    let expected = parse_sha256sums(&sums_text, &release.zip_filename).ok_or_else(|| {
        format!(
            "SHA256SUMS.txt did not contain an entry for {}",
            release.zip_filename
        )
    })?;
    let zip_for_hash = zip_path.clone();
    tokio::task::spawn_blocking(move || verify_file_sha256(&zip_for_hash, &expected))
        .await
        .map_err(|e| format!("checksum verification task failed: {e}"))??;

    // 3. Extract and atomically swap binary on blocking thread.
    let current_exe_owned = current_exe.to_path_buf();
    let stage_dir_owned = stage_dir.clone();
    let relaunch_path = tokio::task::spawn_blocking(move || {
        apply_zip_to_exe_dir(&zip_path, &stage_dir_owned, &current_exe_owned)
    })
    .await
    .map_err(|e| format!("update install task failed: {e}"))??;

    on_state(UpdateState::ReadyToRestart {
        tag: release.tag.clone(),
        relaunch_exe: relaunch_path.clone(),
    });
    Ok(relaunch_path)
}

pub fn apply_zip_to_exe_dir(
    zip_path: &Path,
    stage_dir: &Path,
    current_exe: &Path,
) -> Result<PathBuf, String> {
    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| "cannot determine current executable directory".to_owned())?;
    let exe_name = current_exe
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("spitefy.exe");

    // Extract spitefy.exe (and optional spite-cli.exe) from archive.
    let file = std::fs::File::open(zip_path)
        .map_err(|e| format!("failed to open update archive: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("invalid update zip archive: {e}"))?;

    let mut extracted_main: Option<PathBuf> = None;
    let mut extracted_cli: Option<PathBuf> = None;

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| format!("failed reading zip entry {idx}: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let base = Path::new(entry.name())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if base.eq_ignore_ascii_case("spitefy.exe") || base.eq_ignore_ascii_case(exe_name) {
            let dest = stage_dir.join("spitefy.exe.new");
            let mut out = std::fs::File::create(&dest)
                .map_err(|e| format!("failed creating staged binary: {e}"))?;
            std::io::copy(&mut entry, &mut out)
                .map_err(|e| format!("failed extracting spitefy.exe: {e}"))?;
            out.flush().ok();
            extracted_main = Some(dest);
        } else if base.eq_ignore_ascii_case("spite-cli.exe") {
            let dest = stage_dir.join("spite-cli.exe.new");
            let mut out = std::fs::File::create(&dest)
                .map_err(|e| format!("failed creating staged CLI binary: {e}"))?;
            std::io::copy(&mut entry, &mut out)
                .map_err(|e| format!("failed extracting spite-cli.exe: {e}"))?;
            out.flush().ok();
            extracted_cli = Some(dest);
        }
    }

    let staged_main = extracted_main
        .ok_or_else(|| "update archive did not contain spitefy.exe".to_owned())?;

    // Swap current executable via rename-to-.old (supported on Windows for running EXEs).
    let old_main = exe_dir.join(format!("{exe_name}.old"));
    let _ = std::fs::remove_file(&old_main);
    if current_exe.exists() {
        std::fs::rename(current_exe, &old_main).map_err(|e| {
            format!(
                "cannot replace {} (folder may be read-only — download manually from GitHub Releases): {e}",
                current_exe.display()
            )
        })?;
    }

    if let Err(err) = copy_or_move(&staged_main, current_exe) {
        // Roll back if moving the new executable failed.
        let _ = std::fs::rename(&old_main, current_exe);
        return Err(format!("failed installing new executable: {err}"));
    }

    // Update sibling spite-cli.exe if it already exists next to spitefy.exe.
    if let Some(staged_cli) = extracted_cli {
        let cli_target = exe_dir.join("spite-cli.exe");
        if cli_target.exists() {
            let old_cli = exe_dir.join("spite-cli.exe.old");
            let _ = std::fs::remove_file(&old_cli);
            if std::fs::rename(&cli_target, &old_cli).is_ok()
                && copy_or_move(&staged_cli, &cli_target).is_err()
            {
                let _ = std::fs::rename(&old_cli, &cli_target);
            }
        }
    }

    Ok(current_exe.to_path_buf())
}

fn copy_or_move(src: &Path, dst: &Path) -> std::io::Result<()> {
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::copy(src, dst)?;
            let _ = std::fs::remove_file(src);
            Ok(())
        }
    }
}

/// Removes leftover `*.old` binaries from a prior in-app self-update.
pub fn cleanup_old_binaries(current_exe: &Path) {
    let Some(dir) = current_exe.parent() else {
        return;
    };
    if let Some(name) = current_exe.file_name().and_then(|s| s.to_str()) {
        let _ = std::fs::remove_file(dir.join(format!("{name}.old")));
    }
    let _ = std::fs::remove_file(dir.join("spite-cli.exe.old"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_comparison_work() {
        assert_eq!(parse_semver("v0.3.0"), Some((0, 3, 0)));
        assert_eq!(parse_semver("0.2.0-rc.1"), Some((0, 2, 0)));
        assert_eq!(parse_semver("not-a-ver"), None);
        assert!(is_newer_version("0.2.0", "v0.3.0"));
        assert!(is_newer_version("0.2.0", "v0.2.1"));
        assert!(!is_newer_version("0.2.0", "v0.2.0"));
        assert!(!is_newer_version("0.3.0", "v0.2.9"));
    }

    #[test]
    fn sha256sums_parser_and_verification_detect_mismatch() {
        let dir = std::env::temp_dir().join(format!("spite_upd_hash_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("spitefy-v0.3.0-windows-x64.zip");
        std::fs::write(&file, b"hello spitefy release").unwrap();

        let digest = compute_file_sha256(&file).unwrap();
        let manifest = format!("{digest}  spitefy-v0.3.0-windows-x64.zip\n");
        let parsed = parse_sha256sums(&manifest, "spitefy-v0.3.0-windows-x64.zip").unwrap();
        assert_eq!(parsed, digest);
        assert!(verify_file_sha256(&file, &parsed).is_ok());
        assert!(verify_file_sha256(&file, &"0".repeat(64)).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_zip_swaps_binary_and_cleanup_removes_old() {
        let dir = std::env::temp_dir().join(format!("spite_upd_swap_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let exe_dir = dir.join("app");
        let stage_dir = dir.join("stage");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::create_dir_all(&stage_dir).unwrap();

        let current_exe = exe_dir.join("spitefy.exe");
        std::fs::write(&current_exe, b"OLD_BINARY").unwrap();

        let zip_path = stage_dir.join("spitefy-v0.3.0-windows-x64.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("spitefy.exe", opts).unwrap();
            zw.write_all(b"NEW_BINARY_V030").unwrap();
            zw.finish().unwrap();
        }

        let relaunch = apply_zip_to_exe_dir(&zip_path, &stage_dir, &current_exe).unwrap();
        assert_eq!(relaunch, current_exe);
        assert_eq!(std::fs::read(&current_exe).unwrap(), b"NEW_BINARY_V030");
        assert!(exe_dir.join("spitefy.exe.old").is_file());

        cleanup_old_binaries(&current_exe);
        assert!(!exe_dir.join("spitefy.exe.old").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
