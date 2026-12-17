use egui::epaint::PathShape;
use egui::{Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, Sense, Stroke, Ui, pos2, vec2};
use spite_engine::dsp::{EQ_BANDS, EQ_LABELS, builtin_eq_presets, magnitude_db_at};
use spite_visuals::theme::ThemeTokens;

use crate::settings::AppSettings;

use super::controls;
use super::fonts;
use super::icons::{self, Icon};
use super::state::{AppData, Route, UiAction, card_frame};

pub fn paint_eq_curve(
    ui: &mut Ui,
    gains_db: &[f32; EQ_BANDS],
    preamp_db: f32,
    enabled: bool,
    height: f32,
    tokens: &ThemeTokens,
) {
    let w = ui.available_width().max(120.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), tokens.surface);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, tokens.border),
        egui::StrokeKind::Inside,
    );

    let plot = rect.shrink2(vec2(8.0, 6.0));
    let mid_y = plot.center().y;
    let zero_col = Color32::from_rgba_unmultiplied(
        tokens.text_faint.r(),
        tokens.text_faint.g(),
        tokens.text_faint.b(),
        70,
    );
    ui.painter()
        .line_segment([pos2(plot.left(), mid_y), pos2(plot.right(), mid_y)], Stroke::new(1.0, zero_col));

    let samples = 64;
    let min_hz = 25.0_f32;
    let max_hz = 20_000.0_f32;
    let log_span = (max_hz / min_hz).ln();
    let mut pts = Vec::with_capacity(samples);

    for i in 0..samples {
        let frac = i as f32 / (samples - 1) as f32;
        let hz = min_hz * (log_span * frac).exp();
        let db = magnitude_db_at(hz, 48_000.0, gains_db, preamp_db).clamp(-15.0, 15.0);
        let y_frac = 0.5 - (db / 30.0);
        let x = plot.left() + plot.width() * frac;
        let y = plot.top() + plot.height() * y_frac;
        pts.push(pos2(x, y));
    }

    let line_col = if enabled { tokens.accent } else { tokens.text_faint };
    ui.painter()
        .add(PathShape::line(pts, Stroke::new(2.0, line_col)));
}

pub fn draw_output_device_selector(
    ui: &mut Ui,
    id_salt: &str,
    combo_width: f32,
    settings: &AppSettings,
    data: &AppData,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    let selected_label = if settings.audio_device_id.is_empty() {
        "System Default".to_owned()
    } else if !settings.audio_device_name.is_empty() {
        settings.audio_device_name.clone()
    } else {
        "Selected device".to_owned()
    };

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        egui::ComboBox::from_id_salt(id_salt)
            .width(combo_width)
            .selected_text(selected_label)
            .show_ui(ui, |ui| {
                let is_default = settings.audio_device_id.is_empty();
                if ui.selectable_label(is_default, "System Default").clicked() && !is_default {
                    actions.push(UiAction::SetOutputDevice {
                        id: String::new(),
                        name: String::new(),
                    });
                }
                for dev in &data.output_devices {
                    let selected = settings.audio_device_id == dev.id;
                    let text = if dev.is_default {
                        format!("{} (Default)", dev.name)
                    } else {
                        dev.name.clone()
                    };
                    if ui.selectable_label(selected, text).clicked() && !selected {
                        actions.push(UiAction::SetOutputDevice {
                            id: dev.id.clone(),
                            name: dev.name.clone(),
                        });
                    }
                }
            });

        if controls::icon_btn(
            ui,
            Icon::Refresh,
            13.5,
            vec2(28.0, 28.0),
            tokens.text_muted,
            tokens.surface_hover,
            None,
            6.0,
            "Refresh audio output devices",
        )
        .clicked()
        {
            actions.push(UiAction::RefreshOutputDevices);
        }
    });
}

