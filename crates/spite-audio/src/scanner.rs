use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::metadata::{LocalTrackMeta, is_supported_audio_file, read_metadata};

const MAX_SCAN_DEPTH: usize = 8;

/// Recursively scans `dirs` (up to depth 8, skipping symlinks) for supported local
/// audio files and returns deterministically sorted metadata.
pub fn scan_directories(dirs: &[PathBuf], cover_cache_dir: Option<&Path>) -> Vec<LocalTrackMeta> {
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut results = Vec::new();

    for root in dirs {
        if !root.is_dir() {
            continue;
        }
        walk_dir(root, 0, cover_cache_dir, &mut seen_paths, &mut results);
    }

    results.sort_by(|a, b| {
        a.artist
            .to_lowercase()
            .cmp(&b.artist.to_lowercase())
            .then_with(|| a.album.to_lowercase().cmp(&b.album.to_lowercase()))
            .then_with(|| {
                a.track_number
                    .unwrap_or(u32::MAX)
                    .cmp(&b.track_number.unwrap_or(u32::MAX))
            })
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.path.cmp(&b.path))
    });
    results
}

fn walk_dir(
    dir: &Path,
    depth: usize,
    cover_cache_dir: Option<&Path>,
    seen: &mut HashSet<String>,
    out: &mut Vec<LocalTrackMeta>,
) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            walk_dir(&path, depth + 1, cover_cache_dir, seen, out);
        } else if ft.is_file() && is_supported_audio_file(&path) {
            let key = path.to_string_lossy().to_ascii_lowercase();
            if seen.insert(key)
                && let Some(meta) = read_metadata(&path, cover_cache_dir)
            {
                out.push(meta);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_synthetic_wav(path: &Path, duration_secs: u32) {
        let sample_rate: u32 = 8_000;
        let channels: u16 = 1;
        let bits_per_sample: u16 = 16;
        let num_samples = sample_rate * duration_secs;
        let data_size = num_samples * u32::from(channels) * u32::from(bits_per_sample / 8);
        let riff_size = 36 + data_size;
        let byte_rate = sample_rate * u32::from(channels) * u32::from(bits_per_sample / 8);
        let block_align = channels * (bits_per_sample / 8);

        let mut buf = Vec::with_capacity(44 + data_size as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&riff_size.to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16_u32.to_le_bytes());
        buf.extend_from_slice(&1_u16.to_le_bytes());
        buf.extend_from_slice(&channels.to_le_bytes());
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&byte_rate.to_le_bytes());
        buf.extend_from_slice(&block_align.to_le_bytes());
        buf.extend_from_slice(&bits_per_sample.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_size.to_le_bytes());
        buf.resize(44 + data_size as usize, 0);
        std::fs::write(path, buf).unwrap();
    }

    #[test]
    fn reads_metadata_from_synthetic_wav_and_scans_directory_recursively() {
        let root = std::env::temp_dir().join(format!("spite_audio_scan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sub = root.join("SubFolder");
        std::fs::create_dir_all(&sub).unwrap();

        let wav = sub.join("Ambient Drift.wav");
        write_synthetic_wav(&wav, 2);
        std::fs::write(sub.join("notes.txt"), b"ignore me").unwrap();

        let scanned = scan_directories(std::slice::from_ref(&root), None);
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].title, "Ambient Drift");
        assert_eq!(scanned[0].artist, "Unknown Artist");
        assert!(scanned[0].duration_ms >= 1500 && scanned[0].duration_ms <= 2500);
        assert!(scanned[0].uri.starts_with("local:file:"));

        let _ = std::fs::remove_dir_all(&root);
    }

    fn write_id3v2_mp3(path: &Path, artist: &str, album: &str, track: u32, title: &str) {
        fn frame(id: &[u8; 4], text: &str) -> Vec<u8> {
            let mut body = Vec::with_capacity(1 + text.len());
            body.push(0x00); // ISO-8859-1
            body.extend_from_slice(text.as_bytes());
            let mut out = Vec::with_capacity(10 + body.len());
            out.extend_from_slice(id);
            out.extend_from_slice(&(body.len() as u32).to_be_bytes());
            out.extend_from_slice(&[0x00, 0x00]);
            out.extend_from_slice(&body);
            out
        }

        let mut tag_body = Vec::new();
        tag_body.extend_from_slice(&frame(b"TPE1", artist));
        tag_body.extend_from_slice(&frame(b"TALB", album));
        tag_body.extend_from_slice(&frame(b"TRCK", &track.to_string()));
        tag_body.extend_from_slice(&frame(b"TIT2", title));

        let size = tag_body.len() as u32;
        let syncsafe = [
            ((size >> 21) & 0x7f) as u8,
            ((size >> 14) & 0x7f) as u8,
            ((size >> 7) & 0x7f) as u8,
            (size & 0x7f) as u8,
        ];

        let mut buf = Vec::with_capacity(10 + tag_body.len() + 4);
        buf.extend_from_slice(b"ID3");
        buf.extend_from_slice(&[0x03, 0x00, 0x00]);
        buf.extend_from_slice(&syncsafe);
        buf.extend_from_slice(&tag_body);
        // Append several valid MPEG-1 Layer III frames (128 kbps, 44.1 kHz, 417 bytes each)
        // so lofty's MP3 probe syncs and reads the ID3v2.3 tags.
        let mut frame_bytes = [0_u8; 417];
        frame_bytes[0..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        for _ in 0..4 {
            buf.extend_from_slice(&frame_bytes);
        }
        std::fs::write(path, buf).unwrap();
    }

    #[test]
    fn scan_deduplicates_dirs_skips_missing_and_sorts_deterministically() {
        let root = std::env::temp_dir().join(format!(
            "spite_audio_sort_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let dir_a = root.join("A");
        let dir_b = root.join("B");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();

        write_id3v2_mp3(&dir_a.join("f1.mp3"), "Zeta", "First", 1, "Track One");
        write_id3v2_mp3(&dir_a.join("f2.mp3"), "Alpha", "Beta", 2, "Second");
        write_id3v2_mp3(&dir_b.join("f3.mp3"), "Alpha", "Beta", 1, "Zed First");
        write_id3v2_mp3(&dir_b.join("f4.mp3"), "Alpha", "Beta", 1, "Alpha First");
        write_id3v2_mp3(&dir_b.join("f5.mp3"), "Alpha", "Alpha", 3, "Earlier Album");

        let missing = root.join("does_not_exist");
        let scanned = scan_directories(&[missing, dir_a.clone(), dir_a, dir_b], None);

        let keys: Vec<(&str, &str, Option<u32>, &str)> = scanned
            .iter()
            .map(|m| {
                (
                    m.artist.as_str(),
                    m.album.as_str(),
                    m.track_number,
                    m.title.as_str(),
                )
            })
            .collect();
        assert_eq!(
            keys,
            vec![
                ("Alpha", "Alpha", Some(3), "Earlier Album"),
                ("Alpha", "Beta", Some(1), "Alpha First"),
                ("Alpha", "Beta", Some(1), "Zed First"),
                ("Alpha", "Beta", Some(2), "Second"),
                ("Zeta", "First", Some(1), "Track One"),
            ]
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
