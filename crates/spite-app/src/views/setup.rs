use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::controls;
use crate::fonts;
use crate::state::{Route, UiState};
use crate::theme::{ThemeTokens, draw_spotify_mark, status_pill};

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    egui::ScrollArea::vertical()
        .id_salt("setup_scroll")
        .show(ui, |ui| {
            ui.set_max_width(780.0);
            ui.horizontal(|ui| {
                draw_spotify_mark(ui, 26.0);
                ui.label(fonts::rich_bold("Welcome to spite-fy", 24.0, tokens.text));
            });
            ui.add_space(4.0);
            ui.label(fonts::rich_regular(
                "Connect your Spotify Personal Web API app and optionally enable Spotify Soloist for local PC playback.",
                13.0,
                tokens.text_muted,
            ));
            ui.add_space(18.0);

            // Step 1: Spotify Web API (Personal Tier PKCE)
            controls::card_frame(ui, tokens, |ui| {
                ui.horizontal(|ui| {
                    ui.label(fonts::rich_semibold(
                        "1. Spotify Web API (Personal Tier)",
                        16.0,
                        tokens.text,
                    ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if state.app.auth.connected {
                            status_pill(ui, "Connected", tokens.accent);
                        } else if state.app.auth.authorization_pending {
                            status_pill(ui, "Waiting for Browser…", tokens.warning);
                        } else {
                            status_pill(ui, "Required", tokens.warning);
                        }
                    });
                });
                ui.add_space(8.0);
                ui.label(fonts::rich_regular(
                    "Register the exact Redirect URI below in your Spotify Developer Dashboard app (Personal tier requires owner Premium + User Management allowlist).",
                    12.5,
                    tokens.text_muted,
                ));
                ui.add_space(8.0);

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
                    if controls::secondary_btn(ui, "Copy URI", tokens).clicked() {
                        ui.ctx().copy_text(spite_api::REDIRECT_URI.to_owned());
                        state.set_toast("Copied Redirect URI to clipboard.");
                    }
                });
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    ui.label(fonts::rich_regular(
                        "Spotify Client ID:",
                        12.5,
                        tokens.text_muted,
                    ));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.setup_client_id_input)
                            .desired_width(300.0)
                            .hint_text("32-character hex Client ID"),
                    );
                    if controls::secondary_btn(ui, "Save ID", tokens).clicked() {
                        reqs.push(UiRequest::ConfigureClientId(
                            state.setup_client_id_input.clone(),
                        ));
                    }
                });

                if let Some(ref err) = state.app.auth.error {
                    ui.add_space(6.0);
                    ui.label(fonts::rich_regular(err, 12.5, tokens.danger));
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if state.app.auth.connected {
                        let who = state
                            .app
                            .auth
                            .display_name
                            .as_deref()
                            .or(state.app.auth.user_id.as_deref())
                            .unwrap_or("Unknown");
                        ui.label(fonts::rich_semibold(
                            format!("Signed in as {who}"),
                            13.0,
                            tokens.accent,
                        ));
                        if controls::secondary_btn(ui, "Disconnect", tokens).clicked() {
                            reqs.push(UiRequest::DisconnectAuth);
                        }
                    } else if state.app.auth.authorization_pending {
                        if controls::secondary_btn(ui, "Cancel Sign-In", tokens).clicked() {
                            reqs.push(UiRequest::CancelAuth);
                        }
                        if let Some(ref url) = state.app.auth.authorization_url
                            && controls::secondary_btn(ui, "Re-open Browser", tokens).clicked()
                        {
                            crate::bridge::open_browser(url);
                        }
                    } else if controls::primary_btn(ui, "Sign in with Spotify", tokens).clicked() {
                        reqs.push(UiRequest::ConfigureClientId(
                            state.setup_client_id_input.clone(),
                        ));
                        reqs.push(UiRequest::StartAuth);
                    }
                });
            });

            ui.add_space(14.0);

            // Step 2: Spotify Soloist
            controls::card_frame(ui, tokens, |ui| {
                ui.horizontal(|ui| {
                    ui.label(fonts::rich_semibold(
                        "2. Spotify Soloist (Local Audio Playback)",
                        16.0,
                        tokens.text,
                    ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (lbl, col) = match state.app.soloist.state {
                            SoloistState::Ready => ("Ready", tokens.accent),
                            SoloistState::NeedsPairing => ("Pair in Spotify", tokens.warning),
                            SoloistState::Downloading
                            | SoloistState::Updating
                            | SoloistState::Starting => ("Working…", tokens.warning),
                            SoloistState::Error => ("Error", tokens.danger),
                            _ => ("Optional", tokens.text_muted),
                        };
                        status_pill(ui, lbl, col);
                    });
                });
                ui.add_space(6.0);
                ui.label(fonts::rich_regular(
                    "Optional headless Spotify player for local audio on this PC. You can also control any existing Spotify Connect device without Soloist.",
                    12.5,
                    tokens.text_muted,
                ));
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    let installed_txt = if state.app.soloist.installed {
                        format!("Installed ({})", state.app.soloist.version)
                    } else {
                        "Not downloaded yet".to_owned()
                    };
                    ui.label(fonts::rich_regular(installed_txt, 12.5, tokens.text_muted));
                    if controls::secondary_btn(ui, "Install / Update Soloist", tokens).clicked() {
                        reqs.push(UiRequest::InstallOrUpdateSoloist);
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
                            .desired_width(280.0)
                            .hint_text(if state.app.soloist.has_api_key {
                                "Key saved in OS credential vault (enter new key to replace)"
                            } else {
                                "Paste Soloist API key"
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

                if !state.app.soloist.error.is_empty() {
                    ui.add_space(6.0);
                    ui.label(fonts::rich_regular(
                        &state.app.soloist.error,
                        12.5,
                        tokens.warning,
                    ));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if controls::secondary_btn(ui, "Start Soloist", tokens).clicked() {
                        reqs.push(UiRequest::SetSoloistEnabled(true));
                    }
                    if state.app.soloist.state == SoloistState::NeedsPairing {
                        ui.label(fonts::rich_regular(
                            format!(
                                "Select \"{}\" in your Spotify app's Connect picker once to complete pairing.",
                                state.app.soloist.device_name
                            ),
                            12.0,
                            tokens.warning,
                        ));
                    }
                });
            });

            ui.add_space(18.0);
            ui.horizontal(|ui| {
                let can_continue = state.app.auth.connected;
                ui.add_enabled_ui(can_continue, |ui| {
                    if controls::primary_btn(ui, "Continue to spite-fy", tokens).clicked() {
                        reqs.push(UiRequest::CompleteSetup);
                        state.loading_home = true;
                        state.navigate(Route::Home);
                        reqs.push(UiRequest::LoadHome);
                    }
                });
                if !can_continue {
                    ui.label(fonts::rich_regular(
                        "Sign in with Spotify above to continue.",
                        12.0,
                        tokens.text_muted,
                    ));
                }
            });
            ui.add_space(16.0);
        });
}