pub fn draw_full_dsp_card(
    ui: &mut Ui,
    data: &mut AppData,
    settings: &AppSettings,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    card_frame(tokens).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            icons::icon_widget(ui, 16.0, Icon::Sliders, tokens.text_muted);
            ui.label(fonts::rich_semibold("Audio output & Local Files DSP", 16.0, tokens.text));
        });
        ui.add_space(6.0);
        ui.label(fonts::rich_regular(
            "Shared WASAPI output device for Soloist + Local Files; 10-band EQ, speed, crossfade, and ReplayGain for Local Files",
            12.5,
            tokens.text_muted,
        ));
        ui.add_space(12.0);

        ui.horizontal(|ui| {
            ui.label(fonts::rich_regular("Output device", 13.0, tokens.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                draw_output_device_selector(
                    ui,
                    "settings_output_device_combo",
                    280.0,
                    settings,
                    data,
                    tokens,
                    actions,
                );
            });
        });

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(12.0);

        let mut dsp = settings.dsp.clone();
        let mut changed = false;

        ui.horizontal(|ui| {
            ui.label(fonts::rich_semibold("10-band Equalizer (Local Files)", 14.0, tokens.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if controls::toggle_switch(ui, &mut dsp.eq_enabled, tokens).changed() {
                    changed = true;
                }
            });
        });
        ui.add_space(8.0);

        let builtin = builtin_eq_presets();
        let is_custom_active = settings
            .custom_eq_presets
            .iter()
            .any(|p| p.name == dsp.eq_preset);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(fonts::rich_regular("Preset", 12.5, tokens.text_muted));
            egui::ComboBox::from_id_salt("settings_eq_preset_combo")
                .width(170.0)
                .selected_text(&dsp.eq_preset)
                .show_ui(ui, |ui| {
                    for p in &builtin {
                        if ui.selectable_label(dsp.eq_preset == p.name, &p.name).clicked() {
                            actions.push(UiAction::SelectEqPreset(p.name.clone()));
                        }
                    }
                    if !settings.custom_eq_presets.is_empty() {
                        ui.separator();
                        for p in &settings.custom_eq_presets {
                            if ui.selectable_label(dsp.eq_preset == p.name, &p.name).clicked() {
                                actions.push(UiAction::SelectEqPreset(p.name.clone()));
                            }
                        }
                    }
                });

            if is_custom_active
                && controls::icon_btn(
                    ui,
                    Icon::Trash,
                    14.0,
                    vec2(26.0, 26.0),
                    tokens.text_muted,
                    tokens.surface_hover,
                    None,
                    6.0,
                    "Delete custom preset",
                )
                .clicked()
            {
                actions.push(UiAction::DeleteCustomEqPreset(dsp.eq_preset.clone()));
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if controls::secondary_btn(ui, None, "Flat", tokens).clicked() {
                    actions.push(UiAction::SelectEqPreset("Flat".to_owned()));
                }
            });
        });

        ui.add_space(10.0);
        paint_eq_curve(ui, &dsp.eq_gains_db, dsp.preamp_db, dsp.eq_enabled, 82.0, tokens);
        ui.add_space(10.0);

        // Preamp + 10 ISO bands
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(fonts::rich_regular("Preamp", 12.5, tokens.text_muted));
            if ui
                .add(
                    egui::Slider::new(&mut dsp.preamp_db, -12.0..=12.0)
                        .step_by(0.5)
                        .suffix(" dB"),
                )
                .changed()
            {
                dsp.eq_preset = "Custom".to_owned();
                changed = true;
            }
        });
        ui.add_space(8.0);

        let avail_w = ui.available_width();
        let col_w = ((avail_w - 9.0 * 6.0) / EQ_BANDS as f32).max(36.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for i in 0..EQ_BANDS {
                ui.allocate_ui_with_layout(
                    vec2(col_w, 128.0),
                    Layout::top_down(Align::Center),
                    |ui| {
                        ui.label(fonts::rich_mono(
                            format!("{:+.1}", dsp.eq_gains_db[i]),
                            10.0,
                            tokens.text_muted,
                        ));
                        let prev = ui.style().spacing.slider_width;
                        ui.style_mut().spacing.slider_width = 86.0;
                        if ui
                            .add(
                                egui::Slider::new(&mut dsp.eq_gains_db[i], -12.0..=12.0)
                                    .vertical()
                                    .step_by(0.5)
                                    .show_value(false),
                            )
                            .changed()
                        {
                            dsp.eq_preset = "Custom".to_owned();
                            changed = true;
                        }
                        ui.style_mut().spacing.slider_width = prev;
                        ui.label(fonts::rich_mono(EQ_LABELS[i], 10.5, tokens.text_faint));
                    },
                );
            }
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add(
                egui::TextEdit::singleline(&mut data.custom_preset_name_draft)
                    .hint_text("Save as custom preset...")
                    .font(fonts::regular(12.5))
                    .margin(egui::Margin::symmetric(10, 6))
                    .desired_width(200.0),
            );
            if controls::secondary_btn(ui, None, "Save preset", tokens).clicked() {
                let name = data.custom_preset_name_draft.trim().to_owned();
                if !name.is_empty() {
                    data.custom_preset_name_draft.clear();
                    actions.push(UiAction::SaveCustomEqPreset(name));
                }
            }
        });

        ui.add_space(14.0);
        ui.separator();
        ui.add_space(12.0);

        // Speed & Pitch
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(fonts::rich_regular("Playback speed", 13.0, tokens.text));
            if ui
                .add(
                    egui::Slider::new(&mut dsp.speed, 0.5..=2.0)
                        .step_by(0.05)
                        .suffix("x"),
                )
                .changed()
            {
                changed = true;
            }
            for preset_spd in [0.75_f32, 1.0, 1.25, 1.5] {
                let label = if (preset_spd - 1.0).abs() < 0.01 {
                    "1.0x".to_owned()
                } else {
                    format!("{preset_spd:.2}x")
                };
                if ui.small_button(label).clicked() {
                    dsp.speed = preset_spd;
                    changed = true;
                }
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(fonts::rich_regular(
                "Link pitch with speed (Nightcore / Slowed)",
                13.0,
                tokens.text,
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if controls::toggle_switch(ui, &mut dsp.link_pitch, tokens).changed() {
                    changed = true;
                }
            });
        });

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(fonts::rich_regular("Crossfade (Local Files)", 13.0, tokens.text));
            if ui
                .add(
                    egui::Slider::new(&mut dsp.crossfade_secs, 0.0..=12.0)
                        .step_by(0.5)
                        .suffix(" s"),
                )
                .changed()
            {
                changed = true;
            }
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(fonts::rich_regular("ReplayGain loudness normalization", 13.0, tokens.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if controls::toggle_switch(ui, &mut dsp.replaygain_enabled, tokens).changed() {
                    changed = true;
                }
            });
        });

        if changed {
            actions.push(UiAction::UpdateDsp(dsp));
        }
    });
}

