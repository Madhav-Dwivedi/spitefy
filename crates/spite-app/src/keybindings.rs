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
    (
        "like_current",
        "Like / Unlike Current Track",
        "Ctrl+Shift+H",
        "",
    ),
];

pub fn effective_binding(
    overrides: &BTreeMap<String, String>,
    action_id: &str,
    default: &str,
) -> String {
    overrides
        .get(action_id)
        .cloned()
        .unwrap_or_else(|| default.to_owned())
}

/// The shortcut of every action, defaults included. Actions without one are left out.
pub fn effective_bindings(
    overrides: &BTreeMap<String, String>,
    global: bool,
) -> BTreeMap<String, String> {
    SHORTCUT_ACTIONS
        .iter()
        .map(|&(id, _, in_app, system_wide)| {
            let default = if global { system_wide } else { in_app };
            (id.to_owned(), effective_binding(overrides, id, default))
        })
        .filter(|(_, chord)| !chord.trim().is_empty())
        .collect()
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
        parts.push(key_name(self.key));
        parts.join("+")
    }

    pub fn has_command_modifier(self) -> bool {
        self.ctrl || self.alt
    }

    /// Whether exactly this chord was pressed; holding the keys does not repeat it.
    pub fn pressed(self, input: &egui::InputState) -> bool {
        input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. }
                    if *key == self.key
                        && (modifiers.ctrl || modifiers.command) == self.ctrl
                        && modifiers.alt == self.alt
                        && modifiers.shift == self.shift
            )
        })
    }

    /// Why this chord cannot be a system-wide hotkey, if so.
    pub fn global_hotkey_problem(self) -> Option<&'static str> {
        if !self.has_command_modifier() {
            Some("Global hotkeys need Ctrl or Alt, or the key would stop working in other apps.")
        } else if self.to_win32_vk().is_none() {
            Some("Windows cannot use this key as a global hotkey.")
        } else {
            None
        }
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
        use egui::Key;
        let name = self.key.name();
        let vk = match self.key {
            Key::Space => 0x20,
            Key::PageUp => 0x21,
            Key::PageDown => 0x22,
            Key::End => 0x23,
            Key::Home => 0x24,
            Key::ArrowLeft => 0x25,
            Key::ArrowUp => 0x26,
            Key::ArrowRight => 0x27,
            Key::ArrowDown => 0x28,
            Key::Insert => 0x2D,
            Key::Delete => 0x2E,
            Key::Semicolon => 0xBA,
            Key::Equals | Key::Plus => 0xBB,
            Key::Comma => 0xBC,
            Key::Minus => 0xBD,
            Key::Period => 0xBE,
            Key::Slash => 0xBF,
            Key::Backtick => 0xC0,
            Key::OpenBracket => 0xDB,
            Key::Backslash => 0xDC,
            Key::CloseBracket => 0xDD,
            Key::Quote => 0xDE,
            _ => match name.as_bytes() {
                // Letters and digits have their ASCII code.
                [c] if c.is_ascii_alphanumeric() => u32::from(c.to_ascii_uppercase()),
                [b'F', digits @ ..] => {
                    let n: u32 = std::str::from_utf8(digits).ok()?.parse().ok()?;
                    (1..=24).contains(&n).then_some(0x6F + n)?
                }
                _ => return None,
            },
        };
        Some((mods, vk))
    }
}

fn key_name(key: egui::Key) -> String {
    let name = format!("{key:?}");
    name.strip_prefix("Arrow").unwrap_or(&name).to_owned()
}

fn parse_key(token: &str) -> Option<egui::Key> {
    let token = match token {
        "esc" => "escape",
        "," => "comma",
        other => other.strip_prefix("arrow").unwrap_or(other),
    };
    egui::Key::ALL.iter().copied().find(|key| {
        key_name(*key).eq_ignore_ascii_case(token) || key.name().eq_ignore_ascii_case(token)
    })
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

    #[test]
    fn every_key_that_can_be_captured_is_saved_in_a_readable_form() {
        for &key in egui::Key::ALL {
            let chord = ShortcutChord {
                ctrl: true,
                alt: false,
                shift: false,
                key,
            };
            assert_eq!(
                ShortcutChord::parse(&chord.format()),
                Some(chord),
                "{key:?}"
            );
        }
        // Saved by earlier versions.
        assert!(ShortcutChord::parse("Ctrl+Alt+ArrowRight").is_some());
    }

    #[test]
    fn default_hotkeys_can_be_registered_and_bare_keys_cannot() {
        let defaults = effective_bindings(&BTreeMap::new(), true);
        assert_eq!(defaults.len(), 3);
        for raw in defaults.values() {
            assert_eq!(
                ShortcutChord::parse(raw).unwrap().global_hotkey_problem(),
                None
            );
        }
        let vk = |raw: &str| ShortcutChord::parse(raw).unwrap().to_win32_vk().unwrap().1;
        assert_eq!(
            (vk("Ctrl+7"), vk("Ctrl+F12"), vk("Alt+K")),
            (0x37, 0x7B, 0x4B)
        );
        assert!(
            ShortcutChord::parse("K")
                .unwrap()
                .global_hotkey_problem()
                .is_some()
        );
        assert!(detect_conflicts(&effective_bindings(&BTreeMap::new(), false)).is_empty());
    }
}
