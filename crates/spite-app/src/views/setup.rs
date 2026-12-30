//! Guided 3-step Spotify Personal-tier & Spotify Soloist onboarding wizard.

use std::path::Path;

use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, Stroke, Ui, vec2};
use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::fonts;
use crate::state::{Route, SetupStep, UiState};
use crate::theme;
use crate::views::widgets;

pub const DASHBOARD_URL: &str = "https://developer.spotify.com/dashboard";
pub const SOLOIST_KEY_URL: &str = "https://developer.spotify.com/dashboard/soloist";
pub const SETUP_GUIDE_URL: &str =
    "https://github.com/Madhav-Dwivedi/spitefy/blob/main/docs/SETUP.md";

const AMBER: Color32 = Color32::from_rgb(240, 185, 65);
const DANGER: Color32 = Color32::from_rgb(235, 95, 95);

pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    _themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let avail_w = ui.available_width();
    let content_w = avail_w.min(780.0);
    let side_pad = ((avail_w - content_w) * 0.5).max(0.0);
    let top_pad = ((ui.available_height() - 620.0) * 0.22).clamp(4.0, 44.0);

    ui.add_space(top_pad);
    ui.horizontal(|ui| {
        if side_pad > 0.0 {
            ui.add_space(side_pad);
        }
        ui.vertical(|ui| {
            ui.set_width(content_w);
            if state.setup_saving {
                ui.disable();
            }
            draw_wizard(ui, state, accent, reqs);
        });
    });
}

fn draw_wizard(ui: &mut Ui, state: &mut UiState, accent: Color32, reqs: &mut Vec<UiRequest>) {
    // Header
    widgets::row_centered(ui, 36.0, |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        theme::draw_spotify_mark(ui, 28.0);
        ui.label(fonts::rich_bold("Welcome to spitefy", 26.0, theme::text()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if state.app.settings.setup_completed
                && widgets::secondary_btn(ui, "Back to spitefy").clicked()
            {
                state.navigate(Route::Home);
            }
            if widgets::link_label(ui, "Visual Setup Guide", theme::accent_fg(accent), 13.0)
                .clicked()
                && let Err(err) = crate::bridge::open_browser(SETUP_GUIDE_URL)
            {
                state.set_error(err);
            }
        });
    });
    ui.add_space(6.0);
    ui.label(fonts::rich_regular(
        "Finish this quick setup once before spitefy opens — after this, you'll boot straight into your music.",
        13.5,
        theme::text_dim(),
    ));
    ui.add_space(18.0);

    // 3-step progress bar
    draw_stepper(ui, state, accent);
    ui.add_space(16.0);

    // Active step card
    match state.setup_step {
        SetupStep::Spotify => draw_step_spotify(ui, state, accent, reqs),
        SetupStep::Soloist => draw_step_soloist(ui, state, accent, reqs),
        SetupStep::Finish => draw_step_finish(ui, state, accent, reqs),
    }

    // Offline / Local Files escape hatch (always available before signing in)
    if !state.app.auth.connected {
        ui.add_space(16.0);
        widgets::row_wrapped_centered(ui, 32.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 6.0);
            if widgets::secondary_btn(ui, "Use Offline (Local Files only)").clicked() {
                request_setup(state, reqs, true);
            }
            ui.label(fonts::rich_regular(
                "Play local FLAC, MP3, OGG, WAV, or M4A libraries with no Spotify account required.",
                12.5,
                theme::text_faint(),
            ));
        });
    }
}

