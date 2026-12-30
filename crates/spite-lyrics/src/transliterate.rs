//! Pure-Rust offline lyrics romanization for non-Latin scripts:
//! - Japanese (Kanji, Hiragana, Katakana -> Romaji via `kakasi`)
//! - Korean (Hangul -> Revised Romanization via Unicode Jamo decomposition)
//! - Chinese (Hanzi -> Pinyin via `pinyin`)
//! - Cyrillic (Russian/Ukrainian -> Latin)

use pinyin::ToPinyin;

use crate::Lyrics;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScriptKind {
    LatinOrOther,
    Japanese,
    Korean,
    Chinese,
    Cyrillic,
}

fn detect_script(text: &str) -> ScriptKind {
    let mut has_kana = false;
    let mut has_han = false;
    let mut has_hangul = false;
    let mut has_cyrillic = false;

    for ch in text.chars() {
        let cp = ch as u32;
        if (0x3040..=0x309F).contains(&cp) || (0x30A0..=0x30FF).contains(&cp) {
            has_kana = true;
        } else if (0xAC00..=0xD7A3).contains(&cp) || (0x1100..=0x11FF).contains(&cp) {
            has_hangul = true;
        } else if (0x4E00..=0x9FFF).contains(&cp) || (0x3400..=0x4DBF).contains(&cp) {
            has_han = true;
        } else if (0x0400..=0x04FF).contains(&cp) {
            has_cyrillic = true;
        }
    }

    if has_kana {
        ScriptKind::Japanese
    } else if has_hangul {
        ScriptKind::Korean
    } else if has_han {
        ScriptKind::Chinese
    } else if has_cyrillic {
        ScriptKind::Cyrillic
    } else {
        ScriptKind::LatinOrOther
    }
}

/// Romanizes a single lyric line if it contains non-Latin script (Japanese, Korean, Chinese, Cyrillic).
/// Returns `None` if the line is already Latin/ASCII or empty.
pub fn romanize_line(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let out = match detect_script(trimmed) {
        ScriptKind::LatinOrOther => return None,
        ScriptKind::Japanese => romanize_japanese(trimmed),
        ScriptKind::Korean => romanize_korean(trimmed),
        ScriptKind::Chinese => romanize_chinese(trimmed),
        ScriptKind::Cyrillic => romanize_cyrillic(trimmed),
    };
    let clean = normalize_spaces(&out);
    if clean.is_empty() || clean == trimmed {
        None
    } else {
        Some(clean)
    }
}

/// Populates `romanized` on all non-Latin lines of `lyrics` in place.
pub fn romanize_lyrics(lyrics: &mut Lyrics) {
    // If any line has Kana, treat Kanji-only lines in the same song as Japanese too.
    let song_is_japanese = lyrics
        .lines
        .iter()
        .any(|l| detect_script(&l.text) == ScriptKind::Japanese);

    for line in &mut lyrics.lines {
        if line.romanized.is_some() {
            continue;
        }
        let trimmed = line.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let script = detect_script(trimmed);
        let rom = if song_is_japanese && script == ScriptKind::Chinese {
            let r = normalize_spaces(&romanize_japanese(trimmed));
            (!r.is_empty() && r != trimmed).then_some(r)
        } else {
            romanize_line(trimmed)
        };
        line.romanized = rom;
    }
}

fn romanize_japanese(text: &str) -> String {
    kakasi::convert(text).romaji
}

fn romanize_chinese(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut prev_was_pinyin = false;
    for ch in text.chars() {
        if let Some(py) = ch.to_pinyin() {
            if prev_was_pinyin && !out.ends_with(' ') {
                out.push(' ');
            }
            out.push_str(py.with_tone());
            prev_was_pinyin = true;
        } else {
            if prev_was_pinyin && ch.is_alphanumeric() {
                out.push(' ');
            }
            out.push(ch);
            prev_was_pinyin = false;
        }
    }
    out
}

