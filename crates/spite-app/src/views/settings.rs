//! Categorized Settings view featuring the 31-theme cover gallery, React to Cover,
//! Light/Dark/System mode, theme.conf editor, renderer/backdrop switches, and Spotify/Soloist setup.

use std::path::Path;

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Image, Layout, Margin, Rect, Sense, Slider,
    Stroke, StrokeKind, Ui, pos2, vec2,
};
use spite_discovery::{DiscoveryPopularity, RecencyWindow};
use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset;
use crate::state::{Route, SettingsCategory, UiState};
use crate::theme::{self, AccentSource, Appearance};
use crate::views::widgets;

pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    draw_inner(ui, state, covers, themes_dir, accent, reqs, true);
}

pub fn draw_embedded(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    draw_inner(ui, state, covers, themes_dir, accent, reqs, false);
}

fn draw_inner(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
    show_title: bool,
) {
    if show_title {
        ui.label(fonts::rich_bold("Settings", 26.0, theme::text()));
        ui.add_space(12.0);
    }

    // Category tabs
    widgets::row_wrapped_centered(ui, 34.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for cat in SettingsCategory::ALL {
            if widgets::chip(ui, cat.label(), state.settings_tab == cat, accent).clicked() {
                state.settings_tab = cat;
            }
        }
    });
    ui.add_space(18.0);

    ui.set_max_width(940.0);

    match state.settings_tab {
        SettingsCategory::Appearance => draw_appearance(ui, state, covers, themes_dir, accent, reqs),
        SettingsCategory::Playback => draw_playback(ui, state, accent, reqs),
        SettingsCategory::Window => draw_window(ui, state, accent, reqs),
        SettingsCategory::Shortcuts => draw_shortcuts(ui, state, accent, reqs),
        SettingsCategory::Spotify => draw_spotify_and_soloist(ui, state, accent, reqs),
        SettingsCategory::Discovery => draw_discovery(ui, state, accent, reqs),
        SettingsCategory::Integrations => draw_integrations(ui, state, accent, reqs),
        SettingsCategory::Data => draw_data(ui, state, themes_dir, accent, reqs),
    }
}

