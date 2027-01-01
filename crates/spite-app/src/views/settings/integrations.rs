use std::path::Path;

use egui::{Align, Color32, Layout, Ui, vec2};

use crate::bridge::UiRequest;
use crate::fonts;
use crate::state::UiState;
use crate::theme;
use crate::views::widgets;

use super::section_card;

pub(super) fn draw_integrations(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let amber = Color32::from_rgb(240, 185, 65);
    let label_w = 185.0;

    draw_discord_card(ui, state, accent, amber, label_w, reqs);
    ui.add_space(16.0);
    draw_listenbrainz_card(ui, state, accent, amber, label_w, reqs);
    ui.add_space(16.0);
    draw_lastfm_card(ui, state, accent, amber, label_w, reqs);
}

fn draw_discord_card(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    amber: Color32,
    label_w: f32,
    reqs: &mut Vec<UiRequest>,
) {
    use spite_core::DiscordRpcStatus;

    section_card(ui, |ui| {
        widgets::row_centered(ui, 28.0, |ui| {
            ui.label(fonts::rich_semibold(
                "Discord Rich Presence",
                16.5,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (pill_label, pill_col) = match state.app.discord {
                    DiscordRpcStatus::Connected => ("Connected", accent),
                    DiscordRpcStatus::Connecting => ("Connecting…", amber),
                    DiscordRpcStatus::NotRunning => ("Waiting for Discord", amber),
                    DiscordRpcStatus::Disabled => ("Disabled", theme::text_faint()),
                };
                theme::status_pill(ui, pill_label, pill_col);
            });
        });
        ui.add_space(10.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut enabled = state.app.settings.discord_rpc_enabled;
            if widgets::toggle_switch(ui, &mut enabled, accent).changed() {
                state.app.settings.discord_rpc_enabled = enabled;
                reqs.push(UiRequest::SetDiscordRpc {
                    enabled,
                    client_id: state.discord_client_id_input.clone(),
                });
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Broadcast current track to local Discord IPC",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Updates activity directly over the local Discord desktop named pipe without spawning any external process.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "Discord Application ID:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input(
                ui,
                &mut state.discord_client_id_input,
                270.0,
                "Optional 17–22 digit App ID",
            );
            if widgets::secondary_btn(ui, "Save ID").clicked() {
                reqs.push(UiRequest::SetDiscordRpc {
                    enabled: state.app.settings.discord_rpc_enabled,
                    client_id: state.discord_client_id_input.clone(),
                });
            }
        });
    });
}

fn draw_listenbrainz_card(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    amber: Color32,
    label_w: f32,
    reqs: &mut Vec<UiRequest>,
) {
    section_card(ui, |ui| {
        let sc = &state.app.scrobble;
        widgets::row_centered(ui, 28.0, |ui| {
            ui.label(fonts::rich_semibold(
                "ListenBrainz Scrobbling",
                16.5,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (lbl, col) = if sc.listenbrainz_enabled && sc.listenbrainz_configured {
                    ("Active", accent)
                } else if sc.listenbrainz_configured {
                    ("Token Saved", theme::text_dim())
                } else if sc.listenbrainz_enabled {
                    ("Token Needed", amber)
                } else {
                    ("Disabled", theme::text_faint())
                };
                theme::status_pill(ui, lbl, col);
            });
        });
        ui.add_space(10.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut enabled = state.app.settings.scrobble_listenbrainz;
            if widgets::toggle_switch(ui, &mut enabled, accent).changed() {
                state.app.settings.scrobble_listenbrainz = enabled;
                reqs.push(UiRequest::SetListenBrainzScrobble(enabled));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Submit listens to ListenBrainz",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Sends 'playing_now' and completed scrobbles (>= 50% or 4 min played) to api.listenbrainz.org; retries offline failures automatically.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "ListenBrainz User Token:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input_password(
                ui,
                &mut state.lb_token_input,
                270.0,
                if sc.listenbrainz_configured {
                    "Saved in keyring (enter to replace)"
                } else {
                    "Paste ListenBrainz user token"
                },
            );
            if widgets::secondary_btn(ui, "Save Token").clicked()
                && !state.lb_token_input.trim().is_empty()
            {
                let tok = state.lb_token_input.trim().to_owned();
                state.lb_token_input.clear();
                reqs.push(UiRequest::SaveListenBrainzToken(tok));
            }
            if sc.listenbrainz_configured && widgets::secondary_btn(ui, "Clear").clicked() {
                state.lb_token_input.clear();
                reqs.push(UiRequest::ClearListenBrainzToken);
            }
        });
    });
}