fn draw_stepper(ui: &mut Ui, state: &mut UiState, accent: Color32) {
    let spotify_done = state.app.auth.connected;
    let soloist_done = state.app.soloist.state == SoloistState::Ready;
    let soloist_in_progress = matches!(
        state.app.soloist.state,
        SoloistState::Downloading
            | SoloistState::Updating
            | SoloistState::Starting
            | SoloistState::NeedsPairing
    );

    let steps = [
        (
            SetupStep::Spotify,
            "1",
            "Connect Spotify",
            spotify_done,
            false,
        ),
        (
            SetupStep::Soloist,
            "2",
            "Local Audio (Soloist)",
            soloist_done,
            soloist_in_progress,
        ),
        (
            SetupStep::Finish,
            "3",
            "Pair & Launch",
            spotify_done && soloist_done,
            state.app.soloist.state == SoloistState::NeedsPairing,
        ),
    ];

    widgets::row_wrapped_centered(ui, 40.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (idx, (step, num, title, done, working)) in steps.into_iter().enumerate() {
            let active = state.setup_step == step;
            let fill = if active {
                theme::with_alpha(accent, 0.16)
            } else if done {
                theme::glass(0.06)
            } else {
                theme::glass(0.03)
            };
            let stroke_col = if active {
                theme::with_alpha(accent, 0.55)
            } else {
                theme::glass(0.10)
            };

            let resp = Frame::NONE
                .fill(fill)
                .stroke(Stroke::new(1.0, stroke_col))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let badge_bg = if done {
                            accent
                        } else if working {
                            AMBER
                        } else if active {
                            theme::with_alpha(accent, 0.85)
                        } else {
                            theme::glass(0.14)
                        };
                        let badge_fg = if done || working || active {
                            theme::on_fill(badge_bg)
                        } else {
                            theme::text_dim()
                        };
                        let (brect, _) =
                            ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover());
                        ui.painter().circle_filled(brect.center(), 10.0, badge_bg);
                        if done {
                            let g = ui.painter().layout_no_wrap(
                                fonts::icon::CHECK.to_string(),
                                fonts::icon_font(12.0),
                                badge_fg,
                            );
                            ui.painter()
                                .galley(brect.center() - g.size() * 0.5, g, badge_fg);
                        } else {
                            let g = ui.painter().layout_no_wrap(
                                num.to_owned(),
                                fonts::semibold(11.5),
                                badge_fg,
                            );
                            ui.painter()
                                .galley(brect.center() - g.size() * 0.5, g, badge_fg);
                        }

                        let text_col = if active || done {
                            theme::text()
                        } else {
                            theme::text_dim()
                        };
                        ui.label(fonts::rich_semibold(title, 13.0, text_col));
                    });
                })
                .response
                .interact(egui::Sense::click());

            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                state.setup_step = step;
            }

            if idx + 1 < 3 {
                ui.label(
                    egui::RichText::new(fonts::icon::CHEVRON_RIGHT.to_string())
                        .font(fonts::icon_font(14.0))
                        .color(theme::text_faint()),
                );
            }
        }
    });
}

fn step_card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    Frame::NONE
        .fill(theme::glass(0.05))
        .stroke(Stroke::new(1.0, theme::glass(0.10)))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(20))
        .show(ui, add_contents);
}

fn numbered_step(ui: &mut Ui, num: &str, accent: Color32, add_body: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), 10.0, theme::with_alpha(accent, 0.18));
        ui.painter().circle_stroke(
            rect.center(),
            10.0,
            Stroke::new(1.0, theme::with_alpha(accent, 0.40)),
        );
        let g = ui.painter().layout_no_wrap(
            num.to_owned(),
            fonts::semibold(11.5),
            theme::accent_fg(accent),
        );
        ui.painter()
            .galley(rect.center() - g.size() * 0.5, g, theme::accent_fg(accent));
        ui.vertical(|ui| {
            ui.add_space(1.0);
            add_body(ui);
        });
    });
}

