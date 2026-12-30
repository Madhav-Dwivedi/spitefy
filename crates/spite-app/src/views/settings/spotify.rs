use egui::{Align, Color32, Layout, Ui, vec2};
use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::fonts;
use crate::state::{Route, UiState};
use crate::theme;
use crate::views::setup::{DASHBOARD_URL, SETUP_GUIDE_URL, SOLOIST_KEY_URL};
use crate::views::widgets;

use super::section_card;

pub(super) fn draw_spotify_and_soloist(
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
                    theme::status_pill(ui, "Waiting for Browser…", Color32::from_rgb(240, 185, 65));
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
                    ui.label(fonts::rich_regular(
                        "Redirect URI:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            ui.label(fonts::rich_mono(
                spite_api::REDIRECT_URI,
                12.5,
                theme::text(),
            ));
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
            if widgets::link_label(ui, "Spotify Dashboard", theme::accent_fg(accent), 12.5)
                .clicked()
                && let Err(err) = crate::bridge::open_browser(DASHBOARD_URL)
            {
                state.set_error(err);
            }
            if widgets::link_label(ui, "Setup Guide", theme::accent_fg(accent), 12.5).clicked()
                && let Err(err) = crate::bridge::open_browser(SETUP_GUIDE_URL)
            {
                state.set_error(err);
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
                    SoloistState::NeedsPairing => {
                        ("Needs Pairing", Color32::from_rgb(240, 185, 65))
                    }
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
        if state.app.soloist.state == SoloistState::NeedsPairing {
            ui.add_space(6.0);
            ui.label(fonts::rich_regular(
                format!(
                    "One-time pairing: open Spotify on your phone or PC (same network), open Connect, and select \"{}\".",
                    state.app.soloist.device_name
                ),
                12.5,
                Color32::from_rgb(240, 185, 65),
            ));
        }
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
                reqs.push(UiRequest::SaveSoloistKey {
                    key: std::mem::take(&mut state.soloist_key_input),
                    enable: false,
                });
            }
            if widgets::secondary_btn(ui, "Get API Key").clicked()
                && let Err(err) = crate::bridge::open_browser(SOLOIST_KEY_URL)
            {
                state.set_error(err);
            }
            if state.app.soloist.has_api_key && widgets::secondary_btn(ui, "Clear Key").clicked() {
                reqs.push(UiRequest::ClearSoloistKey);
            }
        });
    });
}
