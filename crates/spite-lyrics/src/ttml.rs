//! TTML (Apple-style word/syllable-synced XML) parser for Unison and rich lyrics.

use roxmltree::{Document, Node};

use crate::{LyricLine, LyricWord, Lyrics, LyricsProvider, SyncKind};

/// Parses TTML time expressions (`HH:MM:SS.mmm`, `MM:SS.mmm`, `SS.mmm`, `12.3s`, `1230ms`).
pub fn parse_ttml_time_ms(raw: &str) -> Option<u32> {
    let raw = raw.trim();
    if let Some(ms_str) = raw.strip_suffix("ms") {
        let v: f64 = ms_str.trim().parse().ok()?;
        return Some(v.max(0.0).round() as u32);
    }
    if let Some(s_str) = raw.strip_suffix('s') {
        let v: f64 = s_str.trim().parse().ok()?;
        return Some((v.max(0.0) * 1000.0).round() as u32);
    }

    let parts: Vec<&str> = raw.split(':').collect();
    match parts.len() {
        1 => {
            let secs: f64 = parts[0].parse().ok()?;
            Some((secs.max(0.0) * 1000.0).round() as u32)
        }
        2 => {
            let mins: u32 = parts[0].parse().ok()?;
            let secs: f64 = parts[1].parse().ok()?;
            Some(
                mins.saturating_mul(60_000)
                    .saturating_add((secs.max(0.0) * 1000.0).round() as u32),
            )
        }
        3 => {
            let hours: u32 = parts[0].parse().ok()?;
            let mins: u32 = parts[1].parse().ok()?;
            let secs: f64 = parts[2].parse().ok()?;
            Some(
                hours
                    .saturating_mul(3_600_000)
                    .saturating_add(mins.saturating_mul(60_000))
                    .saturating_add((secs.max(0.0) * 1000.0).round() as u32),
            )
        }
        _ => None,
    }
}

fn attr_local<'a>(node: &'a Node<'a, 'a>, local_name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == local_name)
        .map(|a| a.value())
}

fn collect_node_text(node: Node<'_, '_>, out: &mut String) {
    for child in node.children() {
        if child.is_text() {
            if let Some(t) = child.text() {
                out.push_str(t);
            }
        } else if child.is_element() {
            if child.tag_name().name() == "br" {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            } else {
                collect_node_text(child, out);
            }
        }
    }
}

fn collect_spans(
    node: Node<'_, '_>,
    in_bg: bool,
    out_words: &mut Vec<LyricWord>,
    plain: &mut String,
) {
    for child in node.children() {
        if child.is_text() {
            if let Some(text) = child.text()
                && !text.is_empty()
            {
                if text.chars().all(char::is_whitespace) {
                    if let Some(last) = out_words.last_mut()
                        && !last.text.ends_with(' ')
                    {
                        last.text.push(' ');
                    }
                    if !plain.is_empty() && !plain.ends_with(' ') {
                        plain.push(' ');
                    }
                } else {
                    plain.push_str(text);
                }
            }
            continue;
        }
        if !child.is_element() {
            continue;
        }
        let role_bg = attr_local(&child, "role").is_some_and(|r| r == "x-bg");
        let is_bg = in_bg || role_bg;
        let tag = child.tag_name().name();
        if tag == "br" {
            if let Some(last) = out_words.last_mut()
                && !last.text.ends_with(' ')
            {
                last.text.push(' ');
            }
            if !plain.is_empty() && !plain.ends_with(' ') {
                plain.push(' ');
            }
        } else if tag == "span" {
            let begin = attr_local(&child, "begin").and_then(parse_ttml_time_ms);
            let end = attr_local(&child, "end").and_then(parse_ttml_time_ms);
            let has_child_spans = child
                .children()
                .any(|c| c.is_element() && c.tag_name().name() == "span");
            if has_child_spans {
                collect_spans(child, is_bg, out_words, plain);
            } else {
                let mut text = String::new();
                collect_node_text(child, &mut text);
                if !text.is_empty() {
                    plain.push_str(&text);
                    if let (Some(start_ms), Some(end_ms)) = (begin, end) {
                        out_words.push(LyricWord {
                            text,
                            start_ms,
                            end_ms: end_ms.max(start_ms),
                            is_background: is_bg,
                        });
                    }
                }
            }
        } else {
            collect_spans(child, is_bg, out_words, plain);
        }
    }
}