fn draw_step_spotify(ui: &mut Ui, state: &mut UiState, accent: Color32, reqs: &mut Vec<UiRequest>) {
    step_card(ui, |ui| {
        widgets::row_centered(ui, 28.0, |ui| {
            ui.label(fonts::rich_semibold(
                "Step 1 · Connect your Spotify Developer App",
                17.0,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if state.app.auth.connected {
                    theme::status_pill(ui, "Connected", accent);
                } else if state.app.auth.authorization_pending {
                    theme::status_pill(ui, "Waiting for Browser…", AMBER);
                } else {
                    theme::status_pill(ui, "Required", AMBER);
                }
            });
        });
        ui.add_space(6.0);
        ui.label(fonts::rich_regular(
            "Requires a Spotify Premium account. You only need your app's Client ID — spitefy uses PKCE and never needs your Client secret.",
            13.0,
            theme::text_dim(),
        ));
        ui.add_space(14.0);

        // Concise numbered instructions matching the 2026 Spotify Dashboard UI
        Frame::NONE
            .fill(theme::glass(0.035))
            .stroke(Stroke::new(1.0, theme::glass(0.08)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;

                numbered_step(ui, "1", accent, |ui| {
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
                            && let Err(err) = crate::bridge::open_browser(DASHBOARD_URL)
                        {
                            state.set_error(err);
                        }
                        ui.label(fonts::rich_regular(" and click ", 13.0, theme::text_dim()));
                        ui.label(fonts::rich_semibold("Create app", 13.0, theme::text()));
                        ui.label(fonts::rich_regular(
                            " in the top-right.",
                            13.0,
                            theme::text_dim(),
                        ));
                    });
                });

                numbered_step(ui, "2", accent, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                        ui.label(fonts::rich_regular("Enter any ", 13.0, theme::text_dim()));
                        ui.label(fonts::rich_semibold("App name", 13.0, theme::text()));
                        ui.label(fonts::rich_regular(" & ", 13.0, theme::text_dim()));
                        ui.label(fonts::rich_semibold("App description", 13.0, theme::text()));
                        ui.label(fonts::rich_regular(
                            ", paste the Redirect URI below, click ",
                            13.0,
                            theme::text_dim(),
                        ));
                        ui.label(fonts::rich_semibold("Add", 13.0, theme::text()));
                        ui.label(fonts::rich_regular(
                            ", agree to the terms, and click ",
                            13.0,
                            theme::text_dim(),
                        ));
                        ui.label(fonts::rich_semibold("Save", 13.0, theme::text()));
                        ui.label(fonts::rich_regular(".", 13.0, theme::text_dim()));
                    });
                });

                numbered_step(ui, "3", accent, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                        ui.label(fonts::rich_regular("On ", 13.0, theme::text_dim()));
                        ui.label(fonts::rich_semibold(
                            "Basic Information",
                            13.0,
                            theme::text(),
                        ));
                        ui.label(fonts::rich_regular(", copy your ", 13.0, theme::text_dim()));
                        ui.label(fonts::rich_semibold("Client ID", 13.0, theme::text()));
                        ui.label(fonts::rich_regular(
                            " (leave Client secret hidden) and paste it below.",
                            13.0,
                            theme::text_dim(),
                        ));
                    });
                });
            });

        ui.add_space(14.0);

        // Redirect URI row
        let label_w = 122.0;
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_semibold(
                        "Redirect URI",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            Frame::NONE
                .fill(theme::glass(0.06))
                .stroke(Stroke::new(1.0, theme::glass(0.12)))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.label(fonts::rich_mono(
                        spite_api::REDIRECT_URI,
                        12.5,
                        theme::text(),
                    ));
                });
            if widgets::secondary_btn(ui, "Copy URI").clicked() {
                ui.ctx().copy_text(spite_api::REDIRECT_URI.to_owned());
                state
                    .set_toast("Copied Redirect URI — remember to click Add in Spotify Dashboard.");
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(label_w + 8.0);
            ui.label(fonts::rich_regular(
                "Must use 127.0.0.1 exactly (not localhost, no trailing slash).",
                11.5,
                theme::text_faint(),
            ));
        });

        ui.add_space(12.0);

        // Client ID input row with live format validation
        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_semibold("Client ID", 13.0, theme::text_dim()));
                },
            );
            widgets::text_input(
                ui,
                &mut state.setup_client_id_input,
                320.0,
                "Paste 32-character Client ID",
            );
            if widgets::secondary_btn(ui, "Open Dashboard").clicked()
                && let Err(err) = crate::bridge::open_browser(DASHBOARD_URL)
            {
                state.set_error(err);
            }
        });

        let client_id_valid = {
            let trimmed_id = state.setup_client_id_input.trim();
            let valid = spite_api::validate_client_id(trimmed_id).is_ok();
            if !trimmed_id.is_empty() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(label_w + 8.0);
                    if valid {
                        ui.label(fonts::rich_regular(
                            "Valid 32-character Client ID.",
                            12.0,
                            theme::accent_fg(accent),
                        ));
                    } else {
                        let hex_count = trimmed_id.bytes().filter(|b| b.is_ascii_hexdigit()).count();
                        let msg = if trimmed_id.contains("http") || trimmed_id.contains('/') {
                            "That looks like a URL — paste the 32-character Client ID from Basic Information."
                                .to_owned()
                        } else if hex_count != trimmed_id.len() {
                            "Client IDs only contain letters a–f and digits 0–9.".to_owned()
                        } else {
                            format!(
                                "{} / 32 characters entered — copy the full Client ID from Basic Information.",
                                trimmed_id.len()
                            )
                        };
                        ui.label(fonts::rich_regular(msg, 12.0, AMBER));
                    }
                });
            }
            valid
        };

        if let Some(ref err) = state.app.auth.error {
            ui.add_space(10.0);
            error_banner(ui, err, DANGER);
        }

        ui.add_space(16.0);

        // Action row
        widgets::row_wrapped_centered(ui, 36.0, |ui| {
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
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::primary_btn(ui, "Next: Local Audio", accent).clicked() {
                        state.setup_step = SetupStep::Soloist;
                    }
                    if widgets::secondary_btn(ui, "Skip Soloist & Launch").clicked() {
                        request_setup(state, reqs, false);
                    }
                });
            } else if state.app.auth.authorization_pending {
                if widgets::secondary_btn(ui, "Cancel Sign-In").clicked() {
                    reqs.push(UiRequest::CancelAuth);
                }
                if let Some(url) = state.app.auth.authorization_url.clone() {
                    if widgets::primary_btn(ui, "Re-open Browser", accent).clicked()
                        && let Err(err) = crate::bridge::open_browser(&url)
                    {
                        state.set_error(err);
                    }
                    if widgets::secondary_btn(ui, "Copy Sign-In Link").clicked() {
                        ui.ctx().copy_text(url);
                        state.set_toast("Copied Spotify sign-in link to clipboard.");
                    }
                }
            } else {
                let valid = client_id_valid;
                ui.add_enabled_ui(valid, |ui| {
                    if widgets::primary_btn(ui, "Sign in with Spotify", accent).clicked() {
                        reqs.push(UiRequest::StartAuth(Some(
                            state.setup_client_id_input.trim().to_owned(),
                        )));
                    }
                });
                if !valid {
                    ui.label(fonts::rich_regular(
                        "Paste your 32-character Client ID above to sign in.",
                        12.5,
                        theme::text_faint(),
                    ));
                }
            }
        });

        if state.app.auth.authorization_pending {
            ui.add_space(8.0);
            ui.label(fonts::rich_regular(
                "Finish approving access in your browser tab — spitefy will advance automatically. Closed the tab? Click Re-open Browser or Copy Sign-In Link.",
                12.0,
                theme::text_faint(),
            ));
        }
    });
}