pub fn draw_dsp_popover(
    ctx: &egui::Context,
    data: &mut AppData,
    settings: &AppSettings,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    egui::Area::new(egui::Id::unique("dsp_quick_popover"))
        .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -96.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            Frame::NONE
                .fill(tokens.card_bg)
                .stroke(Stroke::new(1.0, tokens.border))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(326.0);
                    ui.horizontal(|ui| {
                        icons::icon_widget(ui, 15.0, Icon::Sliders, tokens.accent);
                        ui.label(fonts::rich_semibold("Audio & DSP", 14.0, tokens.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if controls::icon_btn(
                                ui,
                                Icon::WinClose,
                                12.0,
                                vec2(24.0, 24.0),
                                tokens.text_muted,
                                tokens.surface_hover,
                                None,
                                6.0,
                                "Close",
                            )
                            .clicked()
                            {
                                data.dsp_popover_open = false;
                            }
                            if controls::secondary_btn(ui, Some(Icon::Settings), "Full EQ", tokens)
                                .clicked()
                            {
                                data.dsp_popover_open = false;
                                actions.push(UiAction::Navigate(Route::Settings));
                            }
                        });
                    });

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.label(fonts::rich_semibold("Output device (Soloist & Local)", 12.0, tokens.text_muted));
                    ui.add_space(4.0);
                    draw_output_device_selector(
                        ui,
                        "popover_output_device_combo",
                        260.0,
                        settings,
                        data,
                        tokens,
                        actions,
                    );

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(8.0);

                    let mut dsp = settings.dsp.clone();
                    let mut changed = false;

                    ui.horizontal(|ui| {
                        ui.label(fonts::rich_semibold("Equalizer (Local)", 12.5, tokens.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if controls::toggle_switch(ui, &mut dsp.eq_enabled, tokens).changed() {
                                changed = true;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    let builtin = builtin_eq_presets();
                    egui::ComboBox::from_id_salt("popover_eq_preset_combo")
                        .width(298.0)
                        .selected_text(&dsp.eq_preset)
                        .show_ui(ui, |ui| {
                            for p in &builtin {
                                if ui.selectable_label(dsp.eq_preset == p.name, &p.name).clicked() {
                                    actions.push(UiAction::SelectEqPreset(p.name.clone()));
                                }
                            }
                            if !settings.custom_eq_presets.is_empty() {
                                ui.separator();
                                for p in &settings.custom_eq_presets {
                                    if ui.selectable_label(dsp.eq_preset == p.name, &p.name).clicked() {
                                        actions.push(UiAction::SelectEqPreset(p.name.clone()));
                                    }
                                }
                            }
                        });
                    ui.add_space(6.0);
                    paint_eq_curve(ui, &dsp.eq_gains_db, dsp.preamp_db, dsp.eq_enabled, 52.0, tokens);

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.label(fonts::rich_regular("Speed", 12.5, tokens.text_muted));
                        if ui
                            .add(
                                egui::Slider::new(&mut dsp.speed, 0.5..=2.0)
                                    .step_by(0.05)
                                    .suffix("x"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if (dsp.speed - 1.0).abs() >= 0.01 && ui.small_button("1.0x").clicked() {
                            dsp.speed = 1.0;
                            changed = true;
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(fonts::rich_regular("Link pitch (Nightcore / Slowed)", 12.0, tokens.text_muted));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if controls::toggle_switch(ui, &mut dsp.link_pitch, tokens).changed() {
                                changed = true;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(fonts::rich_regular("Crossfade", 12.5, tokens.text_muted));
                        if ui
                            .add(
                                egui::Slider::new(&mut dsp.crossfade_secs, 0.0..=12.0)
                                    .step_by(0.5)
                                    .suffix(" s"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(fonts::rich_regular("ReplayGain", 12.0, tokens.text_muted));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if controls::toggle_switch(ui, &mut dsp.replaygain_enabled, tokens).changed() {
                                changed = true;
                            }
                        });
                    });

                    if changed {
                        actions.push(UiAction::UpdateDsp(dsp));
                    }
                });
        });
}
