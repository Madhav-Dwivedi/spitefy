use std::path::Path;

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Image, Layout, Rect, Sense, Slider, Stroke,
    StrokeKind, Ui, pos2, vec2,
};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset;
use crate::state::{Route, UiState};
use crate::theme::{self, AccentSource, Appearance};
use crate::views::widgets;

use super::section_card;

pub(super) fn draw_appearance(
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
                                fonts::paint_icon(
                                    painter,
                                    badge.center(),
                                    icon::CHECK,
                                    12.5,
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
            ui.label(fonts::rich_regular(
                "Accent Source:",
                13.5,
                theme::text_dim(),
            ));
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
                        reqs.push(UiRequest::SetAccentSource(
                            AccentSource::File.key().to_owned(),
                        ));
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

pub(super) fn draw_window(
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
        #[cfg(windows)]
        if widgets::secondary_btn(ui, "Register Start menu shortcut")
            .on_hover_text(
                "Fix ‘Unknown app’ in Windows media controls for this portable copy of spitefy.",
            )
            .clicked()
        {
            match crate::win_identity::register_shortcut() {
                Ok(()) => state.set_toast("Start menu shortcut registered. Restart spitefy to refresh Windows media controls."),
                Err(err) => state.set_toast(format!("Could not register shortcut. {err}")),
            }
        }
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut notify = state.app.settings.track_change_notifications;
            if widgets::toggle_switch(ui, &mut notify, accent).changed() {
                state.app.settings.track_change_notifications = notify;
                reqs.push(UiRequest::SetTrackChangeNotifications(notify));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Show desktop notifications when song changes",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Displays a Windows tray notification with the track title and artist on track change.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Launch on Windows Startup:",
                13.5,
                theme::text_dim(),
            ));
            for (key, label) in [("off", "Off"), ("open", "Open"), ("minimized", "Minimized")] {
                let sel = state.app.settings.startup_mode.eq_ignore_ascii_case(key);
                if widgets::chip(ui, label, sel, accent).clicked() {
                    state.app.settings.startup_mode = key.to_owned();
                    reqs.push(UiRequest::SetStartupMode(key.to_owned()));
                }
            }
        });
    });

    ui.add_space(16.0);

    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "Display & Density",
            16.5,
            theme::text(),
        ));
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular("UI Zoom:", 13.5, theme::text_dim()));
            for (scale, label) in [
                (0.85_f32, "85%"),
                (0.90, "90%"),
                (1.00, "100%"),
                (1.10, "110%"),
                (1.25, "125%"),
            ] {
                let sel = (state.app.settings.ui_scale - scale).abs() < 0.02;
                if widgets::chip(ui, label, sel, accent).clicked() {
                    state.app.settings.ui_scale = scale;
                    reqs.push(UiRequest::SetUiScale(scale));
                }
            }
        });
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut compact = state.app.settings.compact_track_rows;
            if widgets::toggle_switch(ui, &mut compact, accent).changed() {
                state.app.settings.compact_track_rows = compact;
                reqs.push(UiRequest::SetCompactTrackRows(compact));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Compact track list density",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Reduces track row height so more songs fit on screen at once.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut show_unavail = state.app.settings.show_unavailable_tracks;
            if widgets::toggle_switch(ui, &mut show_unavail, accent).changed() {
                state.app.settings.show_unavailable_tracks = show_unavail;
                reqs.push(UiRequest::SetShowUnavailableTracks(show_unavail));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Show unavailable songs in playlists",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Display region-locked or removed playlist entries.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
    });
}