fn draw_step_soloist(ui: &mut Ui, state: &mut UiState, accent: Color32, reqs: &mut Vec<UiRequest>) {
    let soloist_busy = matches!(
        state.app.soloist.state,
        SoloistState::Downloading | SoloistState::Updating | SoloistState::Starting
    );

    step_card(ui, |ui| {
        widgets::row_centered(ui, 28.0, |ui| {
            ui.label(fonts::rich_semibold(
                "Step 2 · Local Audio with Spotify Soloist",
                17.0,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (lbl, col) = soloist_pill(state.app.soloist.state, accent);
                theme::status_pill(ui, lbl, col);
            });
        });
        ui.add_space(6.0);
        ui.label(fonts::rich_regular(
            "Spotify Soloist lets spitefy play Spotify audio directly on this PC without keeping the official Spotify app open. Optional — skip this if you only control remote Spotify Connect speakers.",
            13.0,
            theme::text_dim(),
        ));
        ui.add_space(14.0);

        // Numbered steps matching the 2026 Dashboard Soloist flow
        Frame::NONE
            .fill(theme::glass(0.035))
            .stroke(Stroke::new(1.0, theme::glass(0.08)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;

                numbered_step(ui, "1", accent, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                        ui.label(fonts::rich_regular("Open ", 13.0, theme::text_dim()));
                        if widgets::link_label(
                            ui,
                            "Spotify Soloist API Key",
                            theme::accent_fg(accent),
                            13.0,
                        )
                        .clicked()
                            && let Err(err) = crate::bridge::open_browser(SOLOIST_KEY_URL)
                        {
                            state.set_error(err);
                        }
                        ui.label(fonts::rich_regular(
                            " (or click ",
                            13.0,
                            theme::text_dim(),
                        ));
                        ui.label(fonts::rich_semibold(
                            "Spotify Soloist API Key",
                            13.0,
                            theme::text(),
                        ));
                        ui.label(fonts::rich_regular(
                            " in the top-right of your Dashboard).",
                            13.0,
                            theme::text_dim(),
                        ));
                    });
                });

                numbered_step(ui, "2", accent, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                        ui.label(fonts::rich_regular(
                            "Generate a key if prompted, then click ",
                            13.0,
                            theme::text_dim(),
                        ));
                        ui.label(fonts::rich_semibold("Copy", 13.0, theme::text()));
                        ui.label(fonts::rich_regular(
                            " inside ",
                            13.0,
                            theme::text_dim(),
                        ));
                        ui.label(fonts::rich_semibold("Your API key", 13.0, theme::text()));
                        ui.label(fonts::rich_regular(".", 13.0, theme::text_dim()));
                    });
                });

                numbered_step(ui, "3", accent, |ui| {
                    ui.label(fonts::rich_regular(
                        "Paste your key below — spitefy automatically downloads the official Soloist binary and starts it for you.",
                        13.0,
                        theme::text_dim(),
                    ));
                });
            });

        ui.add_space(14.0);

        // API key row
        let label_w = 122.0;
        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_semibold(
                        "Soloist API Key",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input_password(
                ui,
                &mut state.soloist_key_input,
                300.0,
                if state.app.soloist.has_api_key {
                    "Key saved securely in Windows Credential Manager"
                } else {
                    "Paste your Soloist API key"
                },
            );
            if widgets::secondary_btn(ui, "Get Key").clicked()
                && let Err(err) = crate::bridge::open_browser(SOLOIST_KEY_URL)
            {
                state.set_error(err);
            }
        });

        ui.add_space(10.0);

        // Single primary Soloist action + status readout
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let has_typed_key = !state.soloist_key_input.trim().is_empty();

            ui.add_enabled_ui(!soloist_busy, |ui| {
                if has_typed_key {
                    let btn_lbl = if state.app.soloist.installed {
                        "Save Key & Start Soloist"
                    } else {
                        "Save Key & Download Soloist"
                    };
                    if widgets::primary_btn(ui, btn_lbl, accent).clicked() {
                        match spite_soloist::validate_api_key(&state.soloist_key_input) {
                            Ok(key) => {
                                reqs.push(UiRequest::SaveSoloistKey { key, enable: true });
                                state.soloist_key_input.clear();
                            }
                            Err(err) => state.set_error(err.to_string()),
                        }
                    }
                } else if state.app.soloist.has_api_key
                    && !matches!(
                        state.app.soloist.state,
                        SoloistState::Ready | SoloistState::NeedsPairing
                    )
                {
                    let btn_lbl = if state.app.soloist.installed {
                        "Start Soloist"
                    } else {
                        "Download & Start Soloist"
                    };
                    if widgets::primary_btn(ui, btn_lbl, accent).clicked() {
                        reqs.push(UiRequest::SetSoloistEnabled(true));
                    }
                }

                if state.app.soloist.has_api_key
                    && widgets::secondary_btn(ui, "Clear Key").clicked()
                {
                    reqs.push(UiRequest::ClearSoloistKey);
                }
            });

            let status_note = match state.app.soloist.state {
                SoloistState::Downloading => {
                    "Downloading official Spotify Soloist from Spotify's CDN…"
                }
                SoloistState::Updating => "Updating Spotify Soloist…",
                SoloistState::Starting => "Starting Spotify Soloist…",
                SoloistState::NeedsPairing => "Soloist is running — ready for one-time pairing!",
                SoloistState::Ready => "Soloist is installed and paired!",
                _ if state.app.soloist.installed => "Soloist binary is installed.",
                _ => "Soloist downloads automatically once you save your key.",
            };
            ui.label(fonts::rich_regular(
                status_note,
                12.5,
                if soloist_busy {
                    AMBER
                } else {
                    theme::text_faint()
                },
            ));
        });

        if !state.app.soloist.error.is_empty() {
            ui.add_space(10.0);
            error_banner(ui, &state.app.soloist.error, AMBER);
        }

        ui.add_space(16.0);

        // Footer navigation
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if widgets::secondary_btn(ui, "Back").clicked() {
                state.setup_step = SetupStep::Spotify;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ready_for_next = state.app.soloist.has_api_key
                    || matches!(
                        state.app.soloist.state,
                        SoloistState::NeedsPairing | SoloistState::Ready
                    );
                if ready_for_next {
                    if widgets::primary_btn(ui, "Next: Pair & Launch", accent).clicked() {
                        state.setup_step = SetupStep::Finish;
                    }
                } else if widgets::secondary_btn(ui, "Skip for now").clicked() {
                    state.setup_step = SetupStep::Finish;
                }
            });
        });
    });
}

