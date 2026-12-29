//! Pure-Rust recency, dormancy, and skip-penalty taste scoring.
//!
//! Designed to keep active discovery (Autoplay, Daylist, Daily Mixes, Weekly Discovery)
//! locked onto what the user listens to *now*, while isolating dormant multi-year
//! favorites into `Repeat Rewind` and all-time stats.

use serde::{Deserialize, Serialize};

const SECS_PER_DAY: f64 = 86_400.0;
const DORMANT_FAVORITE_DAYS: f64 = 90.0;
const DORMANT_FAVORITE_MIN_PLAYS: u32 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecencyWindow {
    /// 30-day play half-life with a 60-day dormancy gate (default).
    #[default]
    Current,
    /// 90-day play half-life with a 180-day dormancy gate.
    Balanced,
    /// No dormancy gate; uses slow 365-day play half-life across full history.
    AllTime,
}

impl RecencyWindow {
    pub const ALL: [Self; 3] = [Self::Current, Self::Balanced, Self::AllTime];

    pub fn from_key(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "balanced" | "90d" | "medium" => Self::Balanced,
            "all_time" | "alltime" | "all" => Self::AllTime,
            _ => Self::Current,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Balanced => "balanced",
            Self::AllTime => "all_time",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Current => "Current Vibe (30d)",
            Self::Balanced => "Balanced (90d)",
            Self::AllTime => "All-Time",
        }
    }

    pub fn play_half_life_days(self) -> f64 {
        match self {
            Self::Current => 30.0,
            Self::Balanced => 90.0,
            Self::AllTime => 365.0,
        }
    }

    pub fn dormancy_half_life_days(self) -> Option<f64> {
        match self {
            Self::Current => Some(60.0),
            Self::Balanced => Some(180.0),
            Self::AllTime => None,
        }
    }
}

/// Skip-ratio multiplier in `[0.15, 1.0]`. Only activates once a track has been
/// skipped at least 3 times and skipped >= 60% of the time.
pub fn skip_penalty(completed_plays: u32, skip_count: u32) -> f64 {
    let total = completed_plays.saturating_add(skip_count);
    if total == 0 || skip_count < 3 {
        return 1.0;
    }
    let ratio = f64::from(skip_count) / f64::from(total);
    if ratio >= 0.60 {
        (1.0 - ratio).max(0.15)
    } else {
        1.0
    }
}

/// Computes an active-taste weight for a track from its play timestamps and feedback.
///
/// Unlike slow-decay + ceiling-compressed models, this applies:
/// 1. Uncompressed exponential decay per play using `window.play_half_life_days()`.
/// 2. An explicit dormancy multiplier based on `days_since_last_play` so songs not
///    played in 6+ months fade out of active mixes even if they had hundreds of plays years ago.
/// 3. A skip-ratio penalty for chronically skipped tracks.
pub fn score_track_recency(
    play_timestamps: &[i64],
    last_played_at: Option<i64>,
    completed_plays: u32,
    skip_count: u32,
    window: RecencyWindow,
    now_secs: i64,
) -> f64 {
    let ln2 = std::f64::consts::LN_2;
    let play_hl = window.play_half_life_days();

    let mut play_score = 0.0_f64;
    let mut latest_ts: Option<i64> = last_played_at.filter(|&ts| ts > 0);
    for &ts in play_timestamps {
        if ts <= 0 {
            continue;
        }
        latest_ts = Some(latest_ts.map_or(ts, |prev| prev.max(ts)));
        let delta_days = ((now_secs - ts).max(0) as f64) / SECS_PER_DAY;
        play_score += (-ln2 * delta_days / play_hl).exp();
    }

    // If only aggregate counts exist (no individual timestamps), estimate from last_played_at.
    if play_score == 0.0
        && completed_plays > 0
        && let Some(last) = latest_ts
    {
        let delta_days = ((now_secs - last).max(0) as f64) / SECS_PER_DAY;
        play_score = f64::from(completed_plays) * (-ln2 * delta_days / play_hl).exp();
    }

    if play_score <= 0.0 {
        return 0.0;
    }

    let dormancy_mult = match (window.dormancy_half_life_days(), latest_ts) {
        (Some(dormancy_hl), Some(last)) => {
            let days_since_last = ((now_secs - last).max(0) as f64) / SECS_PER_DAY;
            (-ln2 * days_since_last / dormancy_hl).exp()
        }
        _ => 1.0,
    };

    play_score * dormancy_mult * skip_penalty(completed_plays, skip_count)
}

/// True when a track was once a genuine favorite (>= 3 plays) but has been dormant
/// for at least 90 days — ideal for `Repeat Rewind` rather than active mixes.
pub fn is_dormant_favorite(completed_plays: u32, last_played_at: i64, now_secs: i64) -> bool {
    if completed_plays < DORMANT_FAVORITE_MIN_PLAYS || last_played_at <= 0 {
        return false;
    }
    let days_since_last = ((now_secs - last_played_at).max(0) as f64) / SECS_PER_DAY;
    days_since_last >= DORMANT_FAVORITE_DAYS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dormant_two_year_old_favorite_scores_far_below_current_week_song() {
        let now = 1_800_000_000_i64;
        let two_years_ago = now - (730 * 86_400);
        let old_plays: Vec<i64> = (0..200).map(|i| two_years_ago - i * 3600).collect();

        let this_week_plays: Vec<i64> = (0..10).map(|i| now - (i * 12 * 3600)).collect();

        let old_score = score_track_recency(
            &old_plays,
            Some(two_years_ago),
            200,
            0,
            RecencyWindow::Current,
            now,
        );
        let current_score = score_track_recency(
            &this_week_plays,
            Some(now),
            10,
            0,
            RecencyWindow::Current,
            now,
        );

        assert!(
            old_score < 0.01,
            "2-year-old dormant song should decay to near zero, got {old_score}"
        );
        assert!(
            current_score > 8.0,
            "10 plays this week should stay strong, got {current_score}"
        );
        assert!(current_score > old_score * 1000.0);
    }

    #[test]
    fn chronic_skips_apply_penalty_and_dormant_favorite_detects_rewind() {
        let now = 1_800_000_000_i64;
        assert!((skip_penalty(10, 2) - 1.0).abs() < 1e-6);
        assert!(skip_penalty(2, 8) < 0.25);

        assert!(is_dormant_favorite(12, now - 120 * 86_400, now));
        assert!(!is_dormant_favorite(12, now - 10 * 86_400, now));
        assert!(!is_dormant_favorite(2, now - 200 * 86_400, now));
    }
}