fn draw_appearance(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    // 1. Visual 31-theme cover gallery
    section_card(ui, |ui| {
        let active_p = preset::active();
        ui.label(fonts::rich_semibold("Theme Presets", 17.0, theme::text()));
        ui.add_space(2.0);
        ui.label(fonts::rich_regular(
            format!("Active: {} — {}", active_p.name, active_p.blurb),
            12.5,
            theme::text_dim(),
        ));
        ui.add_space(14.0);

        let presets = preset::all();
        let active_id = active_p.id.as_str();
        let (cols, card_w) = widgets::grid_metrics(ui.available_width(), 168.0, 12.0);
        let card_h = 114.0;
        let mut picked: Option<String> = None;

        for chunk in presets.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for p in chunk {
                    let selected = p.id == active_id;
                    ui.push_id(&p.id, |ui| {
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(card_w, card_h), Sense::click());
                        let hv =
                            theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);

                        if ui.is_rect_visible(rect) {
                            let painter = ui.painter();
                            let cr = CornerRadius::same(10);

                            if let Some(bytes) = preset::cover(&p.id)
                                && let Some(tex) = covers.get_bytes(
                                    ui.ctx(),
                                    &format!("theme_cover:{}", p.id),
                                    bytes,
                                )
                            {
                                Image::new(tex)
                                    .fit_to_exact_size(rect.size())
                                    .corner_radius(cr)
                                    .paint_at(ui, rect);
                            } else {
                                let solid = preset::hex(&p.background.solid)
                                    .unwrap_or(Color32::from_rgb(20, 20, 26));
                                painter.rect_filled(rect, cr, solid);
                            }

                            // Subtle dark legibility scrim at bottom
                            let scrim = Rect::from_min_max(
                                pos2(rect.left(), rect.center().y - 8.0),
                                rect.max,
                            );
                            painter.rect_filled(
                                scrim,
                                CornerRadius {
                                    nw: 0,
                                    ne: 0,
                                    sw: 10,
                                    se: 10,
                                },
                                theme::shade(0.72),
                            );

                            let sel_accent = theme::accent_fg(accent);
                            let border = if selected {
                                Stroke::new(2.0, sel_accent)
                            } else if hv > 0.05 {
                                Stroke::new(1.5, theme::glass(0.35 * hv))
                            } else {
                                Stroke::new(1.0, theme::glass(0.10))
                            };
                            painter.rect_stroke(rect, cr, border, StrokeKind::Inside);

                            let dot_col = p.accent(accent);
                            painter.circle_filled(
                                pos2(rect.left() + 14.0, rect.bottom() - 16.0),
                                5.0,
                                dot_col,
                            );
                            painter.text(
                                pos2(rect.left() + 26.0, rect.bottom() - 16.0),
                                egui::Align2::LEFT_CENTER,
                                widgets::ellipsis(&p.name, 20),
                                fonts::semibold(13.0),
                                Color32::WHITE,
                            );

                            if selected {
                                let badge = Rect::from_center_size(
                                    pos2(rect.right() - 16.0, rect.top() + 16.0),
                                    vec2(22.0, 22.0),
                                );
                                painter.circle_filled(badge.center(), 11.0, accent);
                                painter.text(
                                    badge.center(),
                                    egui::Align2::CENTER_CENTER,
                                    icon::CHECK.to_string(),
                                    fonts::icon_font(12.5),
                                    theme::on_fill(accent),
                                );
                            }
                        }

                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            picked = Some(p.id.clone());
                        }
                    });
                }
            });
            ui.add_space(12.0);
        }

        if let Some(id) = picked {
            state.app.settings.theme_id = id.clone();
            preset::set_active(&id);
            reqs.push(UiRequest::SetTheme(id));
        }
    });

    ui.add_space(16.0);

    // 2. Color Mode, React to Cover, Accent Source & theme.conf
    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "Colors, Mode & Dynamic Accent",
            16.5,
            theme::text(),
        ));
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Appearance Mode:",
                13.5,
                theme::text_dim(),
            ));
            let cur_mode = Appearance::from_key(&state.app.settings.appearance_mode);
            for m in Appearance::ALL {
                if widgets::chip(ui, m.label(), cur_mode == m, accent).clicked() {
                    state.app.settings.appearance_mode = m.key().to_owned();
                    reqs.push(UiRequest::SetAppearanceMode(m.key().to_owned()));
                }
            }
        });
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut react = state.app.settings.react_to_cover;
            if widgets::toggle_switch(ui, &mut react, accent).changed() {
                state.app.settings.react_to_cover = react;
                state.app.settings.dynamic_accent = react;
                reqs.push(UiRequest::SetReactToCover(react));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold("React to Cover", 14.0, theme::text()));
                ui.label(fonts::rich_regular(
                    "Extract vibrant accent colors from the current track's album art (falls back to Spotify Green / preset accent when idle or off).",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular("Accent Source:", 13.5, theme::text_dim()));
            let cur_src = AccentSource::from_key(&state.app.settings.accent_source);
            for src in AccentSource::ALL {
                if widgets::chip(ui, src.label(), cur_src == src, accent).clicked() {
                    state.app.settings.accent_source = src.key().to_owned();
                    reqs.push(UiRequest::SetAccentSource(src.key().to_owned()));
                }
            }
            ui.add_space(4.0);
            if widgets::primary_btn(ui, "Open Theme Studio", accent).clicked() {
                state.settings_overlay_open = false;
                state.navigate(Route::ThemeStudio);
            }
            if widgets::secondary_btn(ui, "Edit theme.conf").clicked() {
                let conf = themes_dir.join("theme.conf");
                match theme::ensure_theme_file(&conf, accent) {
                    Ok(()) => {
                        theme::open_in_editor(&conf);
                        state.app.settings.accent_source = AccentSource::File.key().to_owned();
                        reqs.push(UiRequest::SetAccentSource(AccentSource::File.key().to_owned()));
                        state.set_toast("Opened theme.conf in editor.");
                    }
                    Err(e) => state.set_error(format!("Could not create theme.conf: {e}")),
                }
            }
        });
        ui.add_space(14.0);

        let slider_label_w = 170.0;
        widgets::row_centered(ui, 32.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.allocate_ui_with_layout(
                vec2(slider_label_w, 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "Shader Motion Speed:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            let mut spd = state.app.settings.bg_speed;
            let resp = ui.add(Slider::new(&mut spd, 0.0..=2.5).step_by(0.05).suffix("x"));
            if resp.changed() {
                state.app.settings.bg_speed = spd;
            }
            if resp.drag_stopped() || resp.lost_focus() {
                reqs.push(UiRequest::SetBgSpeed(state.app.settings.bg_speed));
            }
        });
        ui.add_space(6.0);
        widgets::row_centered(ui, 32.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.allocate_ui_with_layout(
                vec2(slider_label_w, 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "Background Brightness:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            let mut br = state.app.settings.bg_brightness;
            let resp = ui.add(Slider::new(&mut br, 0.2..=1.6).step_by(0.05).suffix("x"));
            if resp.changed() {
                state.app.settings.bg_brightness = br;
            }
            if resp.drag_stopped() || resp.lost_focus() {
                reqs.push(UiRequest::SetBgBrightness(state.app.settings.bg_brightness));
            }
        });
    });
}

fn draw_playback(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold("Player Bar & Audio", 16.5, theme::text()));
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
}