fn draw_step_finish(ui: &mut Ui, state: &mut UiState, accent: Color32, reqs: &mut Vec<UiRequest>) {
    let soloist_state = state.app.soloist.state;
    let soloist_busy = matches!(
        soloist_state,
        SoloistState::Downloading | SoloistState::Updating | SoloistState::Starting
    );

    step_card(ui, |ui| {
        let heading = match soloist_state {
            SoloistState::NeedsPairing => "Step 3 · One-Time Spotify Connect Pairing",
            SoloistState::Ready => "Step 3 · Everything is Ready!",
            _ if soloist_busy => "Step 3 · Finishing Soloist Setup…",
            _ => "Step 3 · Ready to Launch",
        };
        widgets::row_centered(ui, 28.0, |ui| {
            ui.label(fonts::rich_semibold(heading, 17.0, theme::text()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (lbl, col) = if soloist_state == SoloistState::NeedsPairing {
                    ("Action Needed", AMBER)
                } else if state.app.auth.connected {
                    ("Ready", accent)
                } else {
                    ("Sign-In Needed", AMBER)
                };
                theme::status_pill(ui, lbl, col);
            });
        });
        ui.add_space(12.0);

        // One-time pairing callout when Soloist needs its Spotify Connect handshake
        if soloist_state == SoloistState::NeedsPairing {
            Frame::NONE
                .fill(theme::with_alpha(AMBER, 0.08))
                .stroke(Stroke::new(1.0, theme::with_alpha(AMBER, 0.35)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.label(fonts::rich_semibold(
                        "Pair once from your official Spotify app (takes 5 seconds):",
                        14.0,
                        theme::text(),
                    ));

                    numbered_step(ui, "1", AMBER, |ui| {
                        ui.label(fonts::rich_regular(
                            "Open the official Spotify app on your phone or this PC (must be on the same Wi-Fi / local network).",
                            13.0,
                            theme::text_dim(),
                        ));
                    });
                    numbered_step(ui, "2", AMBER, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                            ui.label(fonts::rich_regular(
                                "Click the ",
                                13.0,
                                theme::text_dim(),
                            ));
                            ui.label(fonts::rich_semibold("Connect", 13.0, theme::text()));
                            ui.label(fonts::rich_regular(
                                " (speaker / device) icon in Spotify.",
                                13.0,
                                theme::text_dim(),
                            ));
                        });
                    });
                    numbered_step(ui, "3", AMBER, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                            ui.label(fonts::rich_regular("Select ", 13.0, theme::text_dim()));
                            ui.label(fonts::rich_semibold(
                                format!("\"{}\"", state.app.soloist.device_name),
                                13.0,
                                theme::text(),
                            ));
                            ui.label(fonts::rich_regular(
                                " in the device list. After pairing once, you can close the official Spotify app.",
                                13.0,
                                theme::text_dim(),
                            ));
                        });
                    });

                    ui.add_space(4.0);
                    widgets::row_wrapped_centered(ui, 30.0, |ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                        ui.label(fonts::rich_regular(
                            "Waiting for handshake… this updates automatically.",
                            12.0,
                            AMBER,
                        ));
                        if widgets::secondary_btn(ui, "Restart Soloist").clicked() {
                            reqs.push(UiRequest::RestartSoloist);
                        }
                        if widgets::secondary_btn(ui, "Reset Pairing").clicked() {
                            reqs.push(UiRequest::ResetSoloistSession);
                        }
                    });
                });
            ui.add_space(14.0);
        }

        // Compact readiness checklist
        Frame::NONE
            .fill(theme::glass(0.035))
            .stroke(Stroke::new(1.0, theme::glass(0.08)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;

                let who = state
                    .app
                    .auth
                    .display_name
                    .as_deref()
                    .or(state.app.auth.user_id.as_deref())
                    .unwrap_or("Unknown");
                summary_row(
                    ui,
                    "Spotify Web API",
                    if state.app.auth.connected {
                        format!("Connected as {who}")
                    } else {
                        "Not signed in yet — go back to Step 1".to_owned()
                    },
                    if state.app.auth.connected { accent } else { AMBER },
                    state.app.auth.connected,
                );

                let (soloist_desc, soloist_col, soloist_ok) = match soloist_state {
                    SoloistState::Ready => (
                        format!(
                            "Ready on \"{}\" ({})",
                            state.app.soloist.device_name, state.app.soloist.version
                        ),
                        accent,
                        true,
                    ),
                    SoloistState::NeedsPairing => (
                        format!(
                            "Waiting for one-time Spotify Connect pairing with \"{}\"",
                            state.app.soloist.device_name
                        ),
                        AMBER,
                        false,
                    ),
                    SoloistState::Downloading => (
                        "Downloading official Spotify Soloist…".to_owned(),
                        AMBER,
                        false,
                    ),
                    SoloistState::Updating => ("Updating Spotify Soloist…".to_owned(), AMBER, false),
                    SoloistState::Starting => ("Starting Spotify Soloist…".to_owned(), AMBER, false),
                    SoloistState::Error => (
                        if state.app.soloist.error.is_empty() {
                            "Error starting Soloist — review in Step 2".to_owned()
                        } else {
                            state.app.soloist.error.clone()
                        },
                        DANGER,
                        false,
                    ),
                    _ => (
                        "Skipped — you can control remote Spotify Connect devices or enable Soloist later in Settings."
                            .to_owned(),
                        theme::text_faint(),
                        false,
                    ),
                };
                summary_row(
                    ui,
                    "Spotify Soloist",
                    soloist_desc,
                    soloist_col,
                    soloist_ok,
                );
            });

        ui.add_space(16.0);

        // Navigation & launch CTA
        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if widgets::secondary_btn(ui, "Back").clicked() {
                state.setup_step = SetupStep::Soloist;
            }
            if !state.app.auth.connected && widgets::secondary_btn(ui, "Go to Step 1").clicked() {
                state.setup_step = SetupStep::Spotify;
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let can_launch = state.app.auth.connected;
                let launch_lbl = if soloist_state == SoloistState::NeedsPairing {
                    "Launch spitefy anyway"
                } else {
                    "Launch spitefy"
                };
                ui.add_enabled_ui(can_launch, |ui| {
                    if widgets::primary_btn(ui, launch_lbl, accent).clicked() {
                        request_setup(state, reqs, false);
                    }
                });
            });
        });
    });
}

