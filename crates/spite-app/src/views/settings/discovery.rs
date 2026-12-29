use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, Stroke, Ui, vec2};
use spite_discovery::{DiscoveryPopularity, RecencyWindow};

use crate::bridge::UiRequest;
use crate::fonts;
use crate::state::UiState;
use crate::theme;
use crate::views::widgets;

use super::section_card;

pub(super) fn draw_discovery(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    if !state.blocklist_loaded {
        state.blocklist_loaded = true;
        reqs.push(UiRequest::LoadBlocklist);
    }

    // 1. Seamless Autoplay & Discovery Tuning
    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "Seamless Autoplay & Discovery Tuning",
            16.5,
            theme::text(),
        ));
        ui.add_space(10.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut enabled = state.app.settings.autoplay_enabled;
            if widgets::toggle_switch(ui, &mut enabled, accent).changed() {
                state.app.settings.autoplay_enabled = enabled;
                reqs.push(UiRequest::SetAutoplayEnabled(enabled));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Continue playing similar music when queue ends",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Automatically queues hybrid ListenBrainz + Last.fm matches near track completion (pauses automatically for 'After current track' sleep timer).",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut notify = state.app.settings.release_radar_notifications;
            if widgets::toggle_switch(ui, &mut notify, accent).changed() {
                state.app.settings.release_radar_notifications = notify;
                reqs.push(UiRequest::SetReleaseRadarNotifications(notify));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Windows notifications for fresh Release Radar drops",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Shows a Windows tray notification when new releases from your followed artists are discovered.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Default Discovery Popularity:",
                13.0,
                theme::text_dim(),
            ));
            let current = DiscoveryPopularity::from_key(&state.app.settings.discovery_popularity);
            for pop in DiscoveryPopularity::ALL {
                if widgets::chip(ui, pop.label(), current == pop, accent).clicked() {
                    state.app.settings.discovery_popularity = pop.key().to_owned();
                    state.radio_popularity = pop;
                    reqs.push(UiRequest::SetDiscoveryPopularity(pop));
                }
            }
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular(
                "Taste Recency Window:",
                13.0,
                theme::text_dim(),
            ));
            let cur_win = RecencyWindow::from_key(&state.app.settings.discovery_recency_window);
            for win in RecencyWindow::ALL {
                if widgets::chip(ui, win.label(), cur_win == win, accent).clicked() {
                    state.app.settings.discovery_recency_window = win.key().to_owned();
                    reqs.push(UiRequest::SetDiscoveryRecencyWindow(win));
                }
            }
        });
        ui.add_space(12.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut rb = state.app.settings.reccobeats_enabled;
            if widgets::toggle_switch(ui, &mut rb, accent).changed() {
                state.app.settings.reccobeats_enabled = rb;
                reqs.push(UiRequest::SetReccoBeatsEnabled(rb));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Enable ReccoBeats discovery & audio features",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Uses ReccoBeats public API for multi-seed Autoplay recommendations and BPM/key/energy telemetry (falls back to ListenBrainz + Last.fm).",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
    });

    ui.add_space(16.0);

    // 2. ListenBrainz & Last.fm Feeds
    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "ListenBrainz & Last.fm Feeds",
            16.5,
            theme::text(),
        ));
        ui.add_space(10.0);

        let label_w = 185.0;
        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "ListenBrainz Username:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input(
                ui,
                &mut state.lb_user_input,
                240.0,
                "e.g. your_lb_handle",
            );
            if widgets::secondary_btn(ui, "Save").clicked() {
                reqs.push(UiRequest::SaveListenBrainzUser(state.lb_user_input.clone()));
            }
        });
        ui.add_space(10.0);

        let has_key = !state.app.settings.lastfm_api_key.trim().is_empty();
        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "Last.fm API Key (optional):",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input_password(
                ui,
                &mut state.lastfm_key_input,
                240.0,
                if has_key {
                    "Key saved locally (enter new key to replace)"
                } else {
                    "Optional free Last.fm API key"
                },
            );
            if widgets::secondary_btn(ui, "Save Key").clicked()
                && !state.lastfm_key_input.trim().is_empty()
            {
                let key = state.lastfm_key_input.trim().to_owned();
                state.app.settings.lastfm_api_key = key.clone();
                // The scrobbling form below saves this field too and must not restore the old key.
                state.lastfm_api_key_input = key.clone();
                state.lastfm_key_input.clear();
                reqs.push(UiRequest::SaveLastFmApiKey(key));
            }
            if has_key && widgets::secondary_btn(ui, "Clear Key").clicked() {
                state.app.settings.lastfm_api_key.clear();
                state.lastfm_api_key_input.clear();
                state.lastfm_key_input.clear();
                reqs.push(UiRequest::SaveLastFmApiKey(String::new()));
            }
            if has_key {
                theme::status_pill(ui, "Key saved", accent);
            }
        });
    });

    ui.add_space(16.0);

    // 3. Discovery Blocklist
    section_card(ui, |ui| {
        widgets::row_centered(ui, 32.0, |ui| {
            ui.label(fonts::rich_semibold(
                "Discovery Blocklist (\"Don't Recommend\")",
                16.5,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !state.blocklist_entries.is_empty()
                    && widgets::secondary_btn(ui, "Clear All").clicked()
                {
                    state.blocklist_entries.clear();
                    reqs.push(UiRequest::ClearBlocklist);
                }
            });
        });
        ui.add_space(8.0);

        if state.blocklist_entries.is_empty() {
            ui.label(fonts::rich_regular(
                "No blocked tracks or artists. Use the 3-dot menu on any track or artist to hide them from Autoplay and Radio.",
                13.0,
                theme::text_dim(),
            ));
        } else {
            let entries = state.blocklist_entries.clone();
            for entry in &entries {
                Frame::NONE
                    .fill(theme::glass(0.04))
                    .stroke(Stroke::new(1.0, theme::glass(0.07)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        widgets::row_centered(ui, 30.0, |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let kind_label = if entry.kind == "artist" {
                                "Artist"
                            } else {
                                "Track"
                            };
                            theme::status_pill(ui, kind_label, theme::text_dim());
                            let name = if entry.display_name.trim().is_empty() {
                                &entry.target_key
                            } else {
                                &entry.display_name
                            };
                            ui.label(fonts::rich_semibold(name, 13.5, theme::text()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::secondary_btn(ui, "Remove").clicked() {
                                    reqs.push(UiRequest::UnblockEntry {
                                        kind: entry.kind.clone(),
                                        target_key: entry.target_key.clone(),
                                    });
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }
        }
    });
}
