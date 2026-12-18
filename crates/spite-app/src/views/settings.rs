use egui::RichText;
use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::state::{Route, UiState};
use crate::theme::{DARK, accent_button, draw_spotify_mark, status_pill};
use crate::views::widgets::card_frame;

pub fn draw(ui: &mut egui::Ui, state: &mut UiState, reqs: &mut Vec<UiRequest>) {
    ui.label(RichText::new("Settings").size(24.0).strong());
    ui.add_space(10.0);

    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.set_max_width(780.0);

        // Spotify Web API Account
        card_frame(ui, |ui| {
            ui.horizontal(|ui| {
                draw_spotify_mark(ui, 18.0);
                ui.label(RichText::new("Spotify Web API (Personal Tier)").size(16.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if state.app.auth.connected {
                        status_pill(ui, "Connected", DARK.accent);
                    } else {
                        status_pill(ui, "Signed Out", DARK.warning);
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
                ui.label(format!("Signed in as: {who}"));
            }
            ui.horizontal(|ui| {
                ui.label("Redirect URI:");
                ui.monospace(spite_api::REDIRECT_URI);
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(spite_api::REDIRECT_URI.to_owned());
                    state.set_toast("Copied Redirect URI.");
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Client ID:");
                ui.add(
                    egui::TextEdit::singleline(&mut state.setup_client_id_input).desired_width(290.0),
                );
                if ui.button("Update Client ID").clicked() {
                    reqs.push(UiRequest::ConfigureClientId(
                        state.setup_client_id_input.clone(),
                    ));
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if state.app.auth.connected {
                    if ui.button("Disconnect Account").clicked() {
                        reqs.push(UiRequest::DisconnectAuth);
                    }
                } else if state.app.auth.authorization_pending {
                    if ui.button("Cancel Sign-In").clicked() {
                        reqs.push(UiRequest::CancelAuth);
                    }
                } else if accent_button(ui, "Sign in with Spotify").clicked() {
                    reqs.push(UiRequest::ConfigureClientId(
                        state.setup_client_id_input.clone(),
                    ));
                    reqs.push(UiRequest::StartAuth);
                }
                if ui.button("Open Setup Wizard").clicked() {
                    state.navigate(Route::Setup);
                }
            });
        });

        ui.add_space(12.0);

        // Spotify Soloist
        card_frame(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Spotify Soloist (Local Audio)").size(16.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let color = match state.app.soloist.state {
                        SoloistState::Ready => DARK.accent,
                        SoloistState::NeedsPairing => DARK.warning,
                        SoloistState::Error => DARK.danger,
                        _ => DARK.text_muted,
                    };
                    status_pill(ui, &format!("{:?}", state.app.soloist.state), color);
                });
            });
            ui.add_space(6.0);

            let mut enabled = state.app.settings.soloist_enabled;
            if ui.checkbox(&mut enabled, "Enable Spotify Soloist daemon").changed() {
                reqs.push(UiRequest::SetSoloistEnabled(enabled));
            }
            ui.label(
                RichText::new(format!(
                    "Binary: {} | Device name: {}",
                    if state.app.soloist.installed {
                        &state.app.soloist.version
                    } else {
                        "Not installed"
                    },
                    state.app.soloist.device_name
                ))
                .size(12.0)
                .color(DARK.text_secondary),
            );
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                if ui.button("Install / Check Updates").clicked() {
                    reqs.push(UiRequest::InstallOrUpdateSoloist);
                }
                if ui.button("Restart Soloist").clicked() {
                    reqs.push(UiRequest::RestartSoloist);
                }
                if state.app.soloist.state == SoloistState::Ready
                    && !state.app.soloist.is_active
                    && ui.button("Activate Device").clicked()
                {
                    reqs.push(UiRequest::ActivateSoloist);
                }
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Audio Cache Limit (MB, 0 = unlimited):");
                ui.add(egui::TextEdit::singleline(&mut state.cache_limit_input).desired_width(90.0));
                if ui.button("Save Limit").clicked()
                    && let Ok(mb) = state.cache_limit_input.trim().parse::<u64>()
                {
                    reqs.push(UiRequest::SaveCacheLimit(mb));
                }
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Soloist API Key:");
                ui.add(
                    egui::TextEdit::singleline(&mut state.soloist_key_input)
                        .password(true)
                        .desired_width(250.0)
                        .hint_text(if state.app.soloist.has_api_key {
                            "Key stored securely in OS keyring"
                        } else {
                            "Paste key"
                        }),
                );
                if ui.button("Save Key").clicked() && !state.soloist_key_input.trim().is_empty() {
                    reqs.push(UiRequest::SaveSoloistKey(state.soloist_key_input.clone()));
                    state.soloist_key_input.clear();
                }
                if state.app.soloist.has_api_key && ui.button("Clear Key").clicked() {
                    reqs.push(UiRequest::ClearSoloistKey);
                }
            });
        });

        ui.add_space(12.0);

        // Discovery & Local SQLite Store
        card_frame(ui, |ui| {
            ui.label(
                RichText::new("Discovery & Local Storage")
                    .size(16.0)
                    .strong(),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("ListenBrainz Username (optional):");
                ui.add(
                    egui::TextEdit::singleline(&mut state.lb_user_input)
                        .desired_width(220.0)
                        .hint_text("e.g. your_lb_handle"),
                );
                if ui.button("Save").clicked() {
                    reqs.push(UiRequest::SaveListenBrainzUser(state.lb_user_input.clone()));
                }
            });
            ui.add_space(8.0);
            let s = &state.app.store_stats;
            ui.label(
                RichText::new(format!(
                    "SQLite Cache Stats — API Cache: {} · Playlist Snapshots: {} · Play History: {} · Artist Releases: {} · URI Map: {}",
                    s.api_cache_rows,
                    s.playlist_snapshots,
                    s.play_history_rows,
                    s.artist_releases_rows,
                    s.discovery_mappings
                ))
                .size(12.0)
                .color(DARK.text_secondary),
            );
        });
    });
}
