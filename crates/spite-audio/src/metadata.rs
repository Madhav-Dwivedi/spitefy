use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use lofty::file::{AudioFile as _, TaggedFileExt as _};
use lofty::probe::Probe;
use lofty::tag::Accessor as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const LOCAL_URI_PREFIX: &str = "local:file:";
pub const SUPPORTED_EXTENSIONS: [&str; 6] = ["flac", "mp3", "ogg", "wav", "m4a", "aac"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalTrackMeta {
    pub path: PathBuf,
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u32,
    pub track_number: Option<u32>,
    pub cover_path: Option<PathBuf>,
}

pub fn local_uri_from_path(path: &Path) -> String {
    format!("{LOCAL_URI_PREFIX}{}", path.to_string_lossy())
}

pub fn path_from_local_uri(uri_or_path: &str) -> Option<PathBuf> {
    let trimmed = uri_or_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix(LOCAL_URI_PREFIX) {
        if rest.is_empty() {
            return None;
        }
        return Some(PathBuf::from(rest));
    }
    if trimmed.starts_with("spotify:") {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("file:///") {
        // On Windows, `file:///C:/...` -> `C:/...`; on Unix keep leading `/`.
        #[cfg(windows)]
        let candidate = rest;
        #[cfg(not(windows))]
        let candidate = trimmed.strip_prefix("file://").unwrap_or(rest);
        if !candidate.is_empty() {
            return Some(PathBuf::from(candidate));
        }
    }
    Some(PathBuf::from(trimmed))
}

pub fn is_supported_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            SUPPORTED_EXTENSIONS
                .iter()
                .any(|cand| ext.eq_ignore_ascii_case(cand))
        })
}

pub fn read_metadata(path: &Path, cover_cache_dir: Option<&Path>) -> Option<LocalTrackMeta> {
    if !path.is_file() || !is_supported_audio_file(path) {
        return None;
    }

    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Local Track")
        .to_owned();

    let tagged = match Probe::open(path).and_then(|p| p.read()) {
        Ok(tf) => tf,
        Err(err) => {
            log::debug!("lofty failed to read metadata for {}: {err}", path.display());
            return Some(LocalTrackMeta {
                path: path.to_path_buf(),
                uri: local_uri_from_path(path),
                title: fallback_title,
                artist: "Unknown Artist".to_owned(),
                album: "Local Files".to_owned(),
                duration_ms: 0,
                track_number: None,
                cover_path: None,
            });
        }
    };

    let duration_ms = tagged
        .properties()
        .duration()
        .as_millis()
        .min(u128::from(u32::MAX)) as u32;

    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());
    let title = tag
        .and_then(|t| t.title())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_title);
    let artist = tag
        .and_then(|t| t.artist())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown Artist".to_owned());
    let album = tag
        .and_then(|t| t.album())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Local Files".to_owned());
    let track_number = tag.and_then(|t| t.track());

    let cover_path = cover_cache_dir.and_then(|dir| {
        let pic = tag.and_then(|t| t.pictures().first())?;
        cache_cover_bytes(dir, pic.data())
    });

    Some(LocalTrackMeta {
        path: path.to_path_buf(),
        uri: local_uri_from_path(path),
        title,
        artist,
        album,
        duration_ms,
        track_number,
        cover_path,
    })
}

fn cache_cover_bytes(dir: &Path, bytes: &[u8]) -> Option<PathBuf> {
    if bytes.is_empty() {
        return None;
    }
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for b in digest {
        let _ = write!(hex, "{b:02x}");
    }
    let out = dir.join(format!("{hex}.img"));
    if out.is_file() {
        return Some(out);
    }
    if std::fs::create_dir_all(dir).is_err() {
        return None;
    }
    let tmp = dir.join(format!("{hex}.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, bytes).is_ok() {
        if std::fs::rename(&tmp, &out).is_ok() || out.is_file() {
            let _ = std::fs::remove_file(&tmp);
            return Some(out);
        }
        let _ = std::fs::remove_file(&tmp);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_uri_roundtrip_handles_windows_paths_and_spaces() {
        let p = PathBuf::from(r"C:\Users\maddy\Music\Linkin Park\01 - Papercut.flac");
        let uri = local_uri_from_path(&p);
        assert_eq!(
            uri,
            r"local:file:C:\Users\maddy\Music\Linkin Park\01 - Papercut.flac"
        );
        assert_eq!(path_from_local_uri(&uri), Some(p));
        assert_eq!(path_from_local_uri("spotify:track:abc"), None);
        assert_eq!(path_from_local_uri(""), None);
    }
}