fn draw_lastfm_card(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    amber: Color32,
    label_w: f32,
    reqs: &mut Vec<UiRequest>,
) {
    section_card(ui, |ui| {
        let sc = &state.app.scrobble;
        let auth_pending = state.lastfm_auth_pending || sc.lastfm_auth_pending;
        widgets::row_centered(ui, 28.0, |ui| {
            ui.label(fonts::rich_semibold(
                "Last.fm Scrobbling",
                16.5,
                theme::text(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if sc.lastfm_connected {
                    let who = sc.lastfm_username.as_deref().unwrap_or("Connected");
                    theme::status_pill(ui, &format!("Signed in: {who}"), accent);
                } else if auth_pending {
                    theme::status_pill(ui, "Awaiting Approval", amber);
                } else if sc.lastfm_enabled {
                    theme::status_pill(ui, "Auth Required", amber);
                } else {
                    theme::status_pill(ui, "Disconnected", theme::text_faint());
                }
            });
        });
        ui.add_space(10.0);

        widgets::row_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut enabled = state.app.settings.scrobble_lastfm;
            if widgets::toggle_switch(ui, &mut enabled, accent).changed() {
                state.app.settings.scrobble_lastfm = enabled;
                reqs.push(UiRequest::SetLastFmScrobble(enabled));
            }
            ui.vertical(|ui| {
                ui.label(fonts::rich_semibold(
                    "Submit listens to Last.fm",
                    14.0,
                    theme::text(),
                ));
                ui.label(fonts::rich_regular(
                    "Uses signed Last.fm Web Services v2.0 calls; API secret & session key are stored in the OS credential store.",
                    12.0,
                    theme::text_faint(),
                ));
            });
        });
        ui.add_space(12.0);

        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "Last.fm API Key:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input(
                ui,
                &mut state.lastfm_api_key_input,
                250.0,
                "32-character Last.fm API key",
            );
        });
        ui.add_space(8.0);

        widgets::row_wrapped_centered(ui, 36.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.allocate_ui_with_layout(
                vec2(label_w, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular(
                        "Last.fm Shared Secret:",
                        13.0,
                        theme::text_dim(),
                    ));
                },
            );
            widgets::text_input_password(
                ui,
                &mut state.lastfm_api_secret_input,
                270.0,
                if sc.lastfm_has_api_secret {
                    "Saved in keyring (enter to replace)"
                } else {
                    "Last.fm API shared secret"
                },
            );
            if widgets::secondary_btn(ui, "Save Credentials").clicked() {
                let api_key = state.lastfm_api_key_input.trim().to_owned();
                let api_secret = state.lastfm_api_secret_input.trim().to_owned();
                state.app.settings.lastfm_api_key = api_key.clone();
                state.lastfm_api_secret_input.clear();
                reqs.push(UiRequest::SaveLastFmCredentials {
                    api_key,
                    api_secret,
                });
            }
        });
        ui.add_space(12.0);

        let mut lfm_err: Option<String> = None;
        let mut lfm_toast: Option<&'static str> = None;
        let mut cancel_lfm = false;
        let mut disconnect_lfm = false;
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if !sc.lastfm_connected {
                if auth_pending {
                    if widgets::primary_btn(ui, "Complete Authorization", accent).clicked() {
                        reqs.push(UiRequest::CompleteLastFmAuth);
                    }
                    if let Some(url) = sc.lastfm_auth_url.clone() {
                        if widgets::secondary_btn(ui, "Re-open Browser").clicked()
                            && let Err(err) = crate::bridge::open_browser(&url)
                        {
                            lfm_err = Some(err);
                        }
                        if widgets::secondary_btn(ui, "Copy Link").clicked() {
                            ui.ctx().copy_text(url);
                            lfm_toast = Some("Copied Last.fm authorization link to clipboard.");
                        }
                    }
                    if widgets::secondary_btn(ui, "Cancel").clicked() {
                        cancel_lfm = true;
                        reqs.push(UiRequest::CancelLastFmAuth);
                    }
                } else if widgets::primary_btn(ui, "Authorize in Browser", accent).clicked() {
                    reqs.push(UiRequest::StartLastFmAuth);
                }
            } else if widgets::secondary_btn(ui, "Disconnect Last.fm").clicked() {
                disconnect_lfm = true;
                reqs.push(UiRequest::DisconnectLastFm);
            }
        });

        ui.add_space(12.0);
        let last_track = sc
            .last_scrobbled_track
            .as_deref()
            .unwrap_or("None this session");
        ui.label(fonts::rich_regular(
            format!(
                "Session status — Scrobbled: {} · Pending retries: {} · Last track: {}",
                sc.total_scrobbled, sc.pending_retries, last_track
            ),
            12.5,
            theme::text_dim(),
        ));
        if let Some(ref err) = sc.last_error {
            ui.add_space(4.0);
            ui.label(fonts::rich_regular(
                format!("Last scrobble notice: {err}"),
                12.0,
                Color32::from_rgb(235, 110, 110),
            ));
        }
        if cancel_lfm || disconnect_lfm {
            state.lastfm_auth_pending = false;
        }
        if let Some(err) = lfm_err {
            state.set_error(err);
        } else if let Some(msg) = lfm_toast {
            state.set_toast(msg);
        }
    });
}

