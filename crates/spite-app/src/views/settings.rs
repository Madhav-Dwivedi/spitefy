use egui::{CornerRadius, Sense, Stroke, pos2, vec2};
use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::controls;
use crate::fonts;
use crate::icons::{self, Icon};
use crate::state::{Route, UiState};
use crate::theme::{ThemePreset, ThemeTokens, draw_spotify_mark, resolve_preset, status_pill};

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    presets: &[ThemePreset],
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    ui.label(fonts::rich_bold("Settings", 24.0, tokens.text));
    ui.add_space(12.0);

    egui::ScrollArea::vertical()
        .id_salt("settings_scroll")
        .show(ui, |ui| {
            ui.set_max_width(820.0);

            // Appearance & Themes
            controls::card_frame(ui, tokens, |ui| {
                ui.label(fonts::rich_semibold("Appearance & Themes", 16.0, tokens.text));
                ui.label(fonts::rich_regular(
                    "Choose the visual shader preset used across the browse canvas and fullscreen Now Playing stage.",
                    12.5,
                    tokens.text_muted,
                ));
                ui.add_space(12.0);

                let active_id = resolve_preset(presets, &state.app.settings.theme_id)
                    .id
                    .clone();
                let mut picked: Option<String> = None;

                controls::card_grid(ui, presets, 210.0, 92.0, 10.0, |ui, _, preset, card_w| {
                    let selected = preset.id == active_id;
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(card_w, 88.0), Sense::click());
                    if ui.is_rect_visible(rect) {
                        let fill = if selected {
                            tokens.surface
                        } else if resp.hovered() {
                            tokens.surface_hover
                        } else {
                            tokens.window_bg
                        };
                        let border = if selected {
                            tokens.accent
                        } else if resp.hovered() {
                            tokens.border_strong
                        } else {
                            tokens.border
                        };
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(10), fill);
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(10),
                            Stroke::new(if selected { 1.5 } else { 1.0 }, border),
                            egui::StrokeKind::Inside,
                        );

                        let swatch = preset.palette.default_accent_color();
                        ui.painter().circle_filled(
                            pos2(rect.left() + 18.0, rect.top() + 20.0),
                            6.0,
                            swatch,
                        );
                        ui.painter().text(
                            pos2(rect.left() + 32.0, rect.top() + 20.0),
                            egui::Align2::LEFT_CENTER,
                            &preset.name,
                            fonts::semibold(13.5),
                            tokens.text,
                        );
                        if selected {
                            icons::paint_icon(
                                ui.painter(),
                                pos2(rect.right() - 18.0, rect.top() + 20.0),
                                15.0,
                                Icon::Check,
                                tokens.accent,
                            );
                        }

                        let mut inner = ui.new_child(
                            egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(
                                pos2(rect.left() + 12.0, rect.top() + 34.0),
                                pos2(rect.right() - 12.0, rect.bottom() - 8.0),
                            )),
                        );
                        inner.add(
                            egui::Label::new(fonts::rich_regular(
                                &preset.description,
                                11.5,
                                tokens.text_muted,
                            ))
                            .selectable(false)
                            .wrap(),
                        );
                    }
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        picked = Some(preset.id.clone());
                    }
                });

                if let Some(id) = picked
                    && id != state.app.settings.theme_id
                {
                    state.app.settings.theme_id = id.clone();
                    reqs.push(UiRequest::SetTheme(id));
                }

                ui.add_space(10.0);
                let mut floating = state.app.settings.floating_player_bar;
                if ui
                    .checkbox(&mut floating, "Floating player bar capsule")
                    .changed()
                {
                    state.app.settings.floating_player_bar = floating;
                    reqs.push(UiRequest::SetFloatingPlayerBar(floating));
                }

                let mut dynamic_acc = state.app.settings.dynamic_accent;
                if ui
                    .checkbox(&mut dynamic_acc, "Dynamic album-art accent color")
                    .changed()
                {
                    state.app.settings.dynamic_accent = dynamic_acc;
                    reqs.push(UiRequest::SetDynamicAccent(dynamic_acc));
                }
            });

            ui.add_space(14.0);

            // Spotify Web API Account
            controls::card_frame(ui, tokens, |ui| {
                ui.horizontal(|ui| {
                    draw_spotify_mark(ui, 18.0);
                    ui.label(fonts::rich_semibold(
                        "Spotify Web API (Personal Tier)",
                        16.0,
                        tokens.text,
                    ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if state.app.auth.connected {
                            status_pill(ui, "Connected", tokens.accent);
                        } else {
                            status_pill(ui, "Signed Out", tokens.warning);
                        }
                    });
                });
                ui.add_space(8.0);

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
                        13.0,
                        tokens.text,
                    ));
                }
                ui.horizontal(|ui| {
                    ui.label(fonts::rich_regular(
                        "Redirect URI:",
                        12.5,
                        tokens.text_muted,
                    ));
                    ui.label(fonts::rich_mono(
                        spite_api::REDIRECT_URI,
                        12.0,
                        tokens.text,
                    ));
                    if controls::secondary_btn(ui, "Copy", tokens).clicked() {
                        ui.ctx().copy_text(spite_api::REDIRECT_URI.to_owned());
                        state.set_toast("Copied Redirect URI.");
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(fonts::rich_regular("Client ID:", 12.5, tokens.text_muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.setup_client_id_input)
                            .desired_width(290.0),
                    );
                    if controls::secondary_btn(ui, "Update Client ID", tokens).clicked() {
                        reqs.push(UiRequest::ConfigureClientId(
                            state.setup_client_id_input.clone(),
                        ));
                    }
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if state.app.auth.connected {
                        if controls::secondary_btn(ui, "Disconnect Account", tokens).clicked() {
                            reqs.push(UiRequest::DisconnectAuth);
                        }
                    } else if state.app.auth.authorization_pending {
                        if controls::secondary_btn(ui, "Cancel Sign-In", tokens).clicked() {
                            reqs.push(UiRequest::CancelAuth);
                        }
                    } else if controls::primary_btn(ui, "Sign in with Spotify", tokens).clicked() {
                        reqs.push(UiRequest::ConfigureClientId(
                            state.setup_client_id_input.clone(),
                        ));
                        reqs.push(UiRequest::StartAuth);
                    }
                    if controls::secondary_btn(ui, "Open Setup Wizard", tokens).clicked() {
                        state.navigate(Route::Setup);
                    }
                });
            });

            ui.add_space(14.0);

            // Spotify Soloist
            controls::card_frame(ui, tokens, |ui| {
                ui.horizontal(|ui| {
                    ui.label(fonts::rich_semibold(
                        "Spotify Soloist (Local Audio)",
                        16.0,
                        tokens.text,
                    ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let color = match state.app.soloist.state {
                            SoloistState::Ready => tokens.accent,
                            SoloistState::NeedsPairing => tokens.warning,
                            SoloistState::Error => tokens.danger,
                            _ => tokens.text_muted,
                        };
                        status_pill(ui, &format!("{:?}", state.app.soloist.state), color);
                    });
                });
                ui.add_space(6.0);

                let mut enabled = state.app.settings.soloist_enabled;
                if ui
                    .checkbox(&mut enabled, "Enable Spotify Soloist daemon")
                    .changed()
                {
                    reqs.push(UiRequest::SetSoloistEnabled(enabled));
                }
                ui.label(fonts::rich_regular(
                    format!(
                        "Binary: {} | Device name: {}",
                        if state.app.soloist.installed {
                            &state.app.soloist.version
                        } else {
                            "Not installed"
                        },
                        state.app.soloist.device_name
                    ),
                    12.0,
                    tokens.text_muted,
                ));
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if controls::secondary_btn(ui, "Install / Check Updates", tokens).clicked() {
                        reqs.push(UiRequest::InstallOrUpdateSoloist);
                    }
                    if controls::secondary_btn(ui, "Restart Soloist", tokens).clicked() {
                        reqs.push(UiRequest::RestartSoloist);
                    }
                    if state.app.soloist.state == SoloistState::Ready
                        && !state.app.soloist.is_active
                        && controls::primary_btn(ui, "Activate Device", tokens).clicked()
                    {
                        reqs.push(UiRequest::ActivateSoloist);
                    }
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(fonts::rich_regular(
                        "Audio Cache Limit (MB, 0 = unlimited):",
                        12.5,
                        tokens.text_muted,
                    ));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.cache_limit_input)
                            .desired_width(90.0),
                    );
                    if controls::secondary_btn(ui, "Save Limit", tokens).clicked()
                        && let Ok(mb) = state.cache_limit_input.trim().parse::<u64>()
                    {
                        reqs.push(UiRequest::SaveCacheLimit(mb));
                    }
                });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(fonts::rich_regular(
                        "Soloist API Key:",
                        12.5,
                        tokens.text_muted,
                    ));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.soloist_key_input)
                            .password(true)
                            .desired_width(240.0)
                            .hint_text(if state.app.soloist.has_api_key {
                                "Key stored securely in OS keyring"
                            } else {
                                "Paste key"
                            }),
                    );
                    if controls::secondary_btn(ui, "Save Key", tokens).clicked()
                        && !state.soloist_key_input.trim().is_empty()
                    {
                        reqs.push(UiRequest::SaveSoloistKey(state.soloist_key_input.clone()));
                        state.soloist_key_input.clear();
                    }
                    if state.app.soloist.has_api_key
                        && controls::secondary_btn(ui, "Clear Key", tokens).clicked()
                    {
                        reqs.push(UiRequest::ClearSoloistKey);
                    }
                });
            });

            ui.add_space(14.0);

            // Discovery & Local SQLite Store
            controls::card_frame(ui, tokens, |ui| {
                ui.label(fonts::rich_semibold(
                    "Discovery & Local Storage",
                    16.0,
                    tokens.text,
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(fonts::rich_regular(
                        "ListenBrainz Username (optional):",
                        12.5,
                        tokens.text_muted,
                    ));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.lb_user_input)
                            .desired_width(220.0)
                            .hint_text("e.g. your_lb_handle"),
                    );
                    if controls::secondary_btn(ui, "Save", tokens).clicked() {
                        reqs.push(UiRequest::SaveListenBrainzUser(state.lb_user_input.clone()));
                    }
                });
                ui.add_space(8.0);
                let s = &state.app.store_stats;
                ui.label(fonts::rich_regular(
                    format!(
                        "SQLite Cache Stats — API Cache: {} · Playlist Snapshots: {} · Play History: {} · Artist Releases: {} · URI Map: {}",
                        s.api_cache_rows,
                        s.playlist_snapshots,
                        s.play_history_rows,
                        s.artist_releases_rows,
                        s.discovery_mappings
                    ),
                    12.0,
                    tokens.text_faint,
                ));
            });
            ui.add_space(16.0);
        });
}