fn draw_shortcuts(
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

fn draw_window(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "Titlebar, Backdrop & Renderer",
            16.5,
            theme::text(),
        ));
        ui.add_space(12.0);

        widgets::row_centered(ui, 30.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut centered = state.app.settings.centered_search;
            if widgets::toggle_switch(ui, &mut centered, accent).changed() {
                state.app.settings.centered_search = centered;
                reqs.push(UiRequest::SetCenteredSearch(centered));
            }
            ui.label(fonts::rich_regular(
                "Center top-bar search pill",
                13.5,
                theme::text(),
            ));
        });
        ui.add_space(10.0);

        widgets::row_centered(ui, 30.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut classic = state.app.settings.classic_titlebar;
            if widgets::toggle_switch(ui, &mut classic, accent).changed() {
                state.app.settings.classic_titlebar = classic;
                reqs.push(UiRequest::SetClassicTitlebar(classic));
            }
            ui.label(fonts::rich_regular(
                "Use classic flat titlebar (disable curved corner notch)",
                13.5,
                theme::text(),
            ));
        });
        ui.add_space(14.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Windows 11 Window Backdrop:",
                13.5,
                theme::text_dim(),
            ));
            for bd in crate::win_backdrop::WindowBackdrop::ALL {
                let key = bd.key();
                if widgets::chip(
                    ui,
                    bd.label(),
                    state.app.settings.window_backdrop == key,
                    accent,
                )
                .clicked()
                {
                    state.app.settings.window_backdrop = key.to_owned();
                    reqs.push(UiRequest::SetWindowBackdrop(key.to_owned()));
                    state.set_toast("Backdrop updated (restart app if switching transparency).");
                }
            }
        });
        ui.add_space(4.0);
        ui.label(fonts::rich_regular(
            "Note: Translucent DWM Mica / Acrylic works with the default OpenGL renderer on Windows 11 (restart required for initial DWM frame).",
            12.0,
            theme::text_faint(),
        ));
        ui.add_space(14.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Graphics Backend:",
                13.5,
                theme::text_dim(),
            ));
            for (key, label) in [("opengl", "OpenGL (Default)"), ("wgpu", "wgpu (Opt-in)")] {
                if widgets::chip(ui, label, state.app.settings.renderer == key, accent).clicked() {
                    state.app.settings.renderer = key.to_owned();
                    reqs.push(UiRequest::SetRenderer(key.to_owned()));
                    state.set_toast("Graphics backend saved — restart spitefy to apply.");
                }
            }
        });
    });

    ui.add_space(16.0);

    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "System Tray & Media Integration",
            16.5,
            theme::text(),
        ));
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut close_to_tray = state.app.settings.close_to_tray;
            if widgets::toggle_switch(ui, &mut close_to_tray, accent).changed() {
                state.app.settings.close_to_tray = close_to_tray;
                reqs.push(UiRequest::SetCloseToTray(close_to_tray));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Close to system tray",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Hide spitefy to the Windows notification area on window close instead of exiting (use Ctrl+Q or tray Quit to exit).",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut smtc = state.app.settings.smtc_enabled;
            if widgets::toggle_switch(ui, &mut smtc, accent).changed() {
                state.app.settings.smtc_enabled = smtc;
                reqs.push(UiRequest::SetSmtcEnabled(smtc));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Windows Media Controls (SMTC)",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Show album art, track metadata, seek timeline, and hardware media key controls in the Windows Quick Settings / lock-screen overlay.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
    });
}

