//! LRC (standard line-synced and enhanced `<mm:ss.xx>` word-synced) and plain-text parser.

use crate::{LyricLine, LyricWord, Lyrics, LyricsProvider, SyncKind};

/// Parses a `mm:ss.xx` or `mm:ss.xxx` timestamp (without brackets) into milliseconds.
pub fn parse_timestamp_ms(raw: &str) -> Option<u32> {
    let raw = raw.trim();
    let (mins_str, sec_part) = raw.split_once(':')?;
    if !mins_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mins: u32 = mins_str.parse().ok()?;
    let (secs_str, frac_ms) = if let Some((s, f)) = sec_part.split_once('.') {
        if !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let frac = match f.len() {
            0 => 0,
            1 => f.parse::<u32>().ok()? * 100,
            2 => f.parse::<u32>().ok()? * 10,
            _ => f[..3].parse::<u32>().ok()?,
        };
        (s, frac)
    } else {
        (sec_part, 0)
    };
    if !secs_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let secs: u32 = secs_str.parse().ok()?;
    Some(
        mins.saturating_mul(60_000)
            .saturating_add(secs.saturating_mul(1_000))
            .saturating_add(frac_ms),
    )
}

fn parse_enhanced_words(body: &str, line_start_ms: u32) -> Option<(String, Vec<LyricWord>)> {
    if !body.contains('<') || !body.contains('>') {
        return None;
    }
    let mut words = Vec::new();
    let mut plain = String::new();
    let mut cursor = 0_usize;
    let mut current_start = line_start_ms;
    let mut found_tag = false;

    while let Some(rel_open) = body[cursor..].find('<') {
        let open = cursor + rel_open;
        let segment = &body[cursor..open];
        if !segment.is_empty() {
            plain.push_str(segment);
            words.push(LyricWord {
                text: segment.to_owned(),
                start_ms: current_start,
                end_ms: current_start,
                is_background: false,
            });
        }
        let Some(rel_close) = body[open + 1..].find('>') else {
            let unclosed = &body[open..];
            plain.push_str(unclosed);
            words.push(LyricWord {
                text: unclosed.to_owned(),
                start_ms: current_start,
                end_ms: current_start,
                is_background: false,
            });
            cursor = body.len();
            break;
        };
        let close = open + 1 + rel_close;
        let tag = &body[open + 1..close];
        if let Some(ts) = parse_timestamp_ms(tag) {
            if let Some(prev) = words.last_mut()
                && prev.end_ms <= prev.start_ms
            {
                prev.end_ms = ts.max(prev.start_ms);
            }
            current_start = ts;
            found_tag = true;
            cursor = close + 1;
        } else {
            let raw_tag = &body[open..=close];
            plain.push_str(raw_tag);
            words.push(LyricWord {
                text: raw_tag.to_owned(),
                start_ms: current_start,
                end_ms: current_start,
                is_background: false,
            });
            cursor = close + 1;
        }
    }

    let tail = &body[cursor..];
    if !tail.is_empty() {
        plain.push_str(tail);
        words.push(LyricWord {
            text: tail.to_owned(),
            start_ms: current_start,
            // Leave end_ms == start_ms so parse_lrc assigns the true line boundary.
            end_ms: current_start,
            is_background: false,
        });
    }

    if found_tag && !words.is_empty() {
        Some((plain.trim().to_owned(), words))
    } else {
        None
    }
}

/// Parses standard LRC or enhanced LRC (`<mm:ss.xx>`) into normalized `Lyrics`.
pub fn parse_lrc(input: &str, provider: LyricsProvider) -> Option<Lyrics> {
    let mut entries: Vec<(u32, String, Vec<LyricWord>)> = Vec::new();
    let mut any_words = false;
    let mut offset_ms: i32 = 0;

    for raw_line in input.lines() {
        let mut rest = raw_line.trim();
        if rest.is_empty() {
            continue;
        }
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..end];
            if let Some(ts) = parse_timestamp_ms(tag) {
                timestamps.push(ts);
                rest = rest[end + 1..].trim_start();
            } else if timestamps.is_empty()
                && let Some((key, val)) = tag.split_once(':')
                && key.trim().eq_ignore_ascii_case("offset")
            {
                if let Ok(parsed) = val.trim().parse::<i32>() {
                    offset_ms = parsed;
                }
                rest = "";
                break;
            } else {
                if timestamps.is_empty() {
                    rest = "";
                }
                break;
            }
        }
        if timestamps.is_empty() {
            continue;
        }
        let body = rest.trim();
        for ts in timestamps {
            if body.is_empty() {
                // Keep empty timestamp markers through sorting so they terminate the
                // preceding lyric line before instrumental breaks.
                entries.push((ts, String::new(), Vec::new()));
            } else if let Some((plain, words)) = parse_enhanced_words(body, ts) {
                any_words = true;
                entries.push((ts, plain, words));
            } else {
                entries.push((ts, body.to_owned(), Vec::new()));
            }
        }
    }

    if entries.is_empty() {
        return None;
    }
    entries.sort_by_key(|e| e.0);

    let len = entries.len();
    let mut lines = Vec::with_capacity(len);
    for i in 0..len {
        let (start_ms, text, mut words) = entries[i].clone();
        if text.is_empty() {
            continue;
        }
        let next_start = entries
            .get(i + 1)
            .map(|e| e.0)
            .unwrap_or_else(|| start_ms.saturating_add(4_000));
        let end_ms = next_start.max(start_ms.saturating_add(400));
        if let Some(last_w) = words.last_mut()
            && last_w.end_ms <= last_w.start_ms
        {
            last_w.end_ms = end_ms;
        }
        lines.push(LyricLine {
            start_ms,
            end_ms,
            text,
            words,
            agent: None,
            romanized: None,
            translation: None,
        });
    }

    if lines.is_empty() {
        return None;
    }

    Some(Lyrics {
        provider,
        sync_kind: if any_words {
            SyncKind::Word
        } else {
            SyncKind::Line
        },
        lines,
        offset_ms,
    })
}