/// Parses a TTML XML payload into normalized word/syllable or line-synced `Lyrics`.
pub fn parse_ttml(xml: &str, provider: LyricsProvider) -> Option<Lyrics> {
    let doc = Document::parse(xml).ok()?;
    let mut lines = Vec::new();
    let mut has_timed_words = false;
    let mut has_subword_syllables = false;

    for node in doc.descendants() {
        if !node.is_element() || node.tag_name().name() != "p" {
            continue;
        }
        let Some(start_ms) = attr_local(&node, "begin").and_then(parse_ttml_time_ms) else {
            continue;
        };
        let end_ms = attr_local(&node, "end")
            .and_then(parse_ttml_time_ms)
            .unwrap_or_else(|| start_ms.saturating_add(3_000))
            .max(start_ms);
        let agent = attr_local(&node, "agent").map(str::to_owned);

        let mut words = Vec::new();
        let mut plain = String::new();
        collect_spans(node, false, &mut words, &mut plain);
        if let Some(last) = words.last_mut() {
            while last.text.ends_with(' ') {
                last.text.pop();
            }
        }

        let text = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            continue;
        }

        if !words.is_empty() {
            has_timed_words = true;
            if words[..words.len().saturating_sub(1)]
                .iter()
                .any(|w| !w.text.ends_with(' ') && !w.text.ends_with('\n'))
            {
                has_subword_syllables = true;
            }
        }

        lines.push(LyricLine {
            start_ms,
            end_ms,
            text,
            words,
            agent,
            romanized: None,
            translation: None,
        });
    }

    if lines.is_empty() {
        return None;
    }
    lines.sort_by_key(|l| l.start_ms);

    let sync_kind = if has_subword_syllables {
        SyncKind::Syllable
    } else if has_timed_words {
        SyncKind::Word
    } else {
        SyncKind::Line
    };

    Some(Lyrics {
        provider,
        sync_kind,
        lines,
        offset_ms: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_word_and_syllable_ttml() {
        let xml = r#"
<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">
  <body>
    <div>
      <p begin="00:01.000" end="00:03.500" ttm:agent="v1">
        <span begin="00:01.000" end="00:01.400">Hel</span><span begin="00:01.400" end="00:01.900">lo</span>
        <span begin="00:02.000" end="00:03.200">world</span>
      </p>
      <p begin="00:04.000" end="00:05.500" ttm:agent="v2">
        <span ttm:role="x-bg"><span begin="00:04.100" end="00:05.200">(yeah)</span></span>
      </p>
    </div>
  </body>
</tt>"#;
        let parsed = parse_ttml(xml, LyricsProvider::Unison).unwrap();
        assert_eq!(parsed.sync_kind, SyncKind::Syllable);
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].text, "Hello world");
        assert_eq!(parsed.lines[0].words.len(), 3);
        assert_eq!(parsed.lines[0].words[0].text, "Hel");
        assert_eq!(parsed.lines[0].words[1].text, "lo ");
        assert_eq!(parsed.lines[0].agent.as_deref(), Some("v1"));
        assert!(parsed.lines[1].words[0].is_background);
    }

    #[test]
    fn parses_line_only_ttml() {
        let xml = r#"
<tt xmlns="http://www.w3.org/ns/ttml">
  <body>
    <div>
      <p begin="1.5s" end="4.2s">First sung line</p>
      <p begin="4500ms" end="8000ms">Second sung line</p>
    </div>
  </body>
</tt>"#;
        let parsed = parse_ttml(xml, LyricsProvider::Unison).unwrap();
        assert_eq!(parsed.sync_kind, SyncKind::Line);
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].start_ms, 1_500);
        assert_eq!(parsed.lines[1].start_ms, 4_500);
    }

    #[test]
    fn word_synced_ttml_without_trailing_space_stays_word_kind() {
        let xml = r#"
<tt xmlns="http://www.w3.org/ns/ttml">
  <body>
    <div>
      <p begin="00:01.000" end="00:03.000">
        <span begin="00:01.000" end="00:01.800">Hello</span>
        <span begin="00:02.000" end="00:03.000">world</span>
      </p>
    </div>
  </body>
</tt>"#;
        let parsed = parse_ttml(xml, LyricsProvider::Unison).unwrap();
        assert_eq!(parsed.sync_kind, SyncKind::Word);
        assert_eq!(parsed.lines[0].words.len(), 2);
        assert_eq!(parsed.lines[0].words[0].text, "Hello ");
        assert_eq!(parsed.lines[0].words[1].text, "world");

        let tight = r#"
<tt xmlns="http://www.w3.org/ns/ttml">
  <body>
    <div>
      <p begin="00:01.000" end="00:03.000"><span begin="00:01.000" end="00:01.800">Hello</span> <span begin="00:02.000" end="00:03.000">world</span></p>
    </div>
  </body>
</tt>"#;
        let parsed_tight = parse_ttml(tight, LyricsProvider::Unison).unwrap();
        assert_eq!(parsed_tight.sync_kind, SyncKind::Word);
        assert_eq!(parsed_tight.lines[0].words[1].text, "world");
    }
}
