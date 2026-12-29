//! Shared UTC epoch and civil-calendar helpers used across workspace crates.

use std::time::{SystemTime, UNIX_EPOCH};

/// Current UTC Unix timestamp in seconds (`i64`).
pub fn now_epoch_secs() -> i64 {
    now_epoch_secs_u64() as i64
}

/// Current UTC Unix timestamp in seconds (`u64`).
pub fn now_epoch_secs_u64() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Howard Hinnant's civil-from-days inverse: days since `1970-01-01` for a Gregorian date.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_from_civil_matches_known_dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 1, 1), 10_957);
        assert_eq!(days_from_civil(2024, 1, 1), 19_723);
        assert_eq!(days_from_civil(2024, 2, 29), 19_782);
    }

    #[test]
    fn now_epoch_secs_is_positive() {
        assert!(now_epoch_secs() > 1_700_000_000);
        assert_eq!(now_epoch_secs() as u64, now_epoch_secs_u64());
    }
}
