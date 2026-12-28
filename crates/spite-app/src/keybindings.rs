//! Customizable keyboard shortcut chord parser, formatter, and conflict detector.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShortcutChord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: egui::Key,
}

#[allow(dead_code)]
impl ShortcutChord {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut key = None;

        for part in raw.split('+').map(str::trim).filter(|s| !s.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                other => {
                    key = parse_key(other);
                    key?;
                }
            }
        }

        Some(Self {
            ctrl,
            alt,
            shift,
            key: key?,
        })
    }

    pub fn format(self) -> String {
        let mut parts = Vec::with_capacity(4);
        if self.ctrl {
            parts.push("Ctrl".to_owned());
        }
        if self.alt {
            parts.push("Alt".to_owned());
        }
        if self.shift {
            parts.push("Shift".to_owned());
        }
        parts.push(format!("{:?}", self.key));
        parts.join("+")
    }
}

fn parse_key(token: &str) -> Option<egui::Key> {
    match token {
        "space" => Some(egui::Key::Space),
        "left" => Some(egui::Key::ArrowLeft),
        "right" => Some(egui::Key::ArrowRight),
        "up" => Some(egui::Key::ArrowUp),
        "down" => Some(egui::Key::ArrowDown),
        "comma" | "," => Some(egui::Key::Comma),
        "escape" | "esc" => Some(egui::Key::Escape),
        "a" => Some(egui::Key::A),
        "b" => Some(egui::Key::B),
        "c" => Some(egui::Key::C),
        "d" => Some(egui::Key::D),
        "e" => Some(egui::Key::E),
        "f" => Some(egui::Key::F),
        "g" => Some(egui::Key::G),
        "h" => Some(egui::Key::H),
        "i" => Some(egui::Key::I),
        "j" => Some(egui::Key::J),
        "k" => Some(egui::Key::K),
        "l" => Some(egui::Key::L),
        "m" => Some(egui::Key::M),
        "n" => Some(egui::Key::N),
        "o" => Some(egui::Key::O),
        "p" => Some(egui::Key::P),
        "q" => Some(egui::Key::Q),
        "r" => Some(egui::Key::R),
        "s" => Some(egui::Key::S),
        "t" => Some(egui::Key::T),
        "u" => Some(egui::Key::U),
        "v" => Some(egui::Key::V),
        "w" => Some(egui::Key::W),
        "x" => Some(egui::Key::X),
        "y" => Some(egui::Key::Y),
        "z" => Some(egui::Key::Z),
        _ => None,
    }
}

/// Returns pairs of `(action_a, action_b)` that share the same normalized chord.
#[allow(dead_code)]
pub fn detect_conflicts(bindings: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut conflicts = Vec::new();
    for (action, raw) in bindings {
        if let Some(chord) = ShortcutChord::parse(raw) {
            let norm = chord.format();
            if let Some(prev) = seen.get(&norm) {
                conflicts.push((prev.clone(), action.clone()));
            } else {
                seen.insert(norm, action.clone());
            }
        }
    }
    conflicts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_formats_and_detects_chord_conflicts() {
        let chord = ShortcutChord::parse("ctrl+shift+l").unwrap();
        assert!(chord.ctrl && chord.shift && !chord.alt);
        assert_eq!(chord.key, egui::Key::L);
        assert_eq!(chord.format(), "Ctrl+Shift+L");
        assert!(ShortcutChord::parse("ctrl+").is_none());

        let mut map = BTreeMap::new();
        map.insert("toggle_lyrics".into(), "Ctrl+Shift+L".into());
        map.insert("like_current".into(), "ctrl+shift+l".into());
        let conflicts = detect_conflicts(&map);
        assert_eq!(conflicts.len(), 1);
    }
}
