//! Pure-Rust DJ flow and Camelot Wheel harmonic sequencing.
//!
//! Deterministic re-ordering of track lists using ReccoBeats acoustic features
//! (`bpm`, `energy`, `key_pc`, `mode`) with zero external ML dependencies.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use spite_api::Track;
use spite_store::AudioFeaturesRow;

/// Major keys (pitch class 0=C .. 11=B) mapped to Camelot wheel numbers (letter 'B').
const CAMELOT_MAJOR: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
/// Minor keys (pitch class 0=C .. 11=B) mapped to Camelot wheel numbers (letter 'A').
const CAMELOT_MINOR: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowMode {
    #[default]
    Default,
    Harmonic,
    WarmupPeakCooldown,
    EnergyRamp,
    ChillDescent,
    ArtistSpacedShuffle,
}

impl FlowMode {
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Harmonic,
        Self::WarmupPeakCooldown,
        Self::EnergyRamp,
        Self::ChillDescent,
        Self::ArtistSpacedShuffle,
    ];

    pub fn from_key(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "harmonic" | "camelot" => Self::Harmonic,
            "warmup" | "warmup_peak_cooldown" | "arc" => Self::WarmupPeakCooldown,
            "ramp" | "energy_ramp" => Self::EnergyRamp,
            "descent" | "chill_descent" | "chill" => Self::ChillDescent,
            "spaced" | "shuffle" | "artist_spaced_shuffle" => Self::ArtistSpacedShuffle,
            _ => Self::Default,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Harmonic => "harmonic",
            Self::WarmupPeakCooldown => "warmup",
            Self::EnergyRamp => "ramp",
            Self::ChillDescent => "descent",
            Self::ArtistSpacedShuffle => "spaced",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Harmonic => "Harmonic (Camelot)",
            Self::WarmupPeakCooldown => "Warm-Up → Peak → Cooldown",
            Self::EnergyRamp => "Energy Ramp",
            Self::ChillDescent => "Chill Descent",
            Self::ArtistSpacedShuffle => "Artist-Spaced",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackAudioBadge {
    pub bpm_rounded: Option<u16>,
    pub camelot: Option<String>,
    pub energy_pct: Option<u8>,
}

impl TrackAudioBadge {
    pub fn from_row(row: &AudioFeaturesRow) -> Option<Self> {
        let bpm_rounded = row
            .bpm
            .filter(|v| v.is_finite() && *v > 20.0)
            .map(|v| v.round() as u16);
        let camelot = format_camelot_label(row.key_pc, row.mode);
        let energy_pct = row
            .energy
            .filter(|v| v.is_finite())
            .map(|v| (v.clamp(0.0, 1.0) * 100.0).round() as u8);
        if bpm_rounded.is_none() && camelot.is_none() && energy_pct.is_none() {
            return None;
        }
        Some(Self {
            bpm_rounded,
            camelot,
            energy_pct,
        })
    }

    pub fn format_pill(&self) -> Option<String> {
        match (self.bpm_rounded, self.camelot.as_deref()) {
            (Some(bpm), Some(cam)) => Some(format!("{bpm} BPM · {cam}")),
            (Some(bpm), None) => Some(format!("{bpm} BPM")),
            (None, Some(cam)) => Some(cam.to_owned()),
            (None, None) => None,
        }
    }
}

/// Convert Spotify pitch class (`0..=11`) and mode (`0`=minor, `1`=major) to Camelot `(num, letter)`.
pub fn spotify_key_to_camelot(key: i32, mode: i32) -> Option<(u8, char)> {
    if !(0..=11).contains(&key) || (mode != 0 && mode != 1) {
        return None;
    }
    let idx = key as usize;
    if mode == 1 {
        Some((CAMELOT_MAJOR[idx], 'B'))
    } else {
        Some((CAMELOT_MINOR[idx], 'A'))
    }
}

pub fn format_camelot_label(key: Option<i32>, mode: Option<i32>) -> Option<String> {
    let (num, letter) = spotify_key_to_camelot(key?, mode?)?;
    Some(format!("{num}{letter}"))
}

/// Compute harmonic wheel distance between two Camelot keys (`0` = identical, `1` = adjacent/relative).
pub fn camelot_distance(c1: Option<(u8, char)>, c2: Option<(u8, char)>) -> u32 {
    let (Some((n1, l1)), Some((n2, l2))) = (c1, c2) else {
        return 3;
    };
    let a = i32::from(n1);
    let b = i32::from(n2);
    let diff_fwd = (a - b).rem_euclid(12);
    let diff_bwd = (b - a).rem_euclid(12);
    let wheel_diff = diff_fwd.min(diff_bwd) as u32;
    if wheel_diff == 0 {
        if l1 == l2 { 0 } else { 1 }
    } else if wheel_diff == 1 && l1 == l2 {
        1
    } else {
        wheel_diff + u32::from(l1 != l2)
    }
}

fn track_energy(track: &Track, features: &HashMap<String, AudioFeaturesRow>) -> f32 {
    features
        .get(&track.id)
        .and_then(|f| f.energy)
        .unwrap_or(0.5)
}

fn track_bpm(track: &Track, features: &HashMap<String, AudioFeaturesRow>) -> f32 {
    features.get(&track.id).and_then(|f| f.bpm).unwrap_or(120.0)
}

fn track_camelot(
    track: &Track,
    features: &HashMap<String, AudioFeaturesRow>,
) -> Option<(u8, char)> {
    let row = features.get(&track.id)?;
    spotify_key_to_camelot(row.key_pc?, row.mode?)
}

fn primary_artist(track: &Track) -> String {
    track
        .artists
        .first()
        .map(|a| a.name.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

/// Re-orders `tracks` according to `flow_mode` using cached acoustic features.
pub fn sequence_tracks(
    mut tracks: Vec<Track>,
    features: &HashMap<String, AudioFeaturesRow>,
    flow_mode: FlowMode,
) -> Vec<Track> {
    let n = tracks.len();
    if n <= 1 || flow_mode == FlowMode::Default {
        return tracks;
    }

    match flow_mode {
        FlowMode::Default => tracks,
        FlowMode::EnergyRamp => {
            tracks.sort_by(|a, b| {
                track_energy(a, features)
                    .total_cmp(&track_energy(b, features))
                    .then_with(|| track_bpm(a, features).total_cmp(&track_bpm(b, features)))
            });
            tracks
        }
        FlowMode::ChillDescent => {
            tracks.sort_by(|a, b| {
                track_energy(b, features)
                    .total_cmp(&track_energy(a, features))
                    .then_with(|| track_bpm(b, features).total_cmp(&track_bpm(a, features)))
            });
            tracks
        }
        FlowMode::WarmupPeakCooldown => {
            let intensity = |t: &Track| -> f32 {
                let norm_bpm = ((track_bpm(t, features) - 60.0) / 120.0).clamp(0.0, 1.0);
                0.65 * track_energy(t, features) + 0.35 * norm_bpm
            };
            tracks.sort_by(|a, b| intensity(a).total_cmp(&intensity(b)));
            if n < 3 {
                return tracks;
            }
            let n_warm = ((n as f32) * 0.30).round().max(1.0) as usize;
            let n_cool = ((n as f32) * 0.30).round().max(1.0) as usize;
            let n_peak = n.saturating_sub(n_warm + n_cool).max(1);
            let split_at = n.saturating_sub(n_peak);
            let peak_pool = tracks.split_off(split_at);
            let lower_pool = tracks;

            let mut warmup = Vec::new();
            let mut cooldown_asc = Vec::new();
            for (idx, t) in lower_pool.into_iter().enumerate() {
                if idx % 2 == 0 {
                    warmup.push(t);
                } else {
                    cooldown_asc.push(t);
                }
            }
            cooldown_asc.reverse();

            let mut peak_left = Vec::new();
            let mut peak_right = Vec::new();
            for (idx, t) in peak_pool.into_iter().enumerate() {
                if idx % 2 == 0 {
                    peak_left.push(t);
                } else {
                    peak_right.push(t);
                }
            }
            peak_right.reverse();

            let mut out = Vec::with_capacity(n);
            out.extend(warmup);
            out.extend(peak_left);
            out.extend(peak_right);
            out.extend(cooldown_asc);
            out
        }
        FlowMode::Harmonic => {
            let mut remaining = tracks;
            let mut ordered = Vec::with_capacity(n);
            ordered.push(remaining.remove(0));
            while !remaining.is_empty() {
                let cur = ordered.last().expect("ordered is non-empty");
                let c_cur = track_camelot(cur, features);
                let b_cur = track_bpm(cur, features);
                let e_cur = track_energy(cur, features);
                let pa_cur = primary_artist(cur);

                let best_idx = remaining
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| {
                        let cost = |cand: &Track| -> f32 {
                            let c_cand = track_camelot(cand, features);
                            let same_art = if primary_artist(cand) == pa_cur {
                                25.0
                            } else {
                                0.0
                            };
                            (camelot_distance(c_cur, c_cand) as f32) * 15.0
                                + (b_cur - track_bpm(cand, features)).abs() * 0.5
                                + (e_cur - track_energy(cand, features)).abs() * 20.0
                                + same_art
                        };
                        cost(a).total_cmp(&cost(b))
                    })
                    .map(|(idx, _)| idx)
                    .unwrap_or(0);
                ordered.push(remaining.remove(best_idx));
            }
            ordered
        }
        FlowMode::ArtistSpacedShuffle => {
            let mut pool = tracks;
            let mut ordered = Vec::with_capacity(n);
            while !pool.is_empty() {
                let prev_art = ordered.last().map(primary_artist);
                let pick_idx = prev_art
                    .as_deref()
                    .and_then(|prev| pool.iter().position(|t| primary_artist(t) != prev))
                    .unwrap_or(0);
                ordered.push(pool.remove(pick_idx));
            }
            ordered
        }
    }
}

#[cfg(test)]
mod tests {
    use spite_api::SimpleArtist;

    use super::*;

    fn mk_track(id: &str, artist: &str) -> Track {
        Track {
            id: id.to_owned(),
            uri: format!("spotify:track:{id}"),
            name: format!("Track {id}"),
            artists: vec![SimpleArtist {
                name: artist.to_owned(),
                ..SimpleArtist::default()
            }],
            ..Track::default()
        }
    }

    fn mk_af(id: &str, bpm: f32, energy: f32, key: i32, mode: i32) -> AudioFeaturesRow {
        AudioFeaturesRow {
            track_id: id.to_owned(),
            bpm: Some(bpm),
            energy: Some(energy),
            danceability: Some(0.6),
            valence: Some(0.5),
            acousticness: Some(0.1),
            instrumentalness: None,
            speechiness: None,
            liveness: None,
            loudness: None,
            key_pc: Some(key),
            mode: Some(mode),
            source: "reccobeats".to_owned(),
            fetched_at: 1_700_000_000,
        }
    }

    #[test]
    fn camelot_mapping_and_wheel_distance_work() {
        assert_eq!(spotify_key_to_camelot(0, 1), Some((8, 'B'))); // C major = 8B
        assert_eq!(spotify_key_to_camelot(9, 0), Some((8, 'A'))); // A minor = 8A
        assert_eq!(
            format_camelot_label(Some(9), Some(0)).as_deref(),
            Some("8A")
        );
        assert_eq!(camelot_distance(Some((8, 'B')), Some((8, 'B'))), 0);
        assert_eq!(camelot_distance(Some((8, 'B')), Some((8, 'A'))), 1);
        assert_eq!(camelot_distance(Some((12, 'A')), Some((1, 'A'))), 1);
    }

    #[test]
    fn energy_ramp_descent_harmonic_and_artist_spaced_order_tracks() {
        let t1 = mk_track("t1", "Alpha");
        let t2 = mk_track("t2", "Alpha");
        let t3 = mk_track("t3", "Beta");
        let t4 = mk_track("t4", "Gamma");

        let mut features = HashMap::new();
        features.insert("t1".into(), mk_af("t1", 100.0, 0.25, 0, 1)); // 8B
        features.insert("t2".into(), mk_af("t2", 140.0, 0.90, 6, 1)); // 2B (far)
        features.insert("t3".into(), mk_af("t3", 102.0, 0.30, 9, 0)); // 8A (adjacent to 8B)
        features.insert("t4".into(), mk_af("t4", 125.0, 0.65, 7, 1)); // 9B

        let ramp = sequence_tracks(
            vec![t2.clone(), t1.clone(), t4.clone(), t3.clone()],
            &features,
            FlowMode::EnergyRamp,
        );
        assert_eq!(ramp[0].id, "t1");
        assert_eq!(ramp[3].id, "t2");

        let descent = sequence_tracks(
            vec![t1.clone(), t2.clone(), t3.clone(), t4.clone()],
            &features,
            FlowMode::ChillDescent,
        );
        assert_eq!(descent[0].id, "t2");
        assert_eq!(descent[3].id, "t1");

        let harmonic = sequence_tracks(
            vec![t1.clone(), t2.clone(), t3.clone(), t4.clone()],
            &features,
            FlowMode::Harmonic,
        );
        assert_eq!(harmonic[0].id, "t1");
        assert_eq!(harmonic[1].id, "t3");

        let spaced = sequence_tracks(
            vec![t1, t2, t3, t4],
            &features,
            FlowMode::ArtistSpacedShuffle,
        );
        assert_ne!(spaced[0].artists[0].name, spaced[1].artists[0].name);
    }
}