fn draw_spotify_and_soloist(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    // Spotify Web API Account
    section_card(ui, |ui| {
        widgets::row_centered(ui, 28.0, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            theme::draw_spotify_mark(ui, 18.0);
            ui.label(fonts::rich_semibold(
                "Spotify Web API (Personal Tier)",
                16.5,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if state.app.auth.connected {
                    theme::status_pill(ui, "Connected", accent);
                } else if state.app.auth.authorization_pending {
                    theme::status_pill(
                        ui,
                        "Waiting for Browser…",
                        Color32::from_rgb(240, 185, 65),
                    );
                } else {
                    theme::status_pill(ui, "Signed Out", Color32::from_rgb(240, 185, 65));
                }
            });
        });
        ui.add_space(10.0);

        if state.app.auth.connected {
            let who = state
                .app
                .auth
                .display_name
                .as_deref()
                .or(state.app.auth.user_id.as_deref())
                .unwrap_or("Unknown");
            ui.label(fonts::rich_regular(
                format!("Signed in as {who}"),
                13.5,
                theme::text(),
            ));
            ui.add_space(6.0);
        }

        let label_w = 104.0;
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular("Redirect URI:", 13.0, theme::text_dim()));
                },
            );
            ui.label(fonts::rich_mono(spite_api::REDIRECT_URI, 12.5, theme::text()));
            if widgets::secondary_btn(ui, "Copy").clicked() {
                ui.ctx().copy_text(spite_api::REDIRECT_URI.to_owned());
                state.set_toast("Copied Redirect URI.");
            }
        });
        ui.add_space(8.0);

        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular("Client ID:", 13.0, theme::text_dim()));
                },
            );
            widgets::text_input(
                ui,
                &mut state.setup_client_id_input,
                300.0,
                "32-character hex Client ID",
            );
            if widgets::secondary_btn(ui, "Update Client ID").clicked() {
                reqs.push(UiRequest::ConfigureClientId(
                    state.setup_client_id_input.clone(),
                ));
            }
        });
        if let Some(ref err) = state.app.auth.error {
            ui.add_space(8.0);
            ui.label(fonts::rich_regular(
                err,
                12.5,
                Color32::from_rgb(235, 95, 95),
            ));
        }
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if state.app.auth.connected {
                if widgets::secondary_btn(ui, "Disconnect Account").clicked() {
                    reqs.push(UiRequest::DisconnectAuth);
                }
            } else if state.app.auth.authorization_pending {
                if widgets::secondary_btn(ui, "Cancel Sign-In").clicked() {
                    reqs.push(UiRequest::CancelAuth);
                }
                if let Some(url) = state.app.auth.authorization_url.clone() {
                    if widgets::secondary_btn(ui, "Re-open Browser").clicked()
                        && let Err(err) = crate::bridge::open_browser(&url)
                    {
                        state.set_error(err);
                    }
                    if widgets::secondary_btn(ui, "Copy Sign-In Link").clicked() {
                        ui.ctx().copy_text(url);
                        state.set_toast("Copied Spotify sign-in link to clipboard.");
                    }
                }
            } else if widgets::primary_btn(ui, "Sign in with Spotify", accent).clicked() {
                reqs.push(UiRequest::StartAuth(Some(
                    state.setup_client_id_input.clone(),
                )));
            }
            if widgets::secondary_btn(ui, "Open Setup Wizard").clicked() {
                state.settings_overlay_open = false;
                state.navigate(Route::Setup);
            }
        });
        if state.app.auth.authorization_pending {
            ui.add_space(6.0);
            ui.label(fonts::rich_regular(
                "Closed the browser tab? Re-open it, copy the link, or cancel (times out after 5 minutes).",
                12.0,
                theme::text_faint(),
            ));
        }
    });

    ui.add_space(16.0);

    // Spotify Soloist
    section_card(ui, |ui| {
        widgets::row_centered(ui, 28.0, |ui| {
            ui.label(fonts::rich_semibold(
                "Spotify Soloist (Local Audio)",
                16.5,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (label, color) = match state.app.soloist.state {
                    SoloistState::Ready => ("Ready", accent),
                    SoloistState::NeedsPairing => ("Needs Pairing", Color32::from_rgb(240, 185, 65)),
                    SoloistState::Error => ("Error", Color32::from_rgb(235, 95, 95)),
                    SoloistState::Starting => ("Starting", theme::text_faint()),
                    SoloistState::Downloading => ("Downloading", theme::text_faint()),
                    SoloistState::Updating => ("Updating", theme::text_faint()),
                    SoloistState::SetupRequired => ("Setup Required", theme::text_faint()),
                    SoloistState::Off => ("Off", theme::text_faint()),
                };
                theme::status_pill(ui, label, color);
            });
        });
        ui.add_space(8.0);

        widgets::row_centered(ui, 30.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut enabled = state.app.settings.soloist_enabled;
            if widgets::toggle_switch(ui, &mut enabled, accent).changed() {
                reqs.push(UiRequest::SetSoloistEnabled(enabled));
            }
            ui.label(fonts::rich_regular(
                "Enable Spotify Soloist daemon",
                13.5,
                theme::text(),
            ));
        });
        ui.add_space(6.0);
        ui.label(fonts::rich_regular(
            format!(
                "Binary: {} · Device name: {}",
                if state.app.soloist.installed {
                    &state.app.soloist.version
                } else {
                    "Not installed"
                },
                state.app.soloist.device_name
            ),
            12.5,
            theme::text_dim(),
        ));
        if !state.app.soloist.error.is_empty() {
            ui.add_space(6.0);
            ui.label(fonts::rich_regular(
                &state.app.soloist.error,
                12.5,
                Color32::from_rgb(235, 95, 95),
            ));
        }
        ui.add_space(10.0);

        let soloist_busy = matches!(
            state.app.soloist.state,
            SoloistState::Downloading | SoloistState::Updating | SoloistState::Starting
        );
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.add_enabled_ui(!soloist_busy, |ui| {
                if widgets::secondary_btn(ui, "Install / Check Updates").clicked() {
                    reqs.push(UiRequest::InstallOrUpdateSoloist);
                }
                if widgets::secondary_btn(ui, "Restart Soloist").clicked() {
                    reqs.push(UiRequest::RestartSoloist);
                }
                if matches!(
                    state.app.soloist.state,
                    SoloistState::NeedsPairing | SoloistState::Error
                ) && widgets::secondary_btn(ui, "Reset Pairing").clicked()
                {
                    reqs.push(UiRequest::ResetSoloistSession);
                }
            });
            if state.app.soloist.state == SoloistState::Ready
                && !state.app.soloist.is_active
                && widgets::primary_btn(ui, "Activate Device", accent).clicked()
            {
                reqs.push(UiRequest::ActivateSoloist);
            }
        });
        ui.add_space(10.0);

        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(104.0, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "Soloist API Key:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input_password(
                ui,
                &mut state.soloist_key_input,
                250.0,
                if state.app.soloist.has_api_key {
                    "Key stored securely in OS keyring"
                } else {
                    "Paste key"
                },
            );
            if widgets::secondary_btn(ui, "Save Key").clicked()
                && !state.soloist_key_input.trim().is_empty()
            {
                reqs.push(UiRequest::SaveSoloistKey(state.soloist_key_input.clone()));
                state.soloist_key_input.clear();
            }
            if state.app.soloist.has_api_key && widgets::secondary_btn(ui, "Clear Key").clicked() {
                reqs.push(UiRequest::ClearSoloistKey);
            }
        });
    });
}

