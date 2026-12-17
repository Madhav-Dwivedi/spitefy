use std::path::Path;

use egui::{Align, CornerRadius, Layout, ScrollArea, Sense, Stroke, Ui, vec2};
use spite_visuals::backdrop::{self, BackdropMode};
use spite_visuals::theme::ThemeTokens;

use crate::settings::{AppSettings, RendererMode};

use super::controls;
use super::fonts;
use super::icons::{self, Icon};
use super::state::{AppData, UiAction, card_frame};

pub fn draw(
    ui: &mut Ui,
    data: &mut AppData,
    settings: &AppSettings,
    data_dir: &Path,
    using_wgpu: bool,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    ScrollArea::vertical()
        .id_salt("settings_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(820.0);
            ui.label(fonts::rich_semibold("Settings", 24.0, tokens.text));
            ui.add_space(16.0);

            // Card 1: Spotify Soloist playback daemon
            card_frame(tokens).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    icons::icon_widget(ui, 16.0, Icon::Cpu, tokens.text_muted);
                    ui.label(fonts::rich_semibold("Spotify Soloist", 16.0, tokens.text));
                });
                ui.add_space(6.0);
                ui.label(fonts::rich_regular(
                    "Official Spotify playback daemon managed by spite-fy for Spotify Premium streaming and Connect control",
                    13.0,
                    tokens.text_muted,
                ));
                ui.add_space(12.0);

                let sol = &data.soloist;
                let (status_col, status_text) = match sol.state.as_str() {
                    "ready" => (tokens.success, format!("Connected as {}", sol.device_name)),
                    "setup_required" => (tokens.warning, "Add a Soloist API key from Spotify Developer Dashboard".to_owned()),
                    "downloading" => (tokens.warning, "Downloading Spotify Soloist binary".to_owned()),
                    "updating" => (tokens.warning, "Updating Spotify Soloist binary".to_owned()),
                    "starting" => (tokens.text_muted, "Starting Soloist daemon".to_owned()),
                    "needs_pairing" => (
                        tokens.warning,
                        format!(
                            "Open the official Spotify app once and pick \"{}\" in the device picker to pair",
                            sol.device_name
                        ),
                    ),
                    "error" => (tokens.danger, if sol.error.is_empty() { "Soloist reported an error".to_owned() } else { sol.error.clone() }),
                    _ => (tokens.text_muted, "Idle".to_owned()),
                };

                ui.horizontal(|ui| {
                    let (dot_rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 4.0, status_col);
                    ui.label(fonts::rich_semibold(status_text, 13.0, tokens.text));
                });
                if !sol.version.is_empty() {
                    ui.add_space(2.0);
                    ui.label(fonts::rich_mono(format!("Version {}", sol.version), 11.5, tokens.text_faint));
                }

                ui.add_space(12.0);
                ui.label(fonts::rich_regular("Soloist API key", 12.5, tokens.text_muted));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add(
                        egui::TextEdit::singleline(&mut data.soloist_key_draft)
                            .password(true)
                            .hint_text(if sol.has_api_key {
                                "Saved in Windows Credential Manager"
                            } else {
                                "Paste Spotify Soloist API key"
                            })
                            .font(fonts::mono(12.5))
                            .margin(egui::Margin::symmetric(10, 7))
                            .desired_width(300.0),
                    );
                    if controls::primary_btn(ui, None, "Save key", tokens).clicked() {
                        actions.push(UiAction::SaveSoloistApiKey(data.soloist_key_draft.clone()));
                    }
                    if sol.has_api_key
                        && controls::secondary_btn(ui, None, "Clear", tokens).clicked()
                    {
                        actions.push(UiAction::ClearSoloistApiKey);
                    }
                });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let dl_label = if sol.installed {
                        "Check for Soloist updates"
                    } else {
                        "Download Soloist"
                    };
                    if controls::secondary_btn(ui, None, dl_label, tokens).clicked() {
                        actions.push(UiAction::InstallOrUpdateSoloist);
                    }
                    if controls::secondary_btn(ui, Some(Icon::Refresh), "Restart", tokens).clicked() {
                        actions.push(UiAction::RestartSoloist);
                    }
                    if controls::secondary_btn(ui, None, "Reset pairing", tokens).clicked() {
                        actions.push(UiAction::ResetSoloistSession);
                    }
                });
            });
            ui.add_space(16.0);

            // Card 2: Themes & appearance
            card_frame(tokens).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    icons::icon_widget(ui, 16.0, Icon::Palette, tokens.text_muted);
                    ui.label(fonts::rich_semibold("Themes & appearance", 16.0, tokens.text));
                });
                ui.add_space(12.0);

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    for preset in &data.presets {
                        let selected = settings.theme_id == preset.id;
                        let card_size = vec2(180.0, 76.0);
                        let (rect, resp) = ui.allocate_exact_size(card_size, Sense::click());
                        if ui.is_rect_visible(rect) {
                            let bg = if selected {
                                tokens.surface_hover
                            } else if resp.hovered() {
                                tokens.surface
                            } else {
                                tokens.card_bg
                            };
                            let border_col = if selected { tokens.accent } else { tokens.border };
                            ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(10),
                                Stroke::new(if selected { 1.5 } else { 1.0 }, border_col),
                                egui::StrokeKind::Inside,
                            );
                            let mut child =
                                ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(12.0)));
                            child.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.horizontal(|ui| {
                                    let swatch = preset.palette.default_accent_color();
                                    let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                                    ui.painter().circle_filled(dot.center(), 4.5, swatch);
                                    ui.label(fonts::rich_semibold(
                                        &preset.name,
                                        13.0,
                                        tokens.text,
                                    ));
                                });
                                ui.add(
                                    egui::Label::new(fonts::rich_regular(
                                        &preset.description,
                                        11.5,
                                        tokens.text_muted,
                                    ))
                                    .wrap(),
                                );
                            });
                        }
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() && !selected {
                            actions.push(UiAction::SetTheme(preset.id.clone()));
                        }
                    }
                });

                ui.add_space(16.0);
                ui.separator();
                ui.add_space(12.0);

                ui.horizontal(|ui| {
                    ui.label(fonts::rich_regular("Graphics renderer", 13.0, tokens.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(next_renderer) = controls::segmented_control(
                            ui,
                            &[
                                (RendererMode::Wgpu, "DirectX 12 / Vulkan"),
                                (RendererMode::OpenGl, "OpenGL (Mica)"),
                            ],
                            settings.renderer,
                            tokens,
                        ) {
                            actions.push(UiAction::SetRenderer(next_renderer));
                        }
                    });
                });
                let expected_wgpu = settings.renderer == RendererMode::Wgpu;
                if expected_wgpu != using_wgpu {
                    ui.add_space(4.0);
                    ui.label(fonts::rich_regular(
                        "Restart spite-fy to switch graphics renderer",
                        12.0,
                        tokens.warning,
                    ));
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(fonts::rich_regular("Window backdrop", 13.0, tokens.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(mode) = controls::segmented_control(
                            ui,
                            &[
                                (BackdropMode::Mica, "Mica"),
                                (BackdropMode::MicaAlt, "Mica Alt"),
                                (BackdropMode::Acrylic, "Acrylic"),
                                (BackdropMode::None, "Solid"),
                            ],
                            settings.backdrop,
                            tokens,
                        ) {
                            actions.push(UiAction::SetBackdrop(mode));
                        }
                    });
                });
                let active_preset =
                    spite_visuals::preset::find_preset(&data.presets, &settings.theme_id);
                let wants_translucent = settings.renderer == RendererMode::OpenGl
                    && settings.backdrop.is_translucent()
                    && active_preset.supports_mica;
                if settings.renderer == RendererMode::Wgpu && settings.backdrop.is_translucent() {
                    ui.add_space(4.0);
                    ui.label(fonts::rich_regular(
                        "DirectX 12 / Vulkan runs in tear-free solid mode; switch to OpenGL (Mica) for Windows Mica/Acrylic translucency",
                        12.0,
                        tokens.text_muted,
                    ));
                } else if !active_preset.supports_mica && settings.backdrop.is_translucent() {
                    ui.add_space(4.0);
                    ui.label(fonts::rich_regular(
                        "Windows Mica/Acrylic applies to the Fluent Mica theme; shader themes run in solid mode for tear-free rendering",
                        12.0,
                        tokens.text_muted,
                    ));
                }
                if wants_translucent != backdrop::is_translucent_active() {
                    ui.add_space(4.0);
                    ui.label(fonts::rich_regular(
                        "Restart spite-fy to apply switching between Solid and translucent window mode",
                        12.0,
                        tokens.warning,
                    ));
                }

                ui.add_space(10.0);
                let mut dark = settings.dark_mode;
                if setting_toggle_row(ui, "Dark mode", &mut dark, tokens) {
                    actions.push(UiAction::SetDarkMode(dark));
                }
                ui.add_space(8.0);
                let mut dyn_accent = settings.use_dynamic_accent;
                if setting_toggle_row(
                    ui,
                    "Adapt accent color to playing album art",
                    &mut dyn_accent,
                    tokens,
                ) {
                    actions.push(UiAction::SetDynamicAccent(dyn_accent));
                }
                ui.add_space(8.0);
                let mut vis = settings.show_visualizer;
                if setting_toggle_row(
                    ui,
                    "Show 24-band spectrum visualizer in Now Playing",
                    &mut vis,
                    tokens,
                ) {
                    actions.push(UiAction::SetShowVisualizer(vis));
                }
                ui.add_space(8.0);
                let mut loopback = settings.wasapi_loopback_visualizer;
                if setting_toggle_row(
                    ui,
                    "Live audio visualizer for Spotify streams (WASAPI loopback)",
                    &mut loopback,
                    tokens,
                ) {
                    actions.push(UiAction::SetWasapiLoopback(loopback));
                }
                ui.add_space(10.0);
                ui.label(fonts::rich_mono(
                    format!("Themes folder: {}", data_dir.join("themes").display()),
                    11.5,
                    tokens.text_faint,
                ));
            });
            ui.add_space(16.0);

            // Card 3: Spotify account & Personal Developer API
            card_frame(tokens).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(fonts::rich_semibold("Spotify account & Web API", 16.0, tokens.text));
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    ui.label(fonts::rich_regular(
                        format!("Signed in as {}", data.playback.username),
                        13.0,
                        tokens.text_muted,
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if controls::secondary_btn(ui, Some(Icon::LogOut), "Sign out", tokens)
                            .clicked()
                        {
                            actions.push(UiAction::Logout);
                        }
                    });
                });

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(12.0);

                ui.label(fonts::rich_semibold(
                    "Personal Spotify Developer Client ID",
                    13.5,
                    tokens.text,
                ));
                ui.add_space(4.0);
                ui.label(fonts::rich_regular(
                    "Enables saving Liked Songs, following artists, and Spotify Connect controls",
                    12.5,
                    tokens.text_muted,
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(fonts::rich_regular("Redirect URI", 12.0, tokens.text_faint));
                    ui.label(fonts::rich_mono(
                        "http://127.0.0.1:5589/personal-api/callback",
                        12.0,
                        tokens.text,
                    ));
                    if controls::secondary_btn(ui, Some(Icon::Copy), "Copy", tokens).clicked() {
                        ui.ctx()
                            .copy_text("http://127.0.0.1:5589/personal-api/callback".to_owned());
                        actions.push(UiAction::Notify {
                            message: "Copied redirect URI".to_owned(),
                            is_error: false,
                        });
                    }
                });
                ui.add_space(8.0);

                let draft_dirty = data.client_id_draft.trim() != data.personal_api.client_id;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut data.client_id_draft)
                            .hint_text("32-character Client ID")
                            .font(fonts::mono(12.5))
                            .margin(egui::Margin::symmetric(10, 7))
                            .desired_width(300.0),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        actions.push(UiAction::ConfigurePersonalApi(
                            data.client_id_draft.clone(),
                        ));
                    }
                    let save_resp = if draft_dirty {
                        controls::primary_btn(ui, None, "Save ID", tokens)
                    } else {
                        controls::secondary_btn(ui, None, "Save ID", tokens)
                    };
                    if save_resp.clicked() {
                        actions.push(UiAction::ConfigurePersonalApi(
                            data.client_id_draft.clone(),
                        ));
                    }
                });
                ui.add_space(8.0);
                setting_toggle_row(
                    ui,
                    "Include Spotify Connect device permissions",
                    &mut data.connect_devices_scope,
                    tokens,
                );
                ui.add_space(10.0);

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if data.personal_api.connected {
                        ui.label(fonts::rich_semibold("Connected", 13.0, tokens.success));
                        if controls::secondary_btn(ui, None, "Disconnect", tokens).clicked() {
                            actions.push(UiAction::DisconnectPersonalApi);
                        }
                    } else if data.personal_api.authorization_pending {
                        ui.spinner();
                        ui.label(fonts::rich_regular(
                            "Waiting for browser authorization",
                            13.0,
                            tokens.text_muted,
                        ));
                        if let Some(url) = data.personal_api.authorization_url.as_deref() {
                            if controls::secondary_btn(ui, None, "Open browser", tokens).clicked() {
                                let _ = open::that(url);
                            }
                            if controls::secondary_btn(ui, Some(Icon::Copy), "Copy link", tokens)
                                .clicked()
                            {
                                ui.ctx().copy_text(url.to_owned());
                                actions.push(UiAction::Notify {
                                    message: "Copied authorization link".to_owned(),
                                    is_error: false,
                                });
                            }
                        }
                        if controls::secondary_btn(ui, None, "Cancel", tokens).clicked() {
                            actions.push(UiAction::CancelPersonalApiAuth);
                        }
                    } else if (!data.personal_api.client_id.is_empty()
                        || !data.client_id_draft.trim().is_empty())
                        && controls::primary_btn(ui, None, "Connect Developer App", tokens)
                            .clicked()
                    {
                        actions.push(UiAction::AuthorizePersonalApi {
                            client_id_draft: data.client_id_draft.clone(),
                            enable_devices: data.connect_devices_scope,
                        });
                    }
                });
                if let Some(err) = &data.personal_api.error {
                    ui.add_space(4.0);
                    ui.label(fonts::rich_regular(err, 12.0, tokens.danger));
                }
            });
            ui.add_space(16.0);

            // Card 4: Audio cache
            card_frame(tokens).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(fonts::rich_semibold("Audio cache", 16.0, tokens.text));
                ui.add_space(6.0);
                ui.label(fonts::rich_regular(
                    "Maximum disk cache used by Spotify Soloist (applied on daemon restart)",
                    13.0,
                    tokens.text_muted,
                ));
                ui.add_space(10.0);
                if let Some(next_mb) = controls::segmented_control(
                    ui,
                    &[
                        (512_u64, "512 MB"),
                        (1024_u64, "1 GB"),
                        (2048_u64, "2 GB"),
                        (0_u64, "Unlimited"),
                    ],
                    settings.soloist_cache_mb,
                    tokens,
                ) {
                    actions.push(UiAction::SetSoloistCacheMb(next_mb));
                }
                ui.add_space(12.0);
                if controls::secondary_btn(ui, Some(Icon::Trash), "Clear audio cache", tokens)
                    .clicked()
                {
                    actions.push(UiAction::ClearAudioCache);
                }
            });
            ui.add_space(16.0);

            // Card 5: Audio output & Local Files DSP
            super::dsp::draw_full_dsp_card(ui, data, settings, tokens, actions);
            ui.add_space(16.0);

            // Card 6: Local files
            card_frame(tokens).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    icons::icon_widget(ui, 16.0, Icon::Folder, tokens.text_muted);
                    ui.label(fonts::rich_semibold("Local files", 16.0, tokens.text));
                });
                ui.add_space(6.0);
                ui.label(fonts::rich_regular(
                    "Scan PC music folders for Local Files and automatic matching of spotify:local: playlist rows",
                    13.0,
                    tokens.text_muted,
                ));
                ui.add_space(10.0);

                if settings.local_folders.is_empty() {
                    ui.label(fonts::rich_regular("No folders added yet", 12.5, tokens.text_faint));
                } else {
                    for folder in &settings.local_folders {
                        ui.horizontal(|ui| {
                            ui.label(fonts::rich_mono(
                                folder.to_string_lossy(),
                                12.0,
                                tokens.text,
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if controls::icon_btn(
                                    ui,
                                    Icon::Trash,
                                    14.0,
                                    vec2(26.0, 26.0),
                                    tokens.text_muted,
                                    tokens.surface_hover,
                                    None,
                                    6.0,
                                    "Remove folder",
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::RemoveLocalFolder(folder.clone()));
                                }
                            });
                        });
                    }
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if controls::primary_btn(ui, Some(Icon::Folder), "Add folder...", tokens).clicked() {
                        actions.push(UiAction::AddLocalFolder);
                    }
                    if controls::secondary_btn(ui, None, "Use Windows Music folder", tokens).clicked() {
                        actions.push(UiAction::AddDefaultMusicFolder);
                    }
                    if controls::secondary_btn(ui, Some(Icon::Refresh), "Rescan", tokens).clicked() {
                        actions.push(UiAction::RescanLocalFiles);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(fonts::rich_mono(
                            if data.local_scanning {
                                "Scanning...".to_owned()
                            } else {
                                format!("{} tracks indexed", data.local_tracks.len())
                            },
                            11.5,
                            tokens.text_faint,
                        ));
                    });
                });
            });
            ui.add_space(16.0);

            // Card 6: Desktop & Tray
            card_frame(tokens).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    icons::icon_widget(ui, 16.0, Icon::Devices, tokens.text_muted);
                    ui.label(fonts::rich_semibold("Desktop & Tray", 16.0, tokens.text));
                });
                ui.add_space(6.0);
                ui.label(fonts::rich_regular(
                    "System tray behavior, global keyboard shortcuts, Windows SMTC, and Taskbar thumbnail transport controls",
                    13.0,
                    tokens.text_muted,
                ));
                ui.add_space(12.0);

                let mut close_tray = settings.close_to_tray;
                if setting_toggle_row(ui, "Close button minimizes to system tray", &mut close_tray, tokens) {
                    actions.push(UiAction::SetCloseToTray(close_tray));
                }
                ui.add_space(8.0);
                let mut min_tray = settings.minimize_to_tray;
                if setting_toggle_row(ui, "Minimize button hides to system tray", &mut min_tray, tokens) {
                    actions.push(UiAction::SetMinimizeToTray(min_tray));
                }
                ui.add_space(8.0);
                let mut hotkeys = settings.global_hotkeys;
                if setting_toggle_row(
                    ui,
                    "Global media hotkeys (Ctrl+Alt+Space / Left / Right / M)",
                    &mut hotkeys,
                    tokens,
                ) {
                    actions.push(UiAction::SetGlobalHotkeys(hotkeys));
                }
            });
            ui.add_space(16.0);

            // Card 7: Integrations (Discord Rich Presence, ListenBrainz, Last.fm)
            card_frame(tokens).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    icons::icon_widget(ui, 16.0, Icon::AudioLines, tokens.text_muted);
                    ui.label(fonts::rich_semibold("Integrations", 16.0, tokens.text));
                });
                ui.add_space(12.0);

                // Discord Rich Presence
                let mut discord_on = settings.discord_rpc_enabled;
                if setting_toggle_row(ui, "Discord Rich Presence", &mut discord_on, tokens) {
                    actions.push(UiAction::SetDiscordRpcEnabled(discord_on));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let dot_col = match data.discord_status.as_str() {
                        "Connected" => tokens.success,
                        "Disabled" => tokens.text_faint,
                        _ => tokens.warning,
                    };
                    let (dot_rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 4.0, dot_col);
                    ui.label(fonts::rich_regular(&data.discord_status, 12.0, tokens.text_muted));
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add(
                        egui::TextEdit::singleline(&mut data.discord_client_id_draft)
                            .hint_text("Discord Application ID")
                            .font(fonts::mono(12.5))
                            .margin(egui::Margin::symmetric(10, 7))
                            .desired_width(260.0),
                    );
                    if controls::secondary_btn(ui, None, "Save ID", tokens).clicked() {
                        actions.push(UiAction::SaveDiscordClientId(
                            data.discord_client_id_draft.clone(),
                        ));
                    }
                });

                ui.add_space(14.0);
                ui.separator();
                ui.add_space(12.0);

                // ListenBrainz
                let mut lb_on = settings.listenbrainz_enabled;
                if setting_toggle_row(ui, "ListenBrainz scrobbling", &mut lb_on, tokens) {
                    actions.push(UiAction::SetListenBrainzEnabled(lb_on));
                }
                ui.add_space(6.0);
                if data.scrobble_status.lb_connected {
                    ui.horizontal(|ui| {
                        let msg = if data.scrobble_status.lb_username.is_empty() {
                            "ListenBrainz token saved".to_owned()
                        } else {
                            format!("Connected as {}", data.scrobble_status.lb_username)
                        };
                        ui.label(fonts::rich_semibold(msg, 12.5, tokens.success));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if controls::secondary_btn(ui, None, "Disconnect", tokens).clicked() {
                                actions.push(UiAction::ClearListenBrainzToken);
                            }
                        });
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add(
                            egui::TextEdit::singleline(&mut data.lb_token_draft)
                                .password(true)
                                .hint_text("ListenBrainz user token")
                                .font(fonts::mono(12.5))
                                .margin(egui::Margin::symmetric(10, 7))
                                .desired_width(260.0),
                        );
                        if controls::secondary_btn(ui, None, "Save token", tokens).clicked() {
                            actions.push(UiAction::SaveListenBrainzToken(
                                data.lb_token_draft.clone(),
                            ));
                        }
                    });
                }

                ui.add_space(14.0);
                ui.separator();
                ui.add_space(12.0);

                // Last.fm
                let mut lfm_on = settings.lastfm_enabled;
                if setting_toggle_row(ui, "Last.fm scrobbling", &mut lfm_on, tokens) {
                    actions.push(UiAction::SetLastFmEnabled(lfm_on));
                }
                ui.add_space(6.0);
                if data.scrobble_status.lastfm_connected {
                    ui.horizontal(|ui| {
                        ui.label(fonts::rich_semibold(
                            format!("Connected as {}", data.scrobble_status.lastfm_username),
                            12.5,
                            tokens.success,
                        ));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if controls::secondary_btn(ui, None, "Disconnect", tokens).clicked() {
                                actions.push(UiAction::DisconnectLastFm);
                            }
                        });
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add(
                            egui::TextEdit::singleline(&mut data.lastfm_key_draft)
                                .hint_text("Last.fm API Key")
                                .font(fonts::mono(12.5))
                                .margin(egui::Margin::symmetric(10, 7))
                                .desired_width(200.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut data.lastfm_secret_draft)
                                .password(true)
                                .hint_text("Last.fm Shared Secret")
                                .font(fonts::mono(12.5))
                                .margin(egui::Margin::symmetric(10, 7))
                                .desired_width(200.0),
                        );
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if controls::secondary_btn(ui, None, "Authorize Last.fm", tokens).clicked()
                        {
                            actions.push(UiAction::StartLastFmAuth {
                                api_key: data.lastfm_key_draft.clone(),
                                api_secret: data.lastfm_secret_draft.clone(),
                            });
                        }
                        if data.scrobble_status.lastfm_pending_auth
                            && controls::primary_btn(ui, None, "Complete sign-in", tokens).clicked()
                        {
                            actions.push(UiAction::CompleteLastFmAuth);
                        }
                    });
                }
            });
        });
}

fn setting_toggle_row(
    ui: &mut Ui,
    label: &str,
    checked: &mut bool,
    tokens: &ThemeTokens,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(fonts::rich_regular(label, 13.0, tokens.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if controls::toggle_switch(ui, checked, tokens).changed() {
                changed = true;
            }
        });
    });
    changed
}
