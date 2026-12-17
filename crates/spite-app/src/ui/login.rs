use egui::{Align, Color32, CornerRadius, Layout, Ui, vec2};
use spite_visuals::theme::ThemeTokens;

use super::controls;
use super::fonts;
use super::state::{AppData, UiAction, card_frame};

pub fn draw(ui: &mut Ui, data: &AppData, tokens: &ThemeTokens, actions: &mut Vec<UiAction>) {
    ui.centered_and_justified(|ui| {
        ui.allocate_ui_with_layout(
            vec2(400.0, 270.0),
            Layout::top_down(Align::Center),
            |ui| {
                card_frame(tokens)
                    .inner_margin(egui::Margin::same(28))
                    .corner_radius(CornerRadius::same(14))
                    .show(ui, |ui| {
                        ui.set_width(344.0);
                        ui.vertical_centered(|ui| {
                            controls::brand_wordmark(ui, tokens, 24.0);
                            ui.add_space(8.0);
                            ui.label(fonts::rich_regular(
                                "Native Spotify desktop player for Windows",
                                13.5,
                                tokens.text_muted,
                            ));
                            ui.add_space(24.0);

                            match data.playback.auth_state.as_str() {
                                "authenticating" => {
                                    ui.spinner();
                                    ui.add_space(12.0);
                                    if data.playback.auth_url.is_empty() {
                                        ui.label(fonts::rich_regular(
                                            "Connecting to Spotify",
                                            13.0,
                                            tokens.text,
                                        ));
                                    } else {
                                        ui.label(fonts::rich_regular(
                                            "Finish signing in via your browser",
                                            13.0,
                                            tokens.text,
                                        ));
                                        ui.add_space(12.0);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                                            if controls::primary_btn(
                                                ui,
                                                None,
                                                "Open browser",
                                                tokens,
                                            )
                                            .clicked()
                                            {
                                                let _ = open::that(&data.playback.auth_url);
                                            }
                                            if controls::secondary_btn(
                                                ui,
                                                None,
                                                "Copy link",
                                                tokens,
                                            )
                                            .clicked()
                                            {
                                                ui.ctx().copy_text(data.playback.auth_url.clone());
                                                actions.push(UiAction::Notify {
                                                    message: "Copied login link".to_owned(),
                                                    is_error: false,
                                                });
                                            }
                                            if controls::secondary_btn(
                                                ui,
                                                None,
                                                "Cancel",
                                                tokens,
                                            )
                                            .clicked()
                                            {
                                                actions.push(UiAction::CancelLogin);
                                            }
                                        });
                                    }
                                }
                                _ => {
                                    if !data.playback.error.is_empty() {
                                        egui::Frame::NONE
                                            .fill(Color32::from_rgba_unmultiplied(
                                                tokens.danger.r(),
                                                tokens.danger.g(),
                                                tokens.danger.b(),
                                                26,
                                            ))
                                            .corner_radius(CornerRadius::same(8))
                                            .inner_margin(egui::Margin::same(10))
                                            .show(ui, |ui| {
                                                ui.label(fonts::rich_regular(
                                                    &data.playback.error,
                                                    12.5,
                                                    tokens.danger,
                                                ));
                                            });
                                        ui.add_space(12.0);
                                    }

                                    if controls::primary_btn(
                                        ui,
                                        None,
                                        "Sign in with Spotify",
                                        tokens,
                                    )
                                    .clicked()
                                    {
                                        actions.push(UiAction::Login);
                                    }
                                    ui.add_space(14.0);
                                    ui.label(fonts::rich_mono(
                                        "Spotify Premium · 127.0.0.1:5588",
                                        11.5,
                                        tokens.text_faint,
                                    ));
                                }
                            }
                        });
                    });
            },
        );
    });
}
