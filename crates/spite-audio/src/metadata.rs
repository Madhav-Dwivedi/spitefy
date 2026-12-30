use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use lofty::file::{AudioFile as _, TaggedFileExt as _};
use lofty::probe::Probe;
use lofty::tag::{Accessor as _, ItemKey};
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
            log::debug!(
                "lofty failed to read metadata for {}: {err}",
                path.display()
            );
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

/// Reads the ReplayGain adjustment in dB from a file's tags, preferring track gain
/// over album gain. Returns `None` when the file carries no usable tag.
pub fn read_replaygain_db(path: &Path) -> Option<f32> {
    let tagged = Probe::open(path).and_then(|p| p.read()).ok()?;
    [ItemKey::ReplayGainTrackGain, ItemKey::ReplayGainAlbumGain]
        .into_iter()
        .find_map(|key| {
            tagged
                .tags()
                .iter()
                .find_map(|tag| tag.get_string(key).and_then(parse_gain_db))
        })
}

/// Parses values such as `-7.35 dB`, `+2.1dB` or `-3.0`.
fn parse_gain_db(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    let number = match trimmed
        .len()
        .checked_sub(2)
        .and_then(|at| trimmed.split_at_checked(at))
    {
        Some((head, unit)) if unit.eq_ignore_ascii_case("db") => head.trim_end(),
        _ => trimmed,
    };
    number.parse::<f32>().ok().filter(|db| db.is_finite())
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

    fn unique_temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "spite_audio_meta_{name}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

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

    #[test]
    fn path_from_local_uri_handles_file_uris_raw_paths_and_rejections() {
        assert_eq!(path_from_local_uri("   "), None);
        assert_eq!(path_from_local_uri(LOCAL_URI_PREFIX), None);
        assert_eq!(path_from_local_uri("spotify:track:123456"), None);
        assert_eq!(
            path_from_local_uri("file:///C:/Music/Track.flac"),
            Some(PathBuf::from("C:/Music/Track.flac"))
        );
        assert_eq!(
            path_from_local_uri(r"  D:\Audio\Song.mp3  "),
            Some(PathBuf::from(r"D:\Audio\Song.mp3"))
        );
    }

    #[test]
    fn parse_gain_db_accepts_common_tag_formats() {
        assert_eq!(parse_gain_db("-7.35 dB"), Some(-7.35));
        assert_eq!(parse_gain_db(" +2.1dB "), Some(2.1));
        assert_eq!(parse_gain_db("-3.0"), Some(-3.0));
        assert_eq!(parse_gain_db("dB"), None);
        assert_eq!(parse_gain_db(""), None);
        assert_eq!(parse_gain_db("ß"), None);
        assert_eq!(parse_gain_db("NaN dB"), None);
    }

    #[test]
    fn is_supported_audio_file_is_case_insensitive() {
        assert!(is_supported_audio_file(Path::new("song.mp3")));
        assert!(is_supported_audio_file(Path::new("song.FLAC")));
        assert!(is_supported_audio_file(Path::new("song.Ogg")));
        assert!(is_supported_audio_file(Path::new("song.WaV")));
        assert!(is_supported_audio_file(Path::new("song.M4A")));
        assert!(is_supported_audio_file(Path::new("song.aac")));
        assert!(!is_supported_audio_file(Path::new("notes.txt")));
        assert!(!is_supported_audio_file(Path::new("cover.png")));
        assert!(!is_supported_audio_file(Path::new("no_extension")));
    }

    #[test]
    fn read_metadata_falls_back_for_corrupt_audio_and_skips_invalid_paths() {
        let dir = unique_temp_dir("corrupt");
        let corrupt_mp3 = dir.join("Broken Track.mp3");
        let corrupt_wav = dir.join("Corrupt Wave.wav");
        let txt_file = dir.join("readme.txt");
        std::fs::write(&corrupt_mp3, b"not a real mp3").unwrap();
        std::fs::write(&corrupt_wav, b"bad riff").unwrap();
        std::fs::write(&txt_file, b"hello").unwrap();

        let mp3_meta = read_metadata(&corrupt_mp3, None).expect("fallback meta for corrupt mp3");
        assert_eq!(mp3_meta.title, "Broken Track");
        assert_eq!(mp3_meta.artist, "Unknown Artist");
        assert_eq!(mp3_meta.album, "Local Files");
        assert_eq!(mp3_meta.duration_ms, 0);
        assert!(mp3_meta.cover_path.is_none());

        let wav_meta = read_metadata(&corrupt_wav, None).expect("fallback meta for corrupt wav");
        assert_eq!(wav_meta.title, "Corrupt Wave");
        assert_eq!(wav_meta.artist, "Unknown Artist");

        assert!(read_metadata(&txt_file, None).is_none());
        assert!(read_metadata(&dir.join("missing.flac"), None).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_cover_bytes_guards_empty_and_deduplicates() {
        let dir = unique_temp_dir("covers");
        assert!(cache_cover_bytes(&dir, &[]).is_none());

        let payload = b"fake-image-bytes-for-hash";
        let first = cache_cover_bytes(&dir, payload).expect("first cover cached");
        let second = cache_cover_bytes(&dir, payload).expect("second cover reused");
        assert_eq!(first, second);
        assert_eq!(std::fs::read(&first).unwrap(), payload);

        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
