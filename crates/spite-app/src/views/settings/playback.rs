use egui::{Align, Color32, Layout, Ui, vec2};

use crate::bridge::UiRequest;
use crate::fonts;
use crate::state::UiState;
use crate::theme;
use crate::views::widgets;

use super::section_card;

pub(super) fn draw_playback(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "Player Bar & Audio",
            16.5,
            theme::text(),
        ));
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Player Bar Style:",
                13.5,
                theme::text_dim(),
            ));
            for (key, label) in [
                ("theme", "Theme default"),
                ("docked", "Docked"),
                ("floating", "Floating capsule"),
            ] {
                let selected = state.app.settings.player_bar_mode == key;
                if widgets::chip(ui, label, selected, accent).clicked() {
                    state.app.settings.player_bar_mode = key.to_owned();
                    state.app.settings.floating_player_bar = key == "floating";
                    reqs.push(UiRequest::SetPlayerBarMode(key.to_owned()));
                }
            }
        });
        ui.add_space(14.0);

        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Soloist Audio Cache Limit (MB, 0 = unlimited):",
                13.0,
                theme::text_dim(),
            ));
            widgets::text_input(ui, &mut state.cache_limit_input, 104.0, "2048");
            if widgets::secondary_btn(ui, "Save Limit").clicked()
                && let Ok(mb) = state.cache_limit_input.trim().parse::<u64>()
            {
                reqs.push(UiRequest::SaveCacheLimit(mb));
            }
        });
        ui.add_space(14.0);

        if !state.local_audio_devices_loaded {
            state.local_audio_devices_loaded = true;
            reqs.push(UiRequest::LoadLocalAudioDevices);
        }
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Audio Output Device (Local Files):",
                13.0,
                theme::text_dim(),
            ));
            let active_dev = state
                .app
                .settings
                .audio_output_device_id
                .clone()
                .unwrap_or_else(|| "System Default".to_owned());
            egui::ComboBox::from_id_salt("local_audio_device_combo")
                .selected_text(&active_dev)
                .width(260.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(
                            state.app.settings.audio_output_device_id.is_none(),
                            "System Default",
                        )
                        .clicked()
                    {
                        state.app.settings.audio_output_device_id = None;
                        reqs.push(UiRequest::SetAudioOutputDevice(None));
                    }
                    for dev in &state.local_audio_devices {
                        let sel = state.app.settings.audio_output_device_id.as_deref()
                            == Some(dev.as_str());
                        if ui.selectable_label(sel, dev).clicked() {
                            state.app.settings.audio_output_device_id = Some(dev.clone());
                            reqs.push(UiRequest::SetAudioOutputDevice(Some(dev.clone())));
                        }
                    }
                });
            if widgets::secondary_btn(ui, "Refresh").clicked() {
                reqs.push(UiRequest::LoadLocalAudioDevices);
            }
            if widgets::secondary_btn(ui, "Windows Volume Mixer").clicked() {
                reqs.push(UiRequest::OpenExternalUrl(
                    "ms-settings:apps-volume".to_owned(),
                ));
            }
        });
    });

    ui.add_space(16.0);

    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "Local Audio Transitions, DSP & Content",
            16.5,
            theme::text(),
        ));
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut gapless = state.app.settings.gapless_playback;
            if widgets::toggle_switch(ui, &mut gapless, accent).changed() {
                state.app.settings.gapless_playback = gapless;
                reqs.push(UiRequest::SetGaplessPlayback(gapless));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Gapless playback (Local Files)",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Pre-queues the next local track onto the active audio sink for zero-gap album transitions when Crossfade is 0s.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 6.0);
            ui.label(fonts::rich_regular(
                "Crossfade (Local Files):",
                13.5,
                theme::text_dim(),
            ));
            let mut xfade = state.app.settings.crossfade_secs as i32;
            let slider = egui::Slider::new(&mut xfade, 0..=12).suffix(" s");
            if ui.add(slider).changed() {
                let secs = xfade.clamp(0, 12) as u8;
                state.app.settings.crossfade_secs = secs;
                reqs.push(UiRequest::SetCrossfadeSecs(secs));
            }
        });
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut mono = state.app.settings.mono_audio;
            if widgets::toggle_switch(ui, &mut mono, accent).changed() {
                state.app.settings.mono_audio = mono;
                reqs.push(UiRequest::SetMonoAudio(mono));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Mono audio (Local Files)",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Combines left and right stereo channels into identical mono output.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Volume Normalization Level (Local Files):",
                13.5,
                theme::text_dim(),
            ));
            for (key, label) in [
                ("quiet", "Quiet (-19 LUFS)"),
                ("normal", "Normal (-14 LUFS)"),
                ("loud", "Loud (-11 LUFS)"),
            ] {
                let sel = state
                    .app
                    .settings
                    .normalization_level
                    .eq_ignore_ascii_case(key);
                if widgets::chip(ui, label, sel, accent).clicked() {
                    state.app.settings.normalization_level = key.to_owned();
                    reqs.push(UiRequest::SetNormalizationLevel(key.to_owned()));
                }
            }
        });
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut allow_exp = state.app.settings.allow_explicit;
            if widgets::toggle_switch(ui, &mut allow_exp, accent).changed() {
                state.app.settings.allow_explicit = allow_exp;
                reqs.push(UiRequest::SetAllowExplicit(allow_exp));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Allow explicit content",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "When off, explicit tracks are skipped in Autoplay and Radio mixes.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
    });
}