fn summary_row(ui: &mut Ui, label: &str, detail: String, color: Color32, checked: bool) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), egui::Sense::hover());
        if checked {
            ui.painter().circle_filled(rect.center(), 9.0, color);
            let fg = theme::on_fill(color);
            let g = ui.painter().layout_no_wrap(
                fonts::icon::CHECK.to_string(),
                fonts::icon_font(11.0),
                fg,
            );
            ui.painter().galley(rect.center() - g.size() * 0.5, g, fg);
        } else {
            ui.painter()
                .circle_filled(rect.center(), 5.0, theme::with_alpha(color, 0.85));
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(fonts::rich_semibold(label, 13.5, theme::text()));
            ui.label(fonts::rich_regular(detail, 12.5, theme::text_dim()));
        });
    });
}

fn error_banner(ui: &mut Ui, text: &str, color: Color32) {
    Frame::NONE
        .fill(theme::with_alpha(color, 0.10))
        .stroke(Stroke::new(1.0, theme::with_alpha(color, 0.35)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.label(fonts::rich_regular(text, 12.5, color));
        });
}

fn soloist_pill(state: SoloistState, accent: Color32) -> (&'static str, Color32) {
    match state {
        SoloistState::Ready => ("Ready", accent),
        SoloistState::NeedsPairing => ("Pair in Spotify", AMBER),
        SoloistState::Downloading => ("Downloading…", AMBER),
        SoloistState::Updating => ("Updating…", AMBER),
        SoloistState::Starting => ("Starting…", AMBER),
        SoloistState::Error => ("Error", DANGER),
        SoloistState::SetupRequired | SoloistState::Off => ("Optional", theme::text_faint()),
    }
}

