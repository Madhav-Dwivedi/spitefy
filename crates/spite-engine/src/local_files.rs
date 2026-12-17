//! Local audio folder scanner, metadata/cover/lyrics extractor, and
//! `spotify:local:` playlist-track matcher (MIT).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::PictureType;
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::atomic::write_bytes_atomic;
use crate::types::Track;

pub const LOCAL_ART_SCHEME: &str = "local-art://";
pub const SUPPORTED_EXTENSIONS: &[&str] = &["mp3", "flac", "m4a", "ogg", "wav"];

const RELINKS_FILE: &str = "local_relinks.json";

/// Encodes a local audio file path into an internal `local-art://` cover URL.
pub fn cover_url_for_path(path: &Path) -> String {
    let encoded = hex::encode(path.to_string_lossy().as_bytes());
    format!("{LOCAL_ART_SCHEME}{encoded}")
}

/// Decodes a `local-art://` cover URL back into its backing audio file path.
pub fn path_from_cover_url(url: &str) -> Option<PathBuf> {
    let hex_part = url.strip_prefix(LOCAL_ART_SCHEME)?;
    let bytes = hex::decode(hex_part).ok()?;
    let path_str = String::from_utf8(bytes).ok()?;
    Some(PathBuf::from(path_str))
}

/// Parsed fields from a `spotify:local:<artist>:<album>:<title>:<secs>` URI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedSpotifyLocalUri {
    pub artist: String,
    pub album: String,
    pub title: String,
    pub duration_secs: u32,
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Parses a `spotify:local:<artist>:<album>:<title>:<duration_secs>` URI.
pub fn parse_spotify_local_uri(raw: &str) -> Option<ParsedSpotifyLocalUri> {
    let rest = raw.strip_prefix("spotify:local:")?;
    let mut parts = rest.splitn(4, ':');
    let artist = percent_decode(parts.next()?);
    let album = percent_decode(parts.next()?);
    let title = percent_decode(parts.next()?);
    let secs_str = parts.next().unwrap_or("0").trim();
    let duration_secs = secs_str.parse::<u32>().unwrap_or(0);
    Some(ParsedSpotifyLocalUri {
        artist,
        album,
        title,
        duration_secs,
    })
}

/// Indexed local audio file on disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalTrack {
    pub id: String,
    pub path: PathBuf,
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u32,
    pub has_cover: bool,
    pub cover_url: String,
    pub sidecar_lrc: Option<PathBuf>,
    pub modified_secs: u64,
}

impl LocalTrack {
    /// Converts this local file into the shared UI/queue `Track` struct.
    pub fn to_track(&self) -> Track {
        Track {
            id: self.id.clone(),
            uri: self.uri.clone(),
            name: self.title.clone(),
            artist_names: if self.artist.is_empty() {
                Vec::new()
            } else {
                vec![self.artist.clone()]
            },
            album_name: self.album.clone(),
            cover_url: if self.has_cover {
                self.cover_url.clone()
            } else {
                String::new()
            },
            duration_ms: self.duration_ms,
            is_local: true,
            local_path: Some(self.path.to_string_lossy().into_owned()),
            unavailable: false,
            unavailable_reason: None,
            ..Track::default()
        }
    }
}

pub fn is_supported_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| SUPPORTED_EXTENSIONS.iter().any(|s| s.eq_ignore_ascii_case(ext)))
}

fn stable_track_id(path: &Path) -> String {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canon.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    hex::encode(&digest[..12])
}

fn modified_secs(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

fn strip_track_number_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    let digits_end = trimmed
        .bytes()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digits_end == 0 || digits_end >= trimmed.len() {
        return trimmed;
    }
    let after_digits = &trimmed[digits_end..];
    if let Some(rest) = after_digits.strip_prefix(" - ") {
        return rest.trim();
    }
    if let Some(rest) = after_digits.strip_prefix(". ") {
        return rest.trim();
    }
    if let Some(rest) = after_digits.strip_prefix("- ") {
        return rest.trim();
    }
    trimmed
}