fn draw_discovery(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    if !state.blocklist_loaded {
        state.blocklist_loaded = true;
        reqs.push(UiRequest::LoadBlocklist);
    }

    // 1. Seamless Autoplay & Discovery Tuning
    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "Seamless Autoplay & Discovery Tuning",
            16.5,
            theme::text(),
        ));
        ui.add_space(10.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut enabled = state.app.settings.autoplay_enabled;
            if widgets::toggle_switch(ui, &mut enabled, accent).changed() {
                state.app.settings.autoplay_enabled = enabled;
                reqs.push(UiRequest::SetAutoplayEnabled(enabled));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Continue playing similar music when queue ends",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Automatically queues hybrid ListenBrainz + Last.fm matches near track completion (pauses automatically for 'After current track' sleep timer).",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut notify = state.app.settings.release_radar_notifications;
            if widgets::toggle_switch(ui, &mut notify, accent).changed() {
                state.app.settings.release_radar_notifications = notify;
                reqs.push(UiRequest::SetReleaseRadarNotifications(notify));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Windows notifications for fresh Release Radar drops",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Shows a Windows tray notification when new releases from your followed artists are discovered.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Default Discovery Popularity:",
                13.0,
                theme::text_dim(),
            ));
            let current = DiscoveryPopularity::from_key(&state.app.settings.discovery_popularity);
            for pop in DiscoveryPopularity::ALL {
                if widgets::chip(ui, pop.label(), current == pop, accent).clicked() {
                    state.app.settings.discovery_popularity = pop.key().to_owned();
                    state.radio_popularity = pop;
                    reqs.push(UiRequest::SetDiscoveryPopularity(pop));
                }
            }
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Taste Recency Window:",
                13.0,
                theme::text_dim(),
            ));
            let cur_win = RecencyWindow::from_key(&state.app.settings.discovery_recency_window);
            for win in RecencyWindow::ALL {
                if widgets::chip(ui, win.label(), cur_win == win, accent).clicked() {
                    state.app.settings.discovery_recency_window = win.key().to_owned();
                    reqs.push(UiRequest::SetDiscoveryRecencyWindow(win));
                }
            }
        });
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut rb = state.app.settings.reccobeats_enabled;
            if widgets::toggle_switch(ui, &mut rb, accent).changed() {
                state.app.settings.reccobeats_enabled = rb;
                reqs.push(UiRequest::SetReccoBeatsEnabled(rb));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Enable ReccoBeats discovery & audio features",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Uses ReccoBeats public API for multi-seed Autoplay recommendations and BPM/key/energy telemetry (falls back to ListenBrainz + Last.fm).",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
    });

    ui.add_space(16.0);

    // 2. ListenBrainz & Last.fm Feeds
    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "ListenBrainz & Last.fm Feeds",
            16.5,
            theme::text(),
        ));
        ui.add_space(10.0);

        let label_w = 185.0;
        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "ListenBrainz Username:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input(
                ui,
                &mut state.lb_user_input,
                240.0,
                "e.g. your_lb_handle",
            );
            if widgets::secondary_btn(ui, "Save").clicked() {
                reqs.push(UiRequest::SaveListenBrainzUser(state.lb_user_input.clone()));
            }
        });
        ui.add_space(10.0);

        let has_key = !state.app.settings.lastfm_api_key.trim().is_empty();
        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "Last.fm API Key (optional):",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input_password(
                ui,
                &mut state.lastfm_key_input,
                240.0,
                if has_key {
                    "Key saved locally (enter new key to replace)"
                } else {
                    "Optional free Last.fm API key"
                },
            );
            if widgets::secondary_btn(ui, "Save Key").clicked()
                && !state.lastfm_key_input.trim().is_empty()
            {
                let key = state.lastfm_key_input.trim().to_owned();
                state.app.settings.lastfm_api_key = key.clone();
                // The scrobbling form below saves this field too and must not restore the old key.
                state.lastfm_api_key_input = key.clone();
                state.lastfm_key_input.clear();
                reqs.push(UiRequest::SaveLastFmApiKey(key));
            }
            if has_key && widgets::secondary_btn(ui, "Clear Key").clicked() {
                state.app.settings.lastfm_api_key.clear();
                state.lastfm_api_key_input.clear();
                state.lastfm_key_input.clear();
                reqs.push(UiRequest::SaveLastFmApiKey(String::new()));
            }
            if has_key {
                theme::status_pill(ui, "Key saved", accent);
            }
        });
    });

    ui.add_space(16.0);

    // 3. Discovery Blocklist
    section_card(ui, |ui| {
        widgets::row_centered(ui, 32.0, |ui| {
            ui.label(fonts::rich_semibold(
                "Discovery Blocklist (\"Don't Recommend\")",
                16.5,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !state.blocklist_entries.is_empty()
                    && widgets::secondary_btn(ui, "Clear All").clicked()
                {
                    state.blocklist_entries.clear();
                    reqs.push(UiRequest::ClearBlocklist);
                }
            });
        });
        ui.add_space(8.0);

        if state.blocklist_entries.is_empty() {
            ui.label(fonts::rich_regular(
                "No blocked tracks or artists. Use the 3-dot menu on any track or artist to hide them from Autoplay and Radio.",
                13.0,
                theme::text_dim(),
            ));
        } else {
            let entries = state.blocklist_entries.clone();
            for entry in &entries {
                Frame::NONE
                    .fill(theme::glass(0.04))
                    .stroke(Stroke::new(1.0, theme::glass(0.07)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        widgets::row_centered(ui, 30.0, |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let kind_label = if entry.kind == "artist" {
                                "Artist"
                            } else {
                                "Track"
                            };
                            theme::status_pill(ui, kind_label, theme::text_dim());
                            let name = if entry.display_name.trim().is_empty() {
                                &entry.target_key
                            } else {
                                &entry.display_name
                            };
                            ui.label(fonts::rich_semibold(name, 13.5, theme::text()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::secondary_btn(ui, "Remove").clicked() {
                                    reqs.push(UiRequest::UnblockEntry {
                                        kind: entry.kind.clone(),
                                        target_key: entry.target_key.clone(),
                                    });
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }
        }
    });
}

fn draw_integrations(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    use spite_core::DiscordRpcStatus;

    let amber = Color32::from_rgb(240, 185, 65);
    let label_w = 185.0;

    // 1. Discord Rich Presence
    section_card(ui, |ui| {
        widgets::row_centered(ui, 28.0, |ui| {
            ui.label(fonts::rich_semibold(
                "Discord Rich Presence",
                16.5,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (pill_label, pill_col) = match state.app.discord {
                    DiscordRpcStatus::Connected => ("Connected", accent),
                    DiscordRpcStatus::Connecting => ("Connecting…", amber),
                    DiscordRpcStatus::NotRunning => ("Waiting for Discord", amber),
                    DiscordRpcStatus::Disabled => ("Disabled", theme::text_faint()),
                };
                theme::status_pill(ui, pill_label, pill_col);
            });
        });
        ui.add_space(10.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut enabled = state.app.settings.discord_rpc_enabled;
            if widgets::toggle_switch(ui, &mut enabled, accent).changed() {
                state.app.settings.discord_rpc_enabled = enabled;
                reqs.push(UiRequest::SetDiscordRpc {
                    enabled,
                    client_id: state.discord_client_id_input.clone(),
                });
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Broadcast current track to local Discord IPC",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Updates activity directly over the local Discord desktop named pipe without spawning any external process.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "Discord Application ID:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input(
                ui,
                &mut state.discord_client_id_input,
                270.0,
                "Optional 17–22 digit App ID",
            );
            if widgets::secondary_btn(ui, "Save ID").clicked() {
                reqs.push(UiRequest::SetDiscordRpc {
                    enabled: state.app.settings.discord_rpc_enabled,
                    client_id: state.discord_client_id_input.clone(),
                });
            }
        });
    });

    ui.add_space(16.0);

    // 2. ListenBrainz Scrobbling
    section_card(ui, |ui| {
        let sc = &state.app.scrobble;
        widgets::row_centered(ui, 28.0, |ui| {
            ui.label(fonts::rich_semibold(
                "ListenBrainz Scrobbling",
                16.5,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (lbl, col) = if sc.listenbrainz_enabled && sc.listenbrainz_configured {
                    ("Active", accent)
                } else if sc.listenbrainz_configured {
                    ("Token Saved", theme::text_dim())
                } else if sc.listenbrainz_enabled {
                    ("Token Needed", amber)
                } else {
                    ("Disabled", theme::text_faint())
                };
                theme::status_pill(ui, lbl, col);
            });
        });
        ui.add_space(10.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut enabled = state.app.settings.scrobble_listenbrainz;
            if widgets::toggle_switch(ui, &mut enabled, accent).changed() {
                state.app.settings.scrobble_listenbrainz = enabled;
                reqs.push(UiRequest::SetListenBrainzScrobble(enabled));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Submit listens to ListenBrainz",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Sends 'playing_now' and completed scrobbles (>= 50% or 4 min played) to api.listenbrainz.org; retries offline failures automatically.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "ListenBrainz User Token:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input_password(
                ui,
                &mut state.lb_token_input,
                270.0,
                if sc.listenbrainz_configured {
                    "Saved in keyring (enter to replace)"
                } else {
                    "Paste ListenBrainz user token"
                },
            );
            if widgets::secondary_btn(ui, "Save Token").clicked()
                && !state.lb_token_input.trim().is_empty()
            {
                let tok = state.lb_token_input.trim().to_owned();
                state.lb_token_input.clear();
                reqs.push(UiRequest::SaveListenBrainzToken(tok));
            }
            if sc.listenbrainz_configured && widgets::secondary_btn(ui, "Clear").clicked() {
                state.lb_token_input.clear();
                reqs.push(UiRequest::ClearListenBrainzToken);
            }
        });
    });

    ui.add_space(16.0);

    // 3. Last.fm Scrobbling
    section_card(ui, |ui| {
        let sc = &state.app.scrobble;
        let auth_pending = state.lastfm_auth_pending || sc.lastfm_auth_pending;
        widgets::row_centered(ui, 28.0, |ui| {
            ui.label(fonts::rich_semibold(
                "Last.fm Scrobbling",
                16.5,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if sc.lastfm_connected {
                    let who = sc.lastfm_username.as_deref().unwrap_or("Connected");
                    theme::status_pill(ui, &format!("Signed in: {who}"), accent);
                } else if auth_pending {
                    theme::status_pill(ui, "Awaiting Approval", amber);
                } else if sc.lastfm_enabled {
                    theme::status_pill(ui, "Auth Required", amber);
                } else {
                    theme::status_pill(ui, "Disconnected", theme::text_faint());
                }
            });
        });
        ui.add_space(10.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut enabled = state.app.settings.scrobble_lastfm;
            if widgets::toggle_switch(ui, &mut enabled, accent).changed() {
                state.app.settings.scrobble_lastfm = enabled;
                reqs.push(UiRequest::SetLastFmScrobble(enabled));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Submit listens to Last.fm",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Uses signed Last.fm Web Services v2.0 calls; API secret & session key are stored in the OS credential store.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "Last.fm API Key:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input(
                ui,
                &mut state.lastfm_api_key_input,
                250.0,
                "32-character Last.fm API key",
            );
        });
        ui.add_space(8.0);

        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "Last.fm Shared Secret:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input_password(
                ui,
                &mut state.lastfm_api_secret_input,
                270.0,
                if sc.lastfm_has_api_secret {
                    "Saved in keyring (enter to replace)"
                } else {
                    "Last.fm API shared secret"
                },
            );
            if widgets::secondary_btn(ui, "Save Credentials").clicked() {
                let api_key = state.lastfm_api_key_input.trim().to_owned();
                let api_secret = state.lastfm_api_secret_input.trim().to_owned();
                state.app.settings.lastfm_api_key = api_key.clone();
                state.lastfm_api_secret_input.clear();
                reqs.push(UiRequest::SaveLastFmCredentials {
                    api_key,
                    api_secret,
                });
            }
        });
        ui.add_space(12.0);

        let mut lfm_err: Option<String> = None;
        let mut lfm_toast: Option<&'static str> = None;
        let mut cancel_lfm = false;
        let mut disconnect_lfm = false;
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if !sc.lastfm_connected {
                if auth_pending {
                    if widgets::primary_btn(ui, "Complete Authorization", accent).clicked() {
                        reqs.push(UiRequest::CompleteLastFmAuth);
                    }
                    if let Some(url) = sc.lastfm_auth_url.clone() {
                        if widgets::secondary_btn(ui, "Re-open Browser").clicked()
                            && let Err(err) = crate::bridge::open_browser(&url)
                        {
                            lfm_err = Some(err);
                        }
                        if widgets::secondary_btn(ui, "Copy Link").clicked() {
                            ui.ctx().copy_text(url);
                            lfm_toast = Some("Copied Last.fm authorization link to clipboard.");
                        }
                    }
                    if widgets::secondary_btn(ui, "Cancel").clicked() {
                        cancel_lfm = true;
                        reqs.push(UiRequest::CancelLastFmAuth);
                    }
                } else if widgets::primary_btn(ui, "Authorize in Browser", accent).clicked() {
                    reqs.push(UiRequest::StartLastFmAuth);
                }
            } else if widgets::secondary_btn(ui, "Disconnect Last.fm").clicked() {
                disconnect_lfm = true;
                reqs.push(UiRequest::DisconnectLastFm);
            }
        });

        ui.add_space(12.0);
        let last_track = sc
            .last_scrobbled_track
            .as_deref()
            .unwrap_or("None this session");
        ui.label(fonts::rich_regular(
            format!(
                "Session status — Scrobbled: {} · Pending retries: {} · Last track: {}",
                sc.total_scrobbled, sc.pending_retries, last_track
            ),
            12.5,
            theme::text_dim(),
        ));
        if let Some(ref err) = sc.last_error {
            ui.add_space(4.0);
            ui.label(fonts::rich_regular(
                format!("Last scrobble notice: {err}"),
                12.0,
                Color32::from_rgb(235, 110, 110),
            ));
        }
        if cancel_lfm || disconnect_lfm {
            state.lastfm_auth_pending = false;
        }
        if let Some(err) = lfm_err {
            state.set_error(err);
        } else if let Some(msg) = lfm_toast {
            state.set_toast(msg);
        }
    });
}