fn request_setup(state: &mut UiState, reqs: &mut Vec<UiRequest>, offline: bool) {
    if state.setup_saving {
        return;
    }
    state.setup_saving = true;
    reqs.push(UiRequest::CompleteSetup { offline });
}

pub(super) fn finish_setup(
    state: &mut UiState,
    reqs: &mut Vec<UiRequest>,
    offline: bool,
    result: Result<(), String>,
) {
    state.setup_saving = false;
    if let Err(err) = result {
        state.set_error(err);
        return;
    }
    state.app.settings.setup_completed = true;
    if state.route != Route::Setup {
        return;
    }
    if offline {
        state.library_tab = crate::state::LibraryTab::LocalFiles;
        state.local_scan_loading = true;
        state.navigate(Route::Library);
        reqs.push(UiRequest::ScanLocalFiles);
    } else {
        state.navigate(Route::Home);
        if !state.loading_home && !state.home_loaded {
            state.loading_home = true;
            reqs.push(UiRequest::LoadHome(state.top_tracks_range));
        }
    }
    state.back_stack.clear();
    state.set_toast("Setup complete.");
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Event, Pos2, RawInput, Rect};
    use spite_core::AppState;

    // Render the real controls and click their painted labels. Requests stop
    // here, so these tests never open a browser or write to a credential store.
    struct Wizard {
        ctx: Context,
        state: UiState,
        reqs: Vec<UiRequest>,
        width: f32,
    }

    impl Wizard {
        fn new(app: AppState) -> Self {
            let ctx = Context::default();
            fonts::install(&ctx);
            Self {
                ctx,
                state: UiState::new(app, None),
                reqs: Vec::new(),
                width: 760.0,
            }
        }

        fn render(&mut self, events: Vec<Event>) -> egui::FullOutput {
            let mut frame = self.ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(self.width, 1600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    draw(
                        ui,
                        &mut self.state,
                        Path::new("."),
                        Color32::GREEN,
                        &mut self.reqs,
                    )
                },
            );
            frame.textures_delta.clear();
            frame
        }

        fn click(&mut self, label: &str) {
            self.render(vec![]);
            let frame = self.render(vec![]);
            let rect = frame
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(Rect::from_min_size(t.pos, t.galley.size()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Wizard did not render {label}"));
            assert!(
                rect.left() >= 0.0 && rect.right() <= self.width,
                "{label} outside wizard: {rect:?}"
            );
            let pos = rect.center();
            for pressed in [true, false] {
                self.render(vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
        }
    }

    #[test]
    fn offline_setup_waits_for_save_and_retries_on_failure() {
        let mut ui = Wizard::new(AppState::default());
        ui.click("Use Offline (Local Files only)");
        assert!(matches!(
            ui.reqs.as_slice(),
            [UiRequest::CompleteSetup { offline: true }]
        ));
        assert!(!ui.state.app.settings.setup_completed);
        assert_eq!(ui.state.route, Route::Setup);
        ui.reqs.clear();
        ui.click("Use Offline (Local Files only)");
        assert!(ui.reqs.is_empty());
        finish_setup(&mut ui.state, &mut ui.reqs, true, Err("disk full".into()));
        assert_eq!(ui.state.route, Route::Setup);
        assert!(!ui.state.setup_saving);
        assert!(ui.state.toast.as_ref().unwrap().0);
        ui.click("Use Offline (Local Files only)");
        assert!(matches!(
            ui.reqs.pop(),
            Some(UiRequest::CompleteSetup { offline: true })
        ));
        finish_setup(&mut ui.state, &mut ui.reqs, true, Ok(()));
        assert_eq!(ui.state.route, Route::Library);
        assert_eq!(ui.state.library_tab, crate::state::LibraryTab::LocalFiles);
        assert!(ui.state.back_stack.is_empty());
        assert!(matches!(ui.reqs.as_slice(), [UiRequest::ScanLocalFiles]));
    }

    #[test]
    fn edited_client_id_must_be_valid_even_with_a_saved_id() {
        let mut app = AppState::default();
        app.auth.client_id = "a".repeat(32);
        let mut ui = Wizard::new(app);
        ui.width = 1184.0;
        assert_eq!(ui.state.setup_client_id_input.len(), 32);
        ui.state.setup_client_id_input = "invalid".into();
        ui.click("Sign in with Spotify");
        assert!(ui.reqs.is_empty());
        ui.state.setup_client_id_input = format!(" {} ", "b".repeat(32));
        ui.click("Sign in with Spotify");
        assert!(matches!(ui.reqs.pop(),Some(UiRequest::StartAuth(Some(id))) if id.len()==32));
        ui.state.app.auth.authorization_pending = true;
        ui.click("Cancel Sign-In");
        assert!(matches!(ui.reqs.pop(), Some(UiRequest::CancelAuth)));
    }

    #[test]
    fn soloist_validation_pairing_and_connected_launch() {
        let mut app = AppState::default();
        app.auth.connected = true;
        app.settings.soloist_enabled = false;
        let mut ui = Wizard::new(app);
        ui.state.soloist_key_input = "short".into();
        ui.click("Save Key & Download Soloist");
        assert!(ui.reqs.is_empty());
        assert!(ui.state.toast.as_ref().unwrap().0);
        ui.state.soloist_key_input = "x".repeat(24);
        let frame = ui.render(vec![]);
        assert!(!frame.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().contains(&ui.state.soloist_key_input))));
        ui.click("Save Key & Download Soloist");
        assert!(matches!(
            ui.reqs.as_slice(),
            [UiRequest::SaveSoloistKey { enable: true, .. }]
        ));
        assert!(ui.state.soloist_key_input.is_empty());
        ui.reqs.clear();
        ui.state.app.soloist.state = SoloistState::NeedsPairing;
        ui.click("Next: Pair & Launch");
        assert_eq!(ui.state.setup_step, SetupStep::Finish);
        ui.click("Launch spitefy anyway");
        assert!(matches!(
            ui.reqs.pop(),
            Some(UiRequest::CompleteSetup { offline: false })
        ));
        finish_setup(&mut ui.state, &mut ui.reqs, false, Ok(()));
        assert_eq!(ui.state.route, Route::Home);
        assert!(matches!(ui.reqs.as_slice(), [UiRequest::LoadHome(_)]));
    }
}