fn fallback_title_artist_from_stem(path: &Path) -> (String, String) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Track");
    let cleaned = strip_track_number_prefix(stem);
    if let Some((artist, title)) = cleaned.split_once(" - ") {
        let a = artist.trim();
        let t = title.trim();
        if !a.is_empty() && !t.is_empty() {
            return (t.to_owned(), a.to_owned());
        }
    }
    (cleaned.to_owned(), String::new())
}

/// Scans a single audio file's tags, duration, cover presence, and `.lrc` sidecar.
pub fn scan_single_file(path: &Path) -> Option<LocalTrack> {
    if !path.is_file() || !is_supported_audio_path(path) {
        return None;
    }

    let tagged = Probe::open(path).ok()?.read().ok()?;
    let duration_ms = tagged
        .properties()
        .duration()
        .as_millis()
        .min(u32::MAX as u128) as u32;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());

    let (fallback_title, fallback_artist) = fallback_title_artist_from_stem(path);

    let tag_title = tag
        .and_then(|t| t.title())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let tag_artist = tag
        .and_then(|t| t.artist())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let tag_album = tag
        .and_then(|t| t.album())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let has_cover = tag.is_some_and(|t| !t.pictures().is_empty());
    let lrc_path = path.with_extension("lrc");
    let sidecar_lrc = lrc_path.is_file().then_some(lrc_path);

    let id = stable_track_id(path);
    let uri = format!("local:file:{id}");
    let cover_url = if has_cover {
        cover_url_for_path(path)
    } else {
        String::new()
    };

    Some(LocalTrack {
        id,
        path: path.to_path_buf(),
        uri,
        title: tag_title.unwrap_or(fallback_title),
        artist: tag_artist.unwrap_or(fallback_artist),
        album: tag_album.unwrap_or_default(),
        duration_ms,
        has_cover,
        cover_url,
        sidecar_lrc,
        modified_secs: modified_secs(path),
    })
}

/// Recursively scans `folders` for supported audio files, deduplicating canonical paths.
pub fn scan_folders(folders: &[PathBuf]) -> Vec<LocalTrack> {
    let mut seen_paths = HashSet::new();
    let mut tracks = Vec::new();

    for root in folders {
        if !root.exists() {
            continue;
        }
        for entry in WalkDir::new(root)
            .follow_links(true)
            .into_iter()
            .filter_map(Result::ok)
        {
            let path = entry.path();
            if !entry.file_type().is_file() || !is_supported_audio_path(path) {
                continue;
            }
            let dedup_key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
            if !seen_paths.insert(dedup_key) {
                continue;
            }
            if let Some(track) = scan_single_file(path) {
                tracks.push(track);
            }
        }
    }

    tracks.sort_by(|a, b| {
        a.artist
            .to_lowercase()
            .cmp(&b.artist.to_lowercase())
            .then_with(|| a.album.to_lowercase().cmp(&b.album.to_lowercase()))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    tracks
}

/// Extracts front cover (or first embedded picture) bytes from a local audio file.
pub fn extract_embedded_cover(path: &Path) -> Option<Vec<u8>> {
    let tagged = Probe::open(path).ok()?.read().ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
    let pic = tag
        .pictures()
        .iter()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| tag.pictures().first())?;
    Some(pic.data().to_vec())
}

/// Extracts lyrics for a local track: sibling `.lrc` sidecar (`true`) first, then embedded tags (`false`).
pub fn extract_local_lyrics(path: &Path) -> Option<(String, bool)> {
    let lrc_path = path.with_extension("lrc");
    if lrc_path.is_file()
        && let Ok(text) = std::fs::read_to_string(&lrc_path)
        && !text.trim().is_empty()
    {
        return Some((text, true));
    }

    let tagged = Probe::open(path).ok()?.read().ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
    if let Some(text) = tag.get_string(&ItemKey::Lyrics)
        && !text.trim().is_empty()
    {
        return Some((text.to_owned(), false));
    }
    None
}

fn normalize_match_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_owned()
}