fn draw_data(
    ui: &mut Ui,
    state: &mut UiState,
    themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "About & Software Updates",
            16.5,
            theme::text(),
        ));
        ui.add_space(6.0);
        ui.label(fonts::rich_regular(
            format!(
                "Installed version: v{} (Windows x64)",
                env!("CARGO_PKG_VERSION")
            ),
            13.0,
            theme::text_dim(),
        ));
        ui.add_space(10.0);

        let mut auto_check = state.app.settings.auto_check_updates;
        if ui
            .checkbox(
                &mut auto_check,
                fonts::rich_regular(
                    "Automatically check GitHub Releases for updates once per day",
                    13.0,
                    theme::text(),
                ),
            )
            .changed()
        {
            state.app.settings.auto_check_updates = auto_check;
            reqs.push(UiRequest::SetAutoCheckUpdates(auto_check));
        }
        ui.add_space(10.0);

        let checking = matches!(state.update_state, spite_core::UpdateState::Checking);
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if widgets::secondary_btn(
                ui,
                if checking {
                    "Checking…"
                } else {
                    "Check for Updates"
                },
            )
            .clicked()
                && !checking
            {
                reqs.push(UiRequest::CheckForUpdates { force: true });
            }

            if let spite_core::UpdateState::Available(ref rel) = state.update_state.clone() {
                let btn_label = format!("Update & Restart ({})", rel.tag);
                if widgets::primary_btn(ui, &btn_label, accent).clicked() {
                    reqs.push(UiRequest::DownloadAndApplyUpdate(rel.clone()));
                }
                if widgets::secondary_btn(ui, "Release Page").clicked() {
                    reqs.push(UiRequest::OpenExternalUrl(rel.html_url.clone()));
                }
            }
        });

        match &state.update_state {
            spite_core::UpdateState::UpToDate { .. } => {
                ui.add_space(8.0);
                ui.label(fonts::rich_regular(
                    "You're running the latest release.",
                    12.5,
                    theme::text_dim(),
                ));
            }
            spite_core::UpdateState::Available(rel) => {
                ui.add_space(8.0);
                ui.label(fonts::rich_semibold(
                    format!("New release available: {}", rel.tag),
                    13.0,
                    accent,
                ));
                if !rel.body_markdown.trim().is_empty() {
                    ui.add_space(4.0);
                    let preview: String = rel.body_markdown.chars().take(480).collect();
                    ui.label(fonts::rich_regular(preview, 12.0, theme::text_dim()));
                }
            }
            spite_core::UpdateState::Downloading {
                tag,
                received,
                total,
            } => {
                ui.add_space(8.0);
                let label = match total {
                    Some(t) if *t > 0 => format!(
                        "Downloading {tag}… {:.1} / {:.1} MB",
                        *received as f64 / 1_048_576.0,
                        *t as f64 / 1_048_576.0
                    ),
                    _ => format!("Downloading {tag}…"),
                };
                ui.label(fonts::rich_regular(label, 12.5, accent));
            }
            spite_core::UpdateState::Verifying { tag } => {
                ui.add_space(8.0);
                ui.label(fonts::rich_regular(
                    format!("Verifying SHA-256 checksum for {tag}…"),
                    12.5,
                    accent,
                ));
            }
            spite_core::UpdateState::ReadyToRestart { tag, .. } => {
                ui.add_space(8.0);
                ui.label(fonts::rich_semibold(
                    format!("Update {tag} installed — restarting…"),
                    12.5,
                    accent,
                ));
            }
            spite_core::UpdateState::Error(err) => {
                ui.add_space(8.0);
                ui.label(fonts::rich_regular(
                    format!("Update notice: {err}"),
                    12.0,
                    Color32::from_rgb(235, 110, 110),
                ));
            }
            spite_core::UpdateState::Idle | spite_core::UpdateState::Checking => {}
        }
    });
    ui.add_space(16.0);

    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "Local Storage & Diagnostics",
            16.5,
            theme::text(),
        ));
        ui.add_space(10.0);
        let s = &state.app.store_stats;
        ui.label(fonts::rich_regular(
            format!(
                "SQLite Cache Stats — API Cache: {} · Playlist Snapshots: {} · Play History: {} · Artist Releases: {} · URI Map: {} · Blocklist: {}",
                s.api_cache_rows,
                s.playlist_snapshots,
                s.play_history_rows,
                s.artist_releases_rows,
                s.discovery_mappings,
                s.blocklist_entries
            ),
            13.0,
            theme::text_dim(),
        ));
        ui.add_space(8.0);
        ui.label(fonts::rich_mono(
            format!("Themes directory: {}", themes_dir.display()),
            12.0,
            theme::text_faint(),
        ));
        if let Some(logs_dir) = themes_dir.parent().map(|p| p.join("logs")) {
            ui.add_space(4.0);
            ui.label(fonts::rich_mono(
                format!("Crash logs directory: {}", logs_dir.display()),
                12.0,
                theme::text_faint(),
            ));
        }
        ui.add_space(16.0);
        widgets::row_centered(ui, 24.0, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            theme::draw_spotify_mark(ui, 18.0);
            ui.label(fonts::rich_regular(
                "Powered by Spotify — spitefy v2 (GPL-3.0-only)",
                12.5,
                theme::text_dim(),
            ));
        });
    });
}

fn section_card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    Frame::NONE
        .fill(theme::glass(0.05))
        .stroke(Stroke::new(1.0, theme::glass(0.09)))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}
