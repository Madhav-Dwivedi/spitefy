//! Customizable keyboard shortcut chord parser, formatter, and conflict detector.

use std::collections::BTreeMap;

/// Canonical shortcut action descriptors `(id, label, default_in_app, default_global)`.
pub const SHORTCUT_ACTIONS: &[(&str, &str, &str, &str)] = &[
    ("play_pause", "Play / Pause", "Space", "Ctrl+Alt+P"),
    ("next_track", "Next Track", "Ctrl+Right", "Ctrl+Alt+Right"),
    ("prev_track", "Previous Track", "Ctrl+Left", "Ctrl+Alt+Left"),
    ("focus_search", "Focus Search", "Ctrl+L", ""),
    ("command_palette", "Command Palette", "Ctrl+K", ""),
    ("toggle_lyrics", "Toggle Lyrics Drawer", "Ctrl+Shift+L", ""),
    ("toggle_queue", "Toggle Queue Drawer", "Ctrl+Shift+Q", ""),
    ("toggle_mini_player", "Toggle Mini Player", "Ctrl+M", ""),
    ("like_current", "Like / Unlike Current Track", "Ctrl+Shift+H", ""),
];

pub fn effective_binding(overrides: &BTreeMap<String, String>, action_id: &str, default: &str) -> String {
    overrides
        .get(action_id)
        .cloned()
        .unwrap_or_else(|| default.to_owned())
}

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

    /// Maps this chord to Win32 `(MOD_* bitmask, VK_* virtual-key code)` for `RegisterHotKey`.
    pub fn to_win32_vk(self) -> Option<(u32, u32)> {
        let mut mods = 0x4000u32; // MOD_NOREPEAT
        if self.alt {
            mods |= 0x0001; // MOD_ALT
        }
        if self.ctrl {
            mods |= 0x0002; // MOD_CONTROL
        }
        if self.shift {
            mods |= 0x0004; // MOD_SHIFT
        }
        let vk = match self.key {
            egui::Key::Space => 0x20,
            egui::Key::ArrowLeft => 0x25,
            egui::Key::ArrowUp => 0x26,
            egui::Key::ArrowRight => 0x27,
            egui::Key::ArrowDown => 0x28,
            egui::Key::A => 0x41,
            egui::Key::B => 0x42,
            egui::Key::C => 0x43,
            egui::Key::D => 0x44,
            egui::Key::E => 0x45,
            egui::Key::F => 0x46,
            egui::Key::G => 0x47,
            egui::Key::H => 0x48,
            egui::Key::I => 0x49,
            egui::Key::J => 0x4A,
            egui::Key::K => 0x4B,
            egui::Key::L => 0x4C,
            egui::Key::M => 0x4D,
            egui::Key::N => 0x4E,
            egui::Key::O => 0x4F,
            egui::Key::P => 0x50,
            egui::Key::Q => 0x51,
            egui::Key::R => 0x52,
            egui::Key::S => 0x53,
            egui::Key::T => 0x54,
            egui::Key::U => 0x55,
            egui::Key::V => 0x56,
            egui::Key::W => 0x57,
            egui::Key::X => 0x58,
            egui::Key::Y => 0x59,
            egui::Key::Z => 0x5A,
            _ => return None,
        };
        Some((mods, vk))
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
        assert_eq!(chord.to_win32_vk(), Some((0x4000 | 0x0002 | 0x0004, 0x4C)));
        assert!(ShortcutChord::parse("ctrl+").is_none());

        let mut map = BTreeMap::new();
        map.insert("toggle_lyrics".into(), "Ctrl+Shift+L".into());
        map.insert("like_current".into(), "ctrl+shift+l".into());
        let conflicts = detect_conflicts(&map);
        assert_eq!(conflicts.len(), 1);
    }
}
