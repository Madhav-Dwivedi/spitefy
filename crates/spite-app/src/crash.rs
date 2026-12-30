//! Crash / panic reporting to OS data logs (`last-crash.log` + rotated `crash-*.log`).

use std::backtrace::Backtrace;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_CRASH_LOGS: usize = 10;

/// Installs a global panic hook that writes a diagnostic log (without secrets or env dumps)
/// into `logs_dir/crash-<unix_secs>.log` and `logs_dir/last-crash.log`, keeping at most 10 files.
pub fn install_panic_hook(logs_dir: PathBuf) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = panic_payload(info);
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_owned());
        let thread = std::thread::current()
            .name()
            .map(str::to_owned)
            .unwrap_or_else(|| "<unnamed>".to_owned());
        let backtrace = Backtrace::force_capture();
        let unix_secs = unix_timestamp_secs();

        let report = format_crash_report(
            unix_secs,
            "panic",
            &thread,
            &location,
            &payload,
            &backtrace.to_string(),
        );
        if let Err(err) = write_crash_file(&logs_dir, unix_secs, &report) {
            eprintln!("spitefy: failed to write crash log: {err}");
        }
        prev(info);
    }));
}

/// Logs a fatal startup / runtime error to `logs_dir` when the app exits abnormally without panicking.
pub fn log_fatal_error(logs_dir: &Path, context: &str, err: &dyn fmt::Display) {
    let unix_secs = unix_timestamp_secs();
    let thread = std::thread::current()
        .name()
        .map(str::to_owned)
        .unwrap_or_else(|| "main".to_owned());
    let backtrace = Backtrace::force_capture();
    let report = format_crash_report(
        unix_secs,
        "fatal",
        &thread,
        context,
        &err.to_string(),
        &backtrace.to_string(),
    );
    let _ = write_crash_file(logs_dir, unix_secs, &report);
}

fn panic_payload(info: &std::panic::PanicHookInfo<'_>) -> String {
    if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Formats UTC `YYYY-MM-DD HH:MM:SS UTC` using Howard Hinnant's civil-from-days algorithm.
pub fn format_utc_timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02}:{sec:02} UTC")
}

fn redact_secrets(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for token in raw.split_inclusive(char::is_whitespace) {
        let lower = token.to_ascii_lowercase();
        if lower.contains("access_token=")
            || lower.contains("refresh_token=")
            || lower.contains("api_key=")
            || lower.contains("client_secret=")
            || lower.starts_with("bq") && token.trim().len() > 40
            || (lower.contains("://") && lower.contains('@'))
        {
            out.push_str("[REDACTED] ");
        } else {
            out.push_str(token);
        }
    }
    // Scrub "Bearer <token>" and "Token <token>" using a forward cursor so multiple headers
    // and consecutive whitespace are always redacted.
    let mut cleaned = out;
    for scheme in ["bearer", "token"] {
        let scheme_len = scheme.len();
        let mut cursor = 0usize;
        while cursor < cleaned.len() {
            let lower_tail = cleaned[cursor..].to_ascii_lowercase();
            let Some(rel) = lower_tail.find(scheme) else {
                break;
            };
            let idx = cursor + rel;
            let after_scheme = idx + scheme_len;
            // Require word boundary before scheme.
            let prev_ok = idx == 0
                || !cleaned[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            let ws_len = cleaned[after_scheme..]
                .find(|c: char| !c.is_whitespace())
                .unwrap_or(cleaned.len() - after_scheme);
            if !prev_ok || ws_len == 0 {
                cursor = after_scheme.min(cleaned.len());
                continue;
            }
            let start = after_scheme + ws_len;
            if start >= cleaned.len() {
                break;
            }
            let end = cleaned[start..]
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | ')'))
                .map_or(cleaned.len(), |off| start + off);
            if &cleaned[start..end] == "[REDACTED]" {
                cursor = end;
                continue;
            }
            cleaned.replace_range(start..end, "[REDACTED]");
            cursor = start + "[REDACTED]".len();
        }
    }
    cleaned
}

pub fn format_crash_report(
    unix_secs: u64,
    kind: &str,
    thread: &str,
    location: &str,
    message: &str,
    backtrace: &str,
) -> String {
    let safe_message = redact_secrets(message);
    format!(
        "spitefy crash report ({kind})\n\
         version:   {}\n\
         os/arch:   {}/{}\n\
         timestamp: {} (unix {unix_secs})\n\
         thread:    {thread}\n\
         location:  {location}\n\
         message:   {safe_message}\n\n\
         backtrace:\n{backtrace}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        format_utc_timestamp(unix_secs),
    )
}

pub fn write_crash_file(logs_dir: &Path, unix_secs: u64, report: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(logs_dir)?;
    let last_path = logs_dir.join("last-crash.log");
    let _ = std::fs::write(&last_path, report);

    let mut path = logs_dir.join(format!("crash-{unix_secs}.log"));
    if path.exists() {
        for seq in 1..=100u32 {
            let candidate = logs_dir.join(format!("crash-{unix_secs}-{seq}.log"));
            if !candidate.exists() {
                path = candidate;
                break;
            }
        }
    }
    std::fs::write(&path, report)?;
    prune_old_crash_logs(logs_dir, MAX_CRASH_LOGS);
    Ok(path)
}

fn prune_old_crash_logs(logs_dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(logs_dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("crash-") && n.ends_with(".log"))
        })
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort();
    let to_remove = files.len() - keep;
    for old in &files[..to_remove] {
        let _ = std::fs::remove_file(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_utc_and_crash_report_cleanly() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(
            format_utc_timestamp(1_766_100_000),
            "2025-12-18 23:20:00 UTC"
        );
        let report = format_crash_report(
            1_766_100_000,
            "panic",
            "main",
            "src/main.rs:42:5",
            "boom",
            "stack trace line",
        );
        assert!(report.contains("spitefy crash report (panic)"));
        assert!(report.contains("location:  src/main.rs:42:5"));
        assert!(report.contains("message:   boom"));
    }

    #[test]
    fn writes_last_crash_and_prunes_beyond_ten_files() {
        let dir = std::env::temp_dir().join(format!("spitefy_crash_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        for i in 0..14u64 {
            let report = format_crash_report(1000 + i, "panic", "worker", "loc", "err", "bt");
            write_crash_file(&dir, 1000 + i, &report).unwrap();
        }

        assert!(dir.join("last-crash.log").is_file());
        let crash_files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("crash-") && n.ends_with(".log"))
            })
            .collect();
        assert_eq!(crash_files.len(), MAX_CRASH_LOGS);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
