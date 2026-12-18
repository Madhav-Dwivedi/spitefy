use egui::RichText;
use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::state::{Route, UiState};
use crate::theme::{DARK, accent_button, draw_spotify_mark, status_pill};
use crate::views::widgets::card_frame;

pub fn draw(ui: &mut egui::Ui, state: &mut UiState, reqs: &mut Vec<UiRequest>) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.set_max_width(760.0);
        ui.horizontal(|ui| {
            draw_spotify_mark(ui, 26.0);
            ui.label(
                RichText::new("Welcome to spite-fy")
                    .size(24.0)
                    .color(DARK.text_primary)
                    .strong(),
            );
        });
        ui.label(
            RichText::new(
                "Connect your Spotify Personal Web API app and optionally enable Spotify Soloist for local PC playback.",
            )
            .color(DARK.text_secondary),
        );
        ui.add_space(16.0);

        // Step 1: Spotify Web API (Personal Tier PKCE)
        card_frame(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("1. Spotify Web API (Personal Tier)").size(16.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if state.app.auth.connected {
                        status_pill(ui, "Connected", DARK.accent);
                    } else if state.app.auth.authorization_pending {
                        status_pill(ui, "Waiting for Browser…", DARK.warning);
                    } else {
                        status_pill(ui, "Required", DARK.warning);
                    }
                });
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Register the exact Redirect URI below in your Spotify Developer Dashboard app (Personal tier requires owner Premium + User Management allowlist).",
                )
                .size(12.5)
                .color(DARK.text_secondary),
            );
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                ui.label(RichText::new("Redirect URI:").color(DARK.text_muted));
                ui.monospace(spite_api::REDIRECT_URI);
                if ui.small_button("Copy URI").clicked() {
                    ui.ctx().copy_text(spite_api::REDIRECT_URI.to_owned());
                    state.set_toast("Copied Redirect URI to clipboard.");
                }
            });
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.label("Spotify Client ID:");
                ui.add(
                    egui::TextEdit::singleline(&mut state.setup_client_id_input)
                        .desired_width(300.0)
                        .hint_text("32-character hex Client ID"),
                );
                if ui.button("Save ID").clicked() {
                    reqs.push(UiRequest::ConfigureClientId(
                        state.setup_client_id_input.clone(),
                    ));
                }
            });

            if let Some(ref err) = state.app.auth.error {
                ui.add_space(4.0);
                ui.label(RichText::new(err).color(DARK.danger));
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if state.app.auth.connected {
                    let who = state
                        .app
                        .auth
                        .display_name
                        .as_deref()
                        .or(state.app.auth.user_id.as_deref())
                        .unwrap_or("Unknown");
                    ui.label(
                        RichText::new(format!("Signed in as {who}"))
                            .color(DARK.accent)
                            .strong(),
                    );
                    if ui.button("Disconnect").clicked() {
                        reqs.push(UiRequest::DisconnectAuth);
                    }
                } else if state.app.auth.authorization_pending {
                    if ui.button("Cancel Sign-In").clicked() {
                        reqs.push(UiRequest::CancelAuth);
                    }
                    if let Some(ref url) = state.app.auth.authorization_url
                        && ui.small_button("Re-open Browser").clicked()
                    {
                        crate::bridge::open_browser(url);
                    }
                } else if accent_button(ui, "Sign in with Spotify").clicked() {
                    reqs.push(UiRequest::ConfigureClientId(
                        state.setup_client_id_input.clone(),
                    ));
                    reqs.push(UiRequest::StartAuth);
                }
            });
        });

        ui.add_space(14.0);

        // Step 2: Spotify Soloist
        card_frame(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("2. Spotify Soloist (Local Audio Playback)")
                        .size(16.0)
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (lbl, col) = match state.app.soloist.state {
                        SoloistState::Ready => ("Ready", DARK.accent),
                        SoloistState::NeedsPairing => ("Pair in Spotify", DARK.warning),
                        SoloistState::Downloading | SoloistState::Updating | SoloistState::Starting => {
                            ("Working…", DARK.warning)
                        }
                        SoloistState::Error => ("Error", DARK.danger),
                        _ => ("Optional", DARK.text_muted),
                    };
                    status_pill(ui, lbl, col);
                });
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Optional headless Spotify player for local audio on this PC. You can also control any existing Spotify Connect device without Soloist.",
                )
                .size(12.5)
                .color(DARK.text_secondary),
            );
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                let installed_txt = if state.app.soloist.installed {
                    format!("Installed ({})", state.app.soloist.version)
                } else {
                    "Not downloaded yet".to_owned()
                };
                ui.label(RichText::new(installed_txt).size(12.5).color(DARK.text_secondary));
                if ui.button("Install / Update Soloist").clicked() {
                    reqs.push(UiRequest::InstallOrUpdateSoloist);
                }
            });
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.label("Soloist API Key:");
                ui.add(
                    egui::TextEdit::singleline(&mut state.soloist_key_input)
                        .password(true)
                        .desired_width(280.0)
                        .hint_text(if state.app.soloist.has_api_key {
                            "Key saved in OS credential vault (enter new key to replace)"
                        } else {
                            "Paste Soloist API key"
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

            if !state.app.soloist.error.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new(&state.app.soloist.error).color(DARK.warning));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Start Soloist").clicked() {
                    reqs.push(UiRequest::SetSoloistEnabled(true));
                }
                if state.app.soloist.state == SoloistState::NeedsPairing {
                    ui.label(
                        RichText::new(format!(
                            "Select \"{}\" in your Spotify app's Connect picker once to complete pairing.",
                            state.app.soloist.device_name
                        ))
                        .size(12.0)
                        .color(DARK.warning),
                    );
                }
            });
        });

        ui.add_space(16.0);
        ui.horizontal(|ui| {
            let can_continue = state.app.auth.connected;
            if ui
                .add_enabled(
                    can_continue,
                    egui::Button::new(
                        RichText::new("Continue to spite-fy →")
                            .color(egui::Color32::from_rgb(10, 12, 12))
                            .strong(),
                    )
                    .fill(DARK.accent),
                )
                .clicked()
            {
                reqs.push(UiRequest::CompleteSetup);
                state.loading_home = true;
                state.navigate(Route::Home);
                reqs.push(UiRequest::LoadHome);
            }
            if !can_continue {
                ui.label(
                    RichText::new("Sign in with Spotify above to continue.")
                        .size(12.0)
                        .color(DARK.text_muted),
                );
            }
        });
    });
}
