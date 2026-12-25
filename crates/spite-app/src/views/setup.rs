//! Guided Bring-Your-Own-Client-ID (BYOK) Spotify Personal-tier Setup Wizard.

use std::path::Path;

use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, Stroke, Ui, vec2};
use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::fonts;
use crate::state::{Route, UiState};
use crate::theme;
use crate::views::widgets;

pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    _themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    ui.set_max_width(800.0);

    widgets::row_centered(ui, 34.0, |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        theme::draw_spotify_mark(ui, 28.0);
        ui.label(fonts::rich_bold("Welcome to spitefy", 26.0, theme::text()));
    });
    ui.add_space(6.0);
    ui.label(fonts::rich_regular(
        "Connect your own Spotify Developer app (Personal tier, PKCE — no Client Secret needed) and optionally enable Spotify Soloist for local audio playback.",
        13.5,
        theme::text_dim(),
    ));
    ui.add_space(20.0);

    let label_w = 124.0;

    // Step 1: Spotify Web API (Personal Tier BYOK + PKCE)
    Frame::NONE
        .fill(theme::glass(0.05))
        .stroke(Stroke::new(1.0, theme::glass(0.10)))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            widgets::row_centered(ui, 28.0, |ui| {
                ui.label(fonts::rich_semibold(
                    "1. Spotify Web API (Personal Tier)",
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
                        theme::status_pill(ui, "Required", Color32::from_rgb(240, 185, 65));
                    }
                });
            });
            ui.add_space(10.0);

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                ui.label(fonts::rich_regular("Open the ", 13.0, theme::text_dim()));
                if widgets::link_label(
                    ui,
                    "Spotify Developer Dashboard",
                    theme::accent_fg(accent),
                    13.0,
                )
                .clicked()
                    && let Err(err) =
                        crate::bridge::open_browser("https://developer.spotify.com/dashboard")
                {
                    state.set_error(err);
                }
                ui.label(fonts::rich_regular(
                    ", create a Personal-tier app (requires owner Premium + Dashboard User Management allowlist), and register the exact Redirect URI below:",
                    13.0,
                    theme::text_dim(),
                ));
            });
            ui.add_space(12.0);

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
                if widgets::secondary_btn(ui, "Copy URI").clicked() {
                    ui.ctx().copy_text(spite_api::REDIRECT_URI.to_owned());
                    state.set_toast("Copied Redirect URI to clipboard.");
                }
            });
            ui.add_space(8.0);

            widgets::row_wrapped_centered(ui, 36.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                ui.allocate_ui_with_layout(
                    vec2(label_w, 34.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(fonts::rich_regular(
                            "Spotify Client ID:",
                            13.0,
                            theme::text_dim(),
                        ));
                    },
                );
                widgets::text_input(
                    ui,
                    &mut state.setup_client_id_input,
                    310.0,
                    "32-character hex Client ID",
                );
                if widgets::secondary_btn(ui, "Save ID").clicked() {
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
                    let who = state
                        .app
                        .auth
                        .display_name
                        .as_deref()
                        .or(state.app.auth.user_id.as_deref())
                        .unwrap_or("Unknown");
                    ui.label(fonts::rich_semibold(
                        format!("Signed in as {who}"),
                        13.5,
                        theme::accent_fg(accent),
                    ));
                    if widgets::secondary_btn(ui, "Disconnect").clicked() {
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

    // Step 2: Spotify Soloist
    Frame::NONE
        .fill(theme::glass(0.05))
        .stroke(Stroke::new(1.0, theme::glass(0.10)))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            widgets::row_centered(ui, 28.0, |ui| {
                ui.label(fonts::rich_semibold(
                    "2. Spotify Soloist (Local Audio Playback)",
                    16.5,
                    theme::text(),
                ));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (lbl, col) = match state.app.soloist.state {
                        SoloistState::Ready => ("Ready", accent),
                        SoloistState::NeedsPairing => {
                            ("Pair in Spotify", Color32::from_rgb(240, 185, 65))
                        }
                        SoloistState::Downloading
                        | SoloistState::Updating
                        | SoloistState::Starting => ("Working…", Color32::from_rgb(240, 185, 65)),
                        SoloistState::Error => ("Error", Color32::from_rgb(235, 95, 95)),
                        _ => ("Optional", theme::text_faint()),
                    };
                    theme::status_pill(ui, lbl, col);
                });
            });
            ui.add_space(8.0);
            ui.label(fonts::rich_regular(
                "Optional headless Spotify player for direct audio on this PC. You can also control any existing Spotify Connect device without Soloist.",
                13.0,
                theme::text_dim(),
            ));
            ui.add_space(12.0);

            let soloist_busy = matches!(
                state.app.soloist.state,
                SoloistState::Downloading | SoloistState::Updating | SoloistState::Starting
            );
            widgets::row_wrapped_centered(ui, 34.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                let installed_txt = if state.app.soloist.installed {
                    format!("Installed ({})", state.app.soloist.version)
                } else {
                    "Not downloaded yet".to_owned()
                };
                ui.label(fonts::rich_regular(installed_txt, 13.0, theme::text_dim()));
                ui.add_enabled_ui(!soloist_busy, |ui| {
                    if widgets::secondary_btn(ui, "Install / Update Soloist").clicked() {
                        reqs.push(UiRequest::InstallOrUpdateSoloist);
                    }
                });
            });
            ui.add_space(8.0);

            widgets::row_wrapped_centered(ui, 36.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                ui.allocate_ui_with_layout(
                    vec2(label_w, 34.0),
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
                    280.0,
                    if state.app.soloist.has_api_key {
                        "Key saved securely in OS credential vault"
                    } else {
                        "Paste Soloist API key"
                    },
                );
                if widgets::secondary_btn(ui, "Save Key").clicked()
                    && !state.soloist_key_input.trim().is_empty()
                {
                    reqs.push(UiRequest::SaveSoloistKey(state.soloist_key_input.clone()));
                    state.soloist_key_input.clear();
                }
                if state.app.soloist.has_api_key
                    && widgets::secondary_btn(ui, "Clear Key").clicked()
                {
                    reqs.push(UiRequest::ClearSoloistKey);
                }
            });

            if !state.app.soloist.error.is_empty() {
                ui.add_space(8.0);
                ui.label(fonts::rich_regular(
                    &state.app.soloist.error,
                    12.5,
                    Color32::from_rgb(240, 185, 65),
                ));
            }

            ui.add_space(10.0);
            widgets::row_wrapped_centered(ui, 34.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                ui.add_enabled_ui(!soloist_busy, |ui| {
                    if widgets::secondary_btn(ui, "Start Soloist").clicked() {
                        reqs.push(UiRequest::SetSoloistEnabled(true));
                    }
                    if (state.app.soloist.enabled
                        || state.app.soloist.state == SoloistState::Error)
                        && widgets::secondary_btn(ui, "Restart / Retry").clicked()
                    {
                        if state.app.soloist.enabled {
                            reqs.push(UiRequest::RestartSoloist);
                        } else {
                            reqs.push(UiRequest::SetSoloistEnabled(true));
                        }
                    }
                    if matches!(
                        state.app.soloist.state,
                        SoloistState::NeedsPairing | SoloistState::Error
                    ) && widgets::secondary_btn(ui, "Reset Pairing").clicked()
                    {
                        reqs.push(UiRequest::ResetSoloistSession);
                    }
                });
                if state.app.soloist.state == SoloistState::NeedsPairing {
                    ui.label(fonts::rich_regular(
                        format!(
                            "Select \"{}\" in your Spotify app's Connect picker once to complete pairing.",
                            state.app.soloist.device_name
                        ),
                        12.5,
                        Color32::from_rgb(240, 185, 65),
                    ));
                }
            });
        });

    ui.add_space(20.0);
    widgets::row_wrapped_centered(ui, 36.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 6.0);
        let can_continue = state.app.auth.connected;
        ui.add_enabled_ui(can_continue, |ui| {
            if widgets::primary_btn(ui, "Continue to spitefy", accent).clicked() {
                reqs.push(UiRequest::CompleteSetup);
                state.loading_home = true;
                state.navigate(Route::Home);
                reqs.push(UiRequest::LoadHome(state.top_tracks_range));
            }
        });
        if !can_continue {
            if widgets::secondary_btn(ui, "Continue Offline (Local Files)").clicked() {
                reqs.push(UiRequest::CompleteSetup);
                state.library_tab = crate::state::LibraryTab::LocalFiles;
                state.local_scan_loading = true;
                reqs.push(UiRequest::ScanLocalFiles);
                state.navigate(Route::Library);
            }
            ui.label(fonts::rich_regular(
                "Sign in with Spotify above, or continue offline to play Local Files.",
                12.5,
                theme::text_faint(),
            ));
        }
    });
}