/// Algorithmic Hangul -> Revised Romanization of Korean (`U+AC00..=U+D7A3`).
fn romanize_korean(text: &str) -> String {
    const INITIALS: [&str; 19] = [
        "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t",
        "p", "h",
    ];
    const MEDIALS: [&str; 21] = [
        "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo",
        "we", "wi", "yu", "eu", "ui", "i",
    ];
    const FINALS: [&str; 28] = [
        "", "k", "k", "k", "n", "n", "n", "t", "l", "l", "l", "l", "l", "l", "l", "l", "m", "p",
        "p", "t", "t", "ng", "t", "t", "k", "t", "p", "t",
    ];

    let mut out = String::with_capacity(text.len() * 2);
    for ch in text.chars() {
        let cp = ch as u32;
        if (0xAC00..=0xD7A3).contains(&cp) {
            let s_idx = cp - 0xAC00;
            let lead = (s_idx / 588) as usize;
            let vowel = ((s_idx % 588) / 28) as usize;
            let tail = (s_idx % 28) as usize;
            out.push_str(INITIALS[lead]);
            out.push_str(MEDIALS[vowel]);
            out.push_str(FINALS[tail]);
        } else {
            out.push(ch);
        }
    }
    out
}

fn romanize_cyrillic(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for ch in text.chars() {
        let mapped = match ch {
            'А' => "A",
            'Б' => "B",
            'В' => "V",
            'Г' => "G",
            'Д' => "D",
            'Е' => "Ye",
            'Ё' => "Yo",
            'Ж' => "Zh",
            'З' => "Z",
            'И' => "I",
            'Й' => "Y",
            'К' => "K",
            'Л' => "L",
            'М' => "M",
            'Н' => "N",
            'О' => "O",
            'П' => "P",
            'Р' => "R",
            'С' => "S",
            'Т' => "T",
            'У' => "U",
            'Ф' => "F",
            'Х' => "Kh",
            'Ц' => "Ts",
            'Ч' => "Ch",
            'Ш' => "Sh",
            'Щ' => "Shch",
            'Ъ' | 'ъ' => "",
            'Ы' => "Y",
            'Ь' | 'ь' => "",
            'Э' => "E",
            'Ю' => "Yu",
            'Я' => "Ya",
            'а' => "a",
            'б' => "b",
            'в' => "v",
            'г' => "g",
            'д' => "d",
            'е' => "e",
            'ё' => "yo",
            'ж' => "zh",
            'з' => "z",
            'и' => "i",
            'й' => "y",
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'у' => "u",
            'ф' => "f",
            'х' => "kh",
            'ц' => "ts",
            'ч' => "ch",
            'ш' => "sh",
            'щ' => "shch",
            'ы' => "y",
            'э' => "e",
            'ю' => "yu",
            'я' => "ya",
            'І' => "I",
            'і' => "i",
            'Ї' => "Yi",
            'ї' => "yi",
            'Є' => "Ye",
            'є' => "ye",
            _ => {
                out.push(ch);
                continue;
            }
        };
        out.push_str(mapped);
    }
    out
}

fn normalize_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_latin_returns_none() {
        assert_eq!(romanize_line("Hello world, 123!"), None);
    }

    #[test]
    fn romanizes_japanese_kanji_and_kana() {
        let r = romanize_line("東京の夜").expect("japanese romaji");
        assert!(
            r.to_ascii_lowercase().contains("toukyou") || r.to_ascii_lowercase().contains("tokyo")
        );
        assert!(r.to_ascii_lowercase().contains("yoru"));
    }

    #[test]
    fn romanizes_korean_hangul() {
        let r = romanize_line("안녕하세요").expect("korean romaja");
        assert_eq!(r, "annyeonghaseyo");
    }

    #[test]
    fn romanizes_chinese_hanzi() {
        let r = romanize_line("你好世界").expect("chinese pinyin");
        assert!(r.contains("nǐ") && r.contains("hǎo"));
    }

    #[test]
    fn romanizes_cyrillic() {
        let r = romanize_line("Привет мир").expect("cyrillic latin");
        assert_eq!(r, "Privet mir");
    }
}