pub(super) fn draw_shortcuts(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    if let Some((is_global, action_id)) = state.shortcut_capture_target.clone() {
        let mut captured: Option<crate::keybindings::ShortcutChord> = None;
        let mut cancel = false;
        ui.input(|i| {
            if i.key_pressed(egui::Key::Escape) {
                cancel = true;
                return;
            }
            for ev in &i.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = ev
                {
                    captured = Some(crate::keybindings::ShortcutChord {
                        ctrl: modifiers.ctrl || modifiers.command,
                        alt: modifiers.alt,
                        shift: modifiers.shift,
                        key: *key,
                    });
                    break;
                }
            }
        });
        if cancel {
            state.shortcut_capture_target = None;
        } else if let Some(chord) = captured {
            let formatted = chord.format();
            if is_global && let Some(problem) = chord.global_hotkey_problem() {
                state.set_error(problem);
            } else if is_global {
                state
                    .app
                    .settings
                    .global_hotkeys
                    .insert(action_id, formatted);
                reqs.push(UiRequest::SetGlobalHotkeys(
                    state.app.settings.global_hotkeys.clone(),
                ));
            } else {
                state.app.settings.keybindings.insert(action_id, formatted);
                reqs.push(UiRequest::SetKeybindings(
                    state.app.settings.keybindings.clone(),
                ));
            }
            state.shortcut_capture_target = None;
        }
    }

    let conflicts = |overrides, global| {
        crate::keybindings::detect_conflicts(&crate::keybindings::effective_bindings(
            overrides, global,
        ))
    };
    let in_app_conflicts = conflicts(&state.app.settings.keybindings, false);
    let global_conflicts = conflicts(&state.app.settings.global_hotkeys, true);

    section_card(ui, |ui| {
        widgets::row_centered(ui, 30.0, |ui| {
            ui.label(fonts::rich_semibold(
                "Keyboard Shortcuts & Windows Global Hotkeys",
                16.5,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::secondary_btn(ui, "Reset to Defaults").clicked() {
                    state.app.settings.keybindings.clear();
                    state.app.settings.global_hotkeys.clear();
                    reqs.push(UiRequest::SetKeybindings(std::collections::BTreeMap::new()));
                    reqs.push(UiRequest::SetGlobalHotkeys(
                        std::collections::BTreeMap::new(),
                    ));
                    state.set_toast("Reset all shortcuts to defaults.");
                }
            });
        });
        ui.add_space(4.0);
        ui.label(fonts::rich_regular(
            "Click any shortcut button and press your desired key combination (Esc to cancel). Global Hotkeys work system-wide on Windows via RegisterHotKey.",
            12.0,
            theme::text_faint(),
        ));

        if !in_app_conflicts.is_empty() || !global_conflicts.is_empty() {
            ui.add_space(8.0);
            ui.label(fonts::rich_semibold(
                format!(
                    "Warning: {} shortcut conflict(s) detected.",
                    in_app_conflicts.len() + global_conflicts.len()
                ),
                12.5,
                Color32::from_rgb(245, 166, 35),
            ));
        }

        ui.add_space(12.0);
        for &(action_id, label, def_in_app, def_global) in crate::keybindings::SHORTCUT_ACTIONS {
            let cur_in_app = crate::keybindings::effective_binding(
                &state.app.settings.keybindings,
                action_id,
                def_in_app,
            );
            let cur_global = crate::keybindings::effective_binding(
                &state.app.settings.global_hotkeys,
                action_id,
                def_global,
            );
            let capturing_app = state
                .shortcut_capture_target
                .as_ref()
                .is_some_and(|(g, id)| !*g && id == action_id);
            let capturing_glob = state
                .shortcut_capture_target
                .as_ref()
                .is_some_and(|(g, id)| *g && id == action_id);

            widgets::row_centered(ui, 34.0, |ui| {
                ui.label(fonts::rich_semibold(label, 13.0, theme::text()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let glob_lbl = if capturing_glob {
                        "Press keys…".to_owned()
                    } else if cur_global.is_empty() {
                        "Global: Unset".to_owned()
                    } else {
                        format!("Global: {cur_global}")
                    };
                    if widgets::chip(ui, &glob_lbl, capturing_glob, accent).clicked() {
                        state.shortcut_capture_target = Some((true, action_id.to_owned()));
                    }
                    let app_lbl = if capturing_app {
                        "Press keys…".to_owned()
                    } else {
                        format!("App: {cur_in_app}")
                    };
                    if widgets::chip(ui, &app_lbl, capturing_app, accent).clicked() {
                        state.shortcut_capture_target = Some((false, action_id.to_owned()));
                    }
                });
            });
            ui.add_space(4.0);
        }
    });
}