fn duration_within_secs(track_ms: u32, target_secs: u32, tolerance_secs: u32) -> bool {
    if target_secs == 0 || track_ms == 0 {
        return true;
    }
    let track_secs = track_ms / 1000;
    track_secs.abs_diff(target_secs) <= tolerance_secs
}

fn normalized_stem(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    normalize_match_text(strip_track_number_prefix(stem))
}

/// In-memory index of scanned local tracks plus user relink overrides.
#[derive(Clone, Debug, Default)]
pub struct LocalLibrary {
    tracks: Vec<LocalTrack>,
    relinks: HashMap<String, PathBuf>,
}

impl LocalLibrary {
    pub fn load_relinks(state_dir: &Path) -> HashMap<String, PathBuf> {
        let path = state_dir.join(RELINKS_FILE);
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<HashMap<String, PathBuf>>(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save_relinks(state_dir: &Path, relinks: &HashMap<String, PathBuf>) {
        let path = state_dir.join(RELINKS_FILE);
        if let Ok(json) = serde_json::to_vec_pretty(relinks) {
            if let Err(err) = write_bytes_atomic(&path, &json, false) {
                log::warn!("failed to save local_relinks.json: {err}");
            }
        }
    }

    pub fn new(relinks: HashMap<String, PathBuf>) -> Self {
        Self {
            tracks: Vec::new(),
            relinks,
        }
    }

    pub fn set_tracks(&mut self, tracks: Vec<LocalTrack>) {
        self.tracks = tracks;
    }

    pub fn set_relink(&mut self, uri: String, path: PathBuf) {
        self.relinks.insert(uri, path);
    }

    pub fn tracks(&self) -> &[LocalTrack] {
        &self.tracks
    }

    pub fn tracks_as_domain(&self) -> Vec<Track> {
        self.tracks.iter().map(LocalTrack::to_track).collect()
    }

    pub fn relinks(&self) -> &HashMap<String, PathBuf> {
        &self.relinks
    }

    /// Resolves a `spotify:local:...` URI against manual relinks and indexed metadata.
    pub fn match_spotify_local(&self, uri: &str) -> Option<LocalTrack> {
        if let Some(relinked_path) = self.relinks.get(uri)
            && relinked_path.is_file()
        {
            if let Some(existing) = self.tracks.iter().find(|t| &t.path == relinked_path) {
                return Some(existing.clone());
            }
            if let Some(scanned) = scan_single_file(relinked_path) {
                return Some(scanned);
            }
        }

        let parsed = parse_spotify_local_uri(uri)?;
        let q_title = normalize_match_text(&parsed.title);
        let q_artist = normalize_match_text(&parsed.artist);
        let q_album = normalize_match_text(&parsed.album);
        if q_title.is_empty() {
            return None;
        }

        // Tier 1: exact normalized title + (empty or matching artist) + (empty or matching album) + duration within 5s
        if let Some(found) = self.tracks.iter().find(|t| {
            let t_title = normalize_match_text(&t.title);
            let t_artist = normalize_match_text(&t.artist);
            let t_album = normalize_match_text(&t.album);
            t_title == q_title
                && (q_artist.is_empty() || t_artist == q_artist)
                && (q_album.is_empty() || t_album == q_album)
                && duration_within_secs(t.duration_ms, parsed.duration_secs, 5)
        }) {
            return Some(found.clone());
        }

        // Tier 2: exact normalized title + matching artist (when non-empty) + duration within 10s
        if !q_artist.is_empty()
            && let Some(found) = self.tracks.iter().find(|t| {
                normalize_match_text(&t.title) == q_title
                    && normalize_match_text(&t.artist) == q_artist
                    && duration_within_secs(t.duration_ms, parsed.duration_secs, 10)
            })
        {
            return Some(found.clone());
        }

        // Tier 3: exact normalized title (or filename stem match) + duration within 4s (or unknown)
        self.tracks
            .iter()
            .find(|t| {
                let title_matches =
                    normalize_match_text(&t.title) == q_title || normalized_stem(&t.path) == q_title;
                title_matches && duration_within_secs(t.duration_ms, parsed.duration_secs, 4)
            })
            .cloned()
    }

    /// Resolves local playback metadata/availability on a single playlist or queue track.
    pub fn resolve_track(&self, track: &mut Track) {
        if track.uri.starts_with("spotify:local:") {
            track.is_local = true;
            if let Some(matched) = self.match_spotify_local(&track.uri) {
                track.local_path = Some(matched.path.to_string_lossy().into_owned());
                track.unavailable = false;
                track.unavailable_reason = None;
                if track.name.is_empty() || track.name == "Local Track" {
                    track.name = matched.title;
                }
                if track.artist_names.is_empty() && !matched.artist.is_empty() {
                    track.artist_names = vec![matched.artist];
                }
                if track.album_name.is_empty() && !matched.album.is_empty() {
                    track.album_name = matched.album;
                }
                if track.duration_ms == 0 {
                    track.duration_ms = matched.duration_ms;
                }
                if track.cover_url.is_empty() && matched.has_cover {
                    track.cover_url = matched.cover_url;
                }
            } else {
                track.local_path = None;
                track.unavailable = true;
                track.unavailable_reason = Some("Local file not found".to_owned());
            }
        } else if track.is_local {
            if let Some(existing) = self.tracks.iter().find(|t| t.uri == track.uri) {
                track.local_path = Some(existing.path.to_string_lossy().into_owned());
                if track.cover_url.is_empty() && existing.has_cover {
                    track.cover_url = existing.cover_url.clone();
                }
                track.unavailable = false;
                track.unavailable_reason = None;
            } else if track
                .local_path
                .as_deref()
                .is_some_and(|p| Path::new(p).is_file())
            {
                track.unavailable = false;
                track.unavailable_reason = None;
            } else {
                track.local_path = None;
                track.unavailable = true;
                track.unavailable_reason = Some("Local file not found".to_owned());
            }
        }
    }

    /// Resolves all tracks in a playlist or track slice in place.
    pub fn resolve_tracks(&self, tracks: &mut [Track]) {
        for track in tracks {
            self.resolve_track(track);
        }
    }

    /// Resolves a shared `Arc<[Track]>` slice only when local tracks are present.
    pub fn resolve_arc_tracks(&self, tracks: &mut std::sync::Arc<[Track]>) {
        if tracks
            .iter()
            .any(|t| t.is_local || t.uri.starts_with("spotify:local:"))
        {
            let mut vec = tracks.to_vec();
            self.resolve_tracks(&mut vec);
            *tracks = std::sync::Arc::from(vec);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "spite_local_test_{}_{}",
                std::process::id(),
                unique
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_local_track(path: &Path, title: &str, artist: &str, album: &str, secs: u32) -> LocalTrack {
        LocalTrack {
            id: format!("id_{title}"),
            path: path.to_path_buf(),
            uri: format!("local:file:id_{title}"),
            title: title.to_owned(),
            artist: artist.to_owned(),
            album: album.to_owned(),
            duration_ms: secs * 1000,
            has_cover: false,
            cover_url: String::new(),
            sidecar_lrc: None,
            modified_secs: 0,
        }
    }

    #[test]
    fn parses_percent_encoded_spotify_local_uri() {
        let parsed = parse_spotify_local_uri(
            "spotify:local:Daft+Punk:Discovery:Harder%2C+Better%2C+Faster%2C+Stronger:224",
        )
        .unwrap();
        assert_eq!(parsed.artist, "Daft Punk");
        assert_eq!(parsed.album, "Discovery");
        assert_eq!(parsed.title, "Harder, Better, Faster, Stronger");
        assert_eq!(parsed.duration_secs, 224);
    }

    #[test]
    fn matches_three_tiers_and_manual_relink_override() {
        let dir = TempDir::new();
        let tier1_file = dir.0.join("song_one.mp3");
        let tier2_file = dir.0.join("song_two.flac");
        let tier3_file = dir.0.join("04 - Midnight Drive.wav");
        let relink_file = dir.0.join("custom_override.mp3");
        for f in [&tier1_file, &tier2_file, &tier3_file, &relink_file] {
            std::fs::write(f, b"stub").unwrap();
        }

        let mut lib = LocalLibrary::default();
        lib.set_tracks(vec![
            make_local_track(&tier1_file, "Song One", "Artist A", "Album One", 180),
            make_local_track(&tier2_file, "Song Two", "Artist B", "Other Deluxe", 200),
            make_local_track(&tier3_file, "Different Tag", "", "", 150),
        ]);

        // Tier 1: exact title + artist + album + duration within 5s
        let m1 = lib
            .match_spotify_local("spotify:local:Artist+A:Album+One:Song+One:183")
            .unwrap();
        assert_eq!(m1.path, tier1_file);

        // Tier 2: exact title + artist, album differs, duration within 10s
        let m2 = lib
            .match_spotify_local("spotify:local:Artist+B:Original+Album:Song+Two:208")
            .unwrap();
        assert_eq!(m2.path, tier2_file);

        // Tier 3: filename stem match + duration within 4s
        let m3 = lib
            .match_spotify_local("spotify:local:::Midnight+Drive:152")
            .unwrap();
        assert_eq!(m3.path, tier3_file);

        // Relink override works even when scan_single_file falls back or metadata differs
        let mut fake_wav = dir.0.join("override.wav");
        // Write minimal valid 1-sample RIFF/WAVE header so lofty can inspect if needed
        let wav_bytes = make_minimal_wav_bytes();
        std::fs::write(&fake_wav, wav_bytes).unwrap();
        let relink_uri = "spotify:local:Unrelated:Album:Unmatched+Song:99";
        lib.set_relink(relink_uri.to_owned(), fake_wav.clone());
        let mr = lib.match_spotify_local(relink_uri).unwrap();
        assert_eq!(mr.path, fake_wav);

        // Unmatched stays unavailable on resolve_track
        let mut missing = Track {
            uri: "spotify:local:Nobody:Nothing:Nowhere:120".to_owned(),
            is_local: true,
            ..Track::default()
        };
        lib.resolve_track(&mut missing);
        assert!(missing.unavailable);
        assert!(missing.local_path.is_none());
        fake_wav.pop();
    }

    #[test]
    fn extracts_sidecar_lrc_and_roundtrips_cover_url() {
        let dir = TempDir::new();
        let audio_path = dir.0.join("track.wav");
        let lrc_path = dir.0.join("track.lrc");
        std::fs::write(&audio_path, make_minimal_wav_bytes()).unwrap();
        std::fs::write(&lrc_path, "[00:01.00]Hello local world\n").unwrap();

        let (text, is_sidecar) = extract_local_lyrics(&audio_path).unwrap();
        assert!(is_sidecar);
        assert!(text.contains("Hello local world"));

        let url = cover_url_for_path(&audio_path);
        assert_eq!(path_from_cover_url(&url).as_deref(), Some(audio_path.as_path()));
    }

    fn make_minimal_wav_bytes() -> Vec<u8> {
        let mut out = Vec::with_capacity(48);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&2u16.to_le_bytes()); // stereo
        out.extend_from_slice(&44100u32.to_le_bytes());
        out.extend_from_slice(&(44100u32 * 4).to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&[0u8; 4]);
        out
    }
}