pub(super) fn draw_data(
    ui: &mut Ui,
    state: &mut UiState,
    themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "About & Software Updates",
            16.5,
            theme::text(),
        ));
        ui.add_space(6.0);
        ui.label(fonts::rich_regular(
            format!(
                "Installed version: v{} (Windows x64)",
                env!("CARGO_PKG_VERSION")
            ),
            13.0,
            theme::text_dim(),
        ));
        ui.add_space(10.0);

        let mut auto_check = state.app.settings.auto_check_updates;
        if ui
            .checkbox(
                &mut auto_check,
                fonts::rich_regular(
                    "Automatically check GitHub Releases for updates once per day",
                    13.0,
                    theme::text(),
                ),
            )
            .changed()
        {
            state.app.settings.auto_check_updates = auto_check;
            reqs.push(UiRequest::SetAutoCheckUpdates(auto_check));
        }
        ui.add_space(10.0);

        let checking = matches!(state.update_state, spite_core::UpdateState::Checking);
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if widgets::secondary_btn(
                ui,
                if checking {
                    "Checking…"
                } else {
                    "Check for Updates"
                },
            )
            .clicked()
                && !checking
            {
                reqs.push(UiRequest::CheckForUpdates { force: true });
            }

            if let spite_core::UpdateState::Available(ref rel) = state.update_state.clone() {
                let btn_label = format!("Update & Restart ({})", rel.tag);
                if widgets::primary_btn(ui, &btn_label, accent).clicked() {
                    reqs.push(UiRequest::DownloadAndApplyUpdate(rel.clone()));
                }
                if widgets::secondary_btn(ui, "Release Page").clicked() {
                    reqs.push(UiRequest::OpenExternalUrl(rel.html_url.clone()));
                }
            }
        });

        match &state.update_state {
            spite_core::UpdateState::UpToDate { .. } => {
                ui.add_space(8.0);
                ui.label(fonts::rich_regular(
                    "You're running the latest release.",
                    12.5,
                    theme::text_dim(),
                ));
            }
            spite_core::UpdateState::Available(rel) => {
                ui.add_space(8.0);
                ui.label(fonts::rich_semibold(
                    format!("New release available: {}", rel.tag),
                    13.0,
                    accent,
                ));
                if !rel.body_markdown.trim().is_empty() {
                    ui.add_space(4.0);
                    let preview: String = rel.body_markdown.chars().take(480).collect();
                    ui.label(fonts::rich_regular(preview, 12.0, theme::text_dim()));
                }
            }
            spite_core::UpdateState::Downloading {
                tag,
                received,
                total,
            } => {
                ui.add_space(8.0);
                let label = match total {
                    Some(t) if *t > 0 => format!(
                        "Downloading {tag}… {:.1} / {:.1} MB",
                        *received as f64 / 1_048_576.0,
                        *t as f64 / 1_048_576.0
                    ),
                    _ => format!("Downloading {tag}…"),
                };
                ui.label(fonts::rich_regular(label, 12.5, accent));
            }
            spite_core::UpdateState::Verifying { tag } => {
                ui.add_space(8.0);
                ui.label(fonts::rich_regular(
                    format!("Verifying SHA-256 checksum for {tag}…"),
                    12.5,
                    accent,
                ));
            }
            spite_core::UpdateState::ReadyToRestart { tag, .. } => {
                ui.add_space(8.0);
                ui.label(fonts::rich_semibold(
                    format!("Update {tag} installed — restarting…"),
                    12.5,
                    accent,
                ));
            }
            spite_core::UpdateState::Error(err) => {
                ui.add_space(8.0);
                ui.label(fonts::rich_regular(
                    format!("Update notice: {err}"),
                    12.0,
                    Color32::from_rgb(235, 110, 110),
                ));
            }
            spite_core::UpdateState::Idle | spite_core::UpdateState::Checking => {}
        }
    });
    ui.add_space(16.0);

    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold(
            "Local Storage & Diagnostics",
            16.5,
            theme::text(),
        ));
        ui.add_space(10.0);
        if !state.storage_usage_loaded {
            state.storage_usage_loaded = true;
            reqs.push(UiRequest::LoadStorageUsage);
        }
        let s = &state.app.store_stats;
        ui.label(fonts::rich_regular(
            format!(
                "SQLite Cache Stats — API Cache: {} · Playlist Snapshots: {} · Play History: {} · Artist Releases: {} · URI Map: {} · Blocklist: {}",
                s.api_cache_rows,
                s.playlist_snapshots,
                s.play_history_rows,
                s.artist_releases_rows,
                s.discovery_mappings,
                s.blocklist_entries
            ),
            13.0,
            theme::text_dim(),
        ));
        if let Some(u) = state.storage_usage {
            let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
            ui.add_space(6.0);
            ui.label(fonts::rich_regular(
                format!(
                    "Disk Usage — Total: {:.1} MB (SQLite DB: {:.1} MB · Cover Cache: {:.1} MB · Soloist Cache: {:.1} MB · Logs: {:.1} MB)",
                    mb(u.total_bytes()),
                    mb(u.db_bytes),
                    mb(u.cover_cache_bytes),
                    mb(u.soloist_cache_bytes),
                    mb(u.logs_bytes),
                ),
                12.5,
                theme::text_dim(),
            ));
        }
        ui.add_space(8.0);
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if widgets::secondary_btn(ui, "Refresh Usage").clicked() {
                reqs.push(UiRequest::LoadStorageUsage);
            }
            if widgets::secondary_btn(ui, "Clear Cover Cache").clicked() {
                reqs.push(UiRequest::ClearCoverCache);
            }
            if widgets::secondary_btn(ui, "Clear Soloist Cache").clicked() {
                reqs.push(UiRequest::ClearSoloistCache);
            }
        });
        ui.add_space(8.0);
        ui.label(fonts::rich_mono(
            format!("Themes directory: {}", themes_dir.display()),
            12.0,
            theme::text_faint(),
        ));
        if let Some(logs_dir) = themes_dir.parent().map(|p| p.join("logs")) {
            ui.add_space(4.0);
            ui.label(fonts::rich_mono(
                format!("Crash logs directory: {}", logs_dir.display()),
                12.0,
                theme::text_faint(),
            ));
        }
        ui.add_space(16.0);
        widgets::row_centered(ui, 24.0, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            theme::draw_spotify_mark(ui, 18.0);
            ui.label(fonts::rich_regular(
                "Powered by Spotify — spitefy v2 (GPL-3.0-only)",
                12.5,
                theme::text_dim(),
            ));
        });
    });

    ui.add_space(16.0);

    section_card(ui, |ui| {
        ui.label(fonts::rich_semibold("Network & Proxy", 16.5, theme::text()));
        ui.add_space(10.0);
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(fonts::rich_regular("Proxy Mode:", 13.0, theme::text_dim()));
            for (key, label) in [
                ("system", "System Proxy (Default)"),
                ("none", "No Proxy"),
                ("manual", "Manual (HTTP / SOCKS5)"),
            ] {
                let sel = state.proxy_mode_input.eq_ignore_ascii_case(key);
                if widgets::chip(ui, label, sel, accent).clicked() {
                    state.proxy_mode_input = key.to_owned();
                    if key != "manual" {
                        reqs.push(UiRequest::SetProxyConfig {
                            mode: key.to_owned(),
                            url: state.proxy_url_input.clone(),
                        });
                    }
                }
            }
        });
        if state.proxy_mode_input.eq_ignore_ascii_case("manual") {
            ui.add_space(8.0);
            widgets::row_wrapped_centered(ui, 34.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                ui.label(fonts::rich_regular("Proxy URL:", 13.0, theme::text_dim()));
                widgets::text_input(
                    ui,
                    &mut state.proxy_url_input,
                    300.0,
                    "http://127.0.0.1:8080 or socks5://127.0.0.1:1080",
                );
                if widgets::primary_btn(ui, "Save Proxy", accent).clicked() {
                    reqs.push(UiRequest::SetProxyConfig {
                        mode: "manual".to_owned(),
                        url: state.proxy_url_input.clone(),
                    });
                }
            });
        }
    });
}