/// Wraps plain unsynced text into `Lyrics` with `SyncKind::Unsynced`.
pub fn parse_plain(input: &str, provider: LyricsProvider) -> Option<Lyrics> {
    let lines: Vec<LyricLine> = input
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| LyricLine {
            start_ms: 0,
            end_ms: 0,
            text: l.to_owned(),
            words: Vec::new(),
            agent: None,
            romanized: None,
            translation: None,
        })
        .collect();

    if lines.is_empty() {
        return None;
    }

    Some(Lyrics {
        provider,
        sync_kind: SyncKind::Unsynced,
        lines,
        offset_ms: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_enhanced_lrc() {
        let standard = "[00:12.50][00:45.00]Chorus line\n[00:20.00]Next verse\n";
        let parsed = parse_lrc(standard, LyricsProvider::Lrclib).unwrap();
        assert_eq!(parsed.sync_kind, SyncKind::Line);
        assert_eq!(parsed.lines.len(), 3);
        assert_eq!(parsed.lines[0].start_ms, 12_500);
        assert_eq!(parsed.lines[0].end_ms, 20_000);
        assert_eq!(parsed.lines[2].start_ms, 45_000);

        let enhanced = "[00:05.00]<00:05.00>Hello <00:05.50>world\n";
        let parsed_w = parse_lrc(enhanced, LyricsProvider::Unison).unwrap();
        assert_eq!(parsed_w.sync_kind, SyncKind::Word);
        assert_eq!(parsed_w.lines[0].words.len(), 2);
        assert_eq!(parsed_w.lines[0].words[0].text, "Hello ");
        assert_eq!(parsed_w.lines[0].words[0].end_ms, 5_500);
        assert_eq!(parsed_w.lines[0].words[1].text, "world");
    }

    #[test]
    fn parses_plain_unsynced_lyrics() {
        let plain = "First line\n\nSecond line\n";
        let parsed = parse_plain(plain, LyricsProvider::Lrclib).unwrap();
        assert_eq!(parsed.sync_kind, SyncKind::Unsynced);
        assert_eq!(parsed.lines.len(), 2);
        assert!(parsed.active_line_at(10_000).is_none());
    }

    #[test]
    fn handles_utf8_timestamps_leading_enhanced_words_and_bracketed_text() {
        assert_eq!(parse_timestamp_ms("00:01.éé"), None);
        assert_eq!(parse_timestamp_ms("00:01.2345"), Some(1_234));

        let enhanced_leading = "[00:05.00]Lead <00:05.50>mid <unclosed\n";
        let parsed = parse_lrc(enhanced_leading, LyricsProvider::Unison).unwrap();
        assert_eq!(parsed.sync_kind, SyncKind::Word);
        assert_eq!(parsed.lines[0].words.len(), 3);
        assert_eq!(parsed.lines[0].words[0].text, "Lead ");
        assert_eq!(parsed.lines[0].words[0].start_ms, 5_000);
        assert_eq!(parsed.lines[0].words[0].end_ms, 5_500);
        assert_eq!(parsed.lines[0].words[1].text, "mid ");
        assert_eq!(parsed.lines[0].words[2].text, "<unclosed");

        let bracketed = "[offset:250]\n[00:10.00][Chorus] Sing along\n";
        let parsed_b = parse_lrc(bracketed, LyricsProvider::Lrclib).unwrap();
        assert_eq!(parsed_b.offset_ms, 250);
        assert_eq!(parsed_b.lines.len(), 1);
        assert_eq!(parsed_b.lines[0].text, "[Chorus] Sing along");
    }
}
