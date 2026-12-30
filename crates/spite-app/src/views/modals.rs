use egui::{
    Align, Color32, CornerRadius, Layout, Margin, Rect, ScrollArea, Stroke, TextEdit, pos2, vec2,
};

use super::{SpiteApp, widgets};
use crate::bridge::UiRequest;
use crate::fonts::{self, icon};
use crate::preset;
use crate::shader;
use crate::theme;

impl SpiteApp {
    pub(super) fn draw_modals(
        &mut self,
        ctx: &egui::Context,
        accent: Color32,
        reqs: &mut Vec<UiRequest>,
    ) {
        let screen = ctx.content_rect();
        if self.state.create_playlist_open {
            self.draw_create_playlist_modal(ctx, screen, accent, reqs);
        }
        if let Some(track_uri) = self.state.add_to_playlist_uri.clone() {
            self.draw_add_to_playlist_modal(ctx, screen, accent, track_uri, reqs);
        }
        if self.state.create_folder_open {
            self.draw_create_folder_modal(ctx, screen, accent, reqs);
        }
        if let Some(folder_id) = self.state.rename_folder_id.clone() {
            self.draw_rename_folder_modal(ctx, screen, accent, folder_id, reqs);
        }
        if self.state.import_folders_open {
            self.draw_import_folders_modal(ctx, screen, accent, reqs);
        }
        if self.state.smart_playlist_modal_open {
            self.draw_smart_playlist_modal(ctx, screen, accent, reqs);
        }
        if self.state.duplicate_modal_open {
            self.draw_duplicate_cleaner_modal(ctx, screen, accent, reqs);
        }
    }

    fn draw_modal_scrim(ctx: &egui::Context, id: &'static str, screen: Rect) -> bool {
        let mut clicked = false;
        egui::Area::new(egui::Id::unique(id))
            .order(egui::Order::Middle)
            .movable(false)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let resp = ui.allocate_rect(screen, egui::Sense::click());
                ui.painter()
                    .rect_filled(screen, 0.0, Color32::from_black_alpha(135));
                if resp.clicked() {
                    clicked = true;
                }
            });
        clicked
    }

    fn draw_create_playlist_modal(
        &mut self,
        ctx: &egui::Context,
        screen: Rect,
        accent: Color32,
        reqs: &mut Vec<UiRequest>,
    ) {
        let app = &preset::active().app;
        let mut close = Self::draw_modal_scrim(ctx, "create_playlist_scrim", screen);

        let modal_w = (screen.width() - 48.0).clamp(320.0, 440.0);
        let last_h_id = egui::Id::unique("create_playlist_modal_h");
        let last_h = ctx.data(|d| d.get_temp::<f32>(last_h_id).unwrap_or(240.0));
        let modal_pos = pos2(
            screen.center().x - modal_w * 0.5,
            (screen.center().y - last_h * 0.5).max(screen.top() + 56.0),
        );

        let area_resp = egui::Area::new(egui::Id::unique("create_playlist_modal"))
            .order(egui::Order::Foreground)
            .movable(false)
            .fixed_pos(modal_pos)
            .show(ctx, |ui| {
                let glass_rect = Rect::from_min_size(modal_pos, vec2(modal_w, last_h));
                if let Some(glass) = app.glass.menu
                    && shader::glass_ready()
                {
                    shader::frost(
                        ui.painter(),
                        glass_rect,
                        shader::Frost {
                            look: glass,
                            radius: f32::from(theme::menu_radius()),
                            opacity: 1.0,
                            fade: 0.0,
                        },
                    );
                }

                widgets::popover_frame(&ctx.global_style())
                    .inner_margin(Margin::same(18))
                    .show(ui, |ui| {
                        let body_w = (modal_w - 38.0).max(260.0);
                        ui.set_width(body_w);

                        widgets::row_centered(ui, 30.0, |ui| {
                            ui.label(fonts::rich_bold("Create Playlist", 17.5, theme::text()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::ghost_icon_btn(ui, icon::X, 15.0, 26.0, "Close (Esc)")
                                    .clicked()
                                {
                                    close = true;
                                }
                            });
                        });

                        ui.add_space(8.0);
                        ui.painter().hline(
                            ui.available_rect_before_wrap().left()
                                ..=ui.available_rect_before_wrap().right(),
                            ui.cursor().top(),
                            Stroke::new(1.0, theme::glass(0.08)),
                        );
                        ui.add_space(12.0);

                        let label_w = 84.0;
                        let input_w = (body_w - label_w - 10.0).max(160.0);
                        let mut submitted = false;

                        widgets::row_centered(ui, 36.0, |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            ui.allocate_ui_with_layout(
                                vec2(label_w, 34.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    ui.label(fonts::rich_regular("Name", 13.0, theme::text_dim()));
                                },
                            );
                            let r = widgets::text_input(
                                ui,
                                &mut self.state.new_playlist_name,
                                input_w,
                                "My New Playlist",
                            );
                            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                submitted = true;
                            }
                        });
                        ui.add_space(6.0);

                        widgets::row_centered(ui, 36.0, |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            ui.allocate_ui_with_layout(
                                vec2(label_w, 34.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    ui.label(fonts::rich_regular(
                                        "Description",
                                        13.0,
                                        theme::text_dim(),
                                    ));
                                },
                            );
                            let r = widgets::text_input(
                                ui,
                                &mut self.state.new_playlist_desc,
                                input_w,
                                "Optional description",
                            );
                            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                submitted = true;
                            }
                        });
                        ui.add_space(10.0);

                        widgets::row_centered(ui, 28.0, |ui| {
                            ui.add_space(label_w + 10.0);
                            widgets::toggle_switch(ui, &mut self.state.new_playlist_public, accent);
                            ui.add_space(6.0);
                            ui.label(fonts::rich_regular("Public playlist", 13.0, theme::text()));
                        });
                        ui.add_space(16.0);

                        widgets::row_centered(ui, 36.0, |ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if (widgets::primary_btn(ui, "Create", accent).clicked()
                                    || submitted)
                                    && !self.state.new_playlist_name.trim().is_empty()
                                {
                                    let desc = (!self.state.new_playlist_desc.trim().is_empty())
                                        .then(|| self.state.new_playlist_desc.trim().to_owned());
                                    reqs.push(UiRequest::CreatePlaylist {
                                        name: self.state.new_playlist_name.trim().to_owned(),
                                        description: desc,
                                        public: self.state.new_playlist_public,
                                    });
                                    close = true;
                                }
                                if widgets::secondary_btn(ui, "Cancel").clicked() {
                                    close = true;
                                }
                            });
                        });
                    });
            });

        ctx.data_mut(|d| d.insert_temp(last_h_id, area_resp.response.rect.height().max(180.0)));
        if close {
            self.state.create_playlist_open = false;
        }
    }

    fn draw_add_to_playlist_modal(
        &mut self,
        ctx: &egui::Context,
        screen: Rect,
        accent: Color32,
        track_uri: String,
        reqs: &mut Vec<UiRequest>,
    ) {
        let app = &preset::active().app;
        let mut close = Self::draw_modal_scrim(ctx, "add_to_pl_scrim", screen);

        let modal_w = (screen.width() - 48.0).clamp(320.0, 420.0);
        let last_h_id = egui::Id::unique("add_to_pl_modal_h");
        let last_h = ctx.data(|d| d.get_temp::<f32>(last_h_id).unwrap_or(320.0));
        let modal_pos = pos2(
            screen.center().x - modal_w * 0.5,
            (screen.center().y - last_h * 0.5).max(screen.top() + 56.0),
        );

        let area_resp = egui::Area::new(egui::Id::unique("add_to_pl_modal"))
            .order(egui::Order::Foreground)
            .movable(false)
            .fixed_pos(modal_pos)
            .show(ctx, |ui| {
                let glass_rect = Rect::from_min_size(modal_pos, vec2(modal_w, last_h));
                if let Some(glass) = app.glass.menu
                    && shader::glass_ready()
                {
                    shader::frost(
                        ui.painter(),
                        glass_rect,
                        shader::Frost {
                            look: glass,
                            radius: f32::from(theme::menu_radius()),
                            opacity: 1.0,
                            fade: 0.0,
                        },
                    );
                }

                widgets::popover_frame(&ctx.global_style())
                    .inner_margin(Margin::same(16))
                    .show(ui, |ui| {
                        let body_w = (modal_w - 34.0).max(260.0);
                        ui.set_width(body_w);

                        widgets::row_centered(ui, 30.0, |ui| {
                            ui.label(fonts::rich_bold(
                                "Add Track to Playlist",
                                17.0,
                                theme::text(),
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::ghost_icon_btn(ui, icon::X, 15.0, 26.0, "Close (Esc)")
                                    .clicked()
                                {
                                    close = true;
                                }
                            });
                        });

                        ui.add_space(8.0);
                        ui.painter().hline(
                            ui.available_rect_before_wrap().left()
                                ..=ui.available_rect_before_wrap().right(),
                            ui.cursor().top(),
                            Stroke::new(1.0, theme::glass(0.08)),
                        );
                        ui.add_space(10.0);

                        if !self.state.library_loaded && !self.state.loading_library {
                            self.state.loading_library = true;
                            reqs.push(UiRequest::LoadLibrary);
                        }
                        if self.state.library.playlists.is_empty() {
                            let msg = if self.state.loading_library || !self.state.library_loaded {
                                "Loading your playlists…"
                            } else {
                                "No playlists yet."
                            };
                            ui.add_space(6.0);
                            ui.label(fonts::rich_regular(msg, 13.0, theme::text_dim()));
                            ui.add_space(6.0);
                        } else {
                            let playlists = self.state.library.playlists.clone();
                            ScrollArea::vertical()
                                .id_salt("add_to_pl_scroll")
                                .max_height(300.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    for pl in &playlists {
                                        let already_in =
                                            self.state.playlist_detail.as_ref().is_some_and(
                                                |detail| {
                                                    detail.id == pl.id
                                                        && detail
                                                            .item_list()
                                                            .iter()
                                                            .filter_map(|i| i.track())
                                                            .any(|t| t.uri == track_uri)
                                                },
                                            );
                                        let confirming_dup =
                                            self.state.duplicate_add_confirm.as_ref().is_some_and(
                                                |(pid, uri)| pid == &pl.id && uri == &track_uri,
                                            );
                                        let row_w = ui.available_width();
                                        let (rect, resp) = ui.allocate_exact_size(
                                            vec2(row_w, 46.0),
                                            egui::Sense::click(),
                                        );
                                        let hv = theme::anim_bool(
                                            ui.ctx(),
                                            resp.id.with("h"),
                                            resp.hovered(),
                                            0.10,
                                        );
                                        if ui.is_rect_visible(rect) {
                                            let p = ui.painter();
                                            if hv > 0.01 {
                                                p.rect_filled(
                                                    rect,
                                                    CornerRadius::same(8),
                                                    theme::glass(0.10 * hv),
                                                );
                                            }
                                            let cover_rect = Rect::from_min_size(
                                                pos2(rect.left() + 8.0, rect.center().y - 16.0),
                                                vec2(32.0, 32.0),
                                            );
                                            widgets::paint_cover(
                                                ui,
                                                &mut self.covers,
                                                &pl.cover_url,
                                                cover_rect,
                                                5.0,
                                                false,
                                                hv,
                                                0.0,
                                                0.0,
                                                Color32::WHITE,
                                            );
                                            let text_x = cover_rect.right() + 10.0;
                                            let right_badge_w = if confirming_dup {
                                                96.0
                                            } else if already_in {
                                                116.0
                                            } else {
                                                30.0
                                            };
                                            let text_w =
                                                (rect.right() - text_x - right_badge_w).max(60.0);
                                            let t_gal = widgets::truncate_to_width(
                                                p,
                                                &pl.name,
                                                fonts::semibold(13.5),
                                                theme::text(),
                                                text_w,
                                            );
                                            let s_gal = widgets::truncate_to_width(
                                                p,
                                                &format!("{} tracks", pl.track_count),
                                                fonts::regular(11.5),
                                                theme::text_dim(),
                                                text_w,
                                            );
                                            let total_h = t_gal.size().y + 2.0 + s_gal.size().y;
                                            let top_y = rect.center().y - total_h * 0.5;
                                            let t_h = t_gal.size().y;
                                            p.galley(pos2(text_x, top_y), t_gal, theme::text());
                                            p.galley(
                                                pos2(text_x, top_y + t_h + 2.0),
                                                s_gal,
                                                theme::text_dim(),
                                            );
                                            if confirming_dup {
                                                p.text(
                                                    pos2(rect.right() - 10.0, rect.center().y),
                                                    egui::Align2::RIGHT_CENTER,
                                                    "Add Anyway?",
                                                    fonts::semibold(11.5),
                                                    theme::accent_fg(accent),
                                                );
                                            } else if already_in {
                                                p.text(
                                                    pos2(rect.right() - 10.0, rect.center().y),
                                                    egui::Align2::RIGHT_CENTER,
                                                    "Already in playlist",
                                                    fonts::regular(11.0),
                                                    theme::text_faint(),
                                                );
                                            } else if hv > 0.05 {
                                                p.text(
                                                    pos2(rect.right() - 14.0, rect.center().y),
                                                    egui::Align2::CENTER_CENTER,
                                                    icon::PLUS.to_string(),
                                                    fonts::icon_font(14.0),
                                                    theme::accent_fg(accent),
                                                );
                                            }
                                        }
                                        if resp.hovered() {
                                            ui.ctx()
                                                .set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        if resp.clicked() {
                                            if already_in && !confirming_dup {
                                                self.state.duplicate_add_confirm =
                                                    Some((pl.id.clone(), track_uri.clone()));
                                            } else {
                                                reqs.push(UiRequest::AddToPlaylist {
                                                    playlist_id: pl.id.clone(),
                                                    track_uris: vec![track_uri.clone()],
                                                });
                                                close = true;
                                            }
                                        }
                                    }
                                });
                        }

                        ui.add_space(10.0);
                        widgets::row_centered(ui, 34.0, |ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::secondary_btn(ui, "Cancel").clicked() {
                                    close = true;
                                }
                            });
                        });
                    });
            });

        ctx.data_mut(|d| d.insert_temp(last_h_id, area_resp.response.rect.height().max(180.0)));
        if close {
            self.state.add_to_playlist_uri = None;
            self.state.duplicate_add_confirm = None;
        }
    }

    fn draw_create_folder_modal(
        &mut self,
        ctx: &egui::Context,
        screen: Rect,
        accent: Color32,
        reqs: &mut Vec<UiRequest>,
    ) {
        let mut close = Self::draw_modal_scrim(ctx, "create_folder_scrim", screen);
        let modal_w = (screen.width() - 48.0).clamp(300.0, 400.0);
        let modal_pos = pos2(
            screen.center().x - modal_w * 0.5,
            (screen.center().y - 95.0).max(screen.top() + 56.0),
        );
        egui::Area::new(egui::Id::unique("create_folder_modal"))
            .order(egui::Order::Foreground)
            .movable(false)
            .fixed_pos(modal_pos)
            .show(ctx, |ui| {
                widgets::popover_frame(&ctx.global_style())
                    .inner_margin(Margin::same(18))
                    .show(ui, |ui| {
                        let body_w = (modal_w - 38.0).max(240.0);
                        ui.set_width(body_w);
                        widgets::row_centered(ui, 30.0, |ui| {
                            ui.label(fonts::rich_bold("New Playlist Folder", 17.0, theme::text()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::ghost_icon_btn(ui, icon::X, 15.0, 26.0, "Close (Esc)")
                                    .clicked()
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(10.0);
                        let r = widgets::text_input(
                            ui,
                            &mut self.state.new_folder_name,
                            body_w,
                            "Folder name",
                        );
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.add_space(14.0);
                        widgets::row_centered(ui, 34.0, |ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if (widgets::primary_btn(ui, "Create", accent).clicked() || enter)
                                    && !self.state.new_folder_name.trim().is_empty()
                                {
                                    reqs.push(UiRequest::CreatePlaylistFolder(
                                        self.state.new_folder_name.trim().to_owned(),
                                    ));
                                    close = true;
                                }
                                if widgets::secondary_btn(ui, "Cancel").clicked() {
                                    close = true;
                                }
                            });
                        });
                    });
            });
        if close {
            self.state.create_folder_open = false;
        }
    }

    fn draw_rename_folder_modal(
        &mut self,
        ctx: &egui::Context,
        screen: Rect,
        accent: Color32,
        folder_id: String,
        reqs: &mut Vec<UiRequest>,
    ) {
        let mut close = Self::draw_modal_scrim(ctx, "rename_folder_scrim", screen);
        let modal_w = (screen.width() - 48.0).clamp(300.0, 400.0);
        let modal_pos = pos2(
            screen.center().x - modal_w * 0.5,
            (screen.center().y - 95.0).max(screen.top() + 56.0),
        );
        egui::Area::new(egui::Id::unique("rename_folder_modal"))
            .order(egui::Order::Foreground)
            .movable(false)
            .fixed_pos(modal_pos)
            .show(ctx, |ui| {
                widgets::popover_frame(&ctx.global_style())
                    .inner_margin(Margin::same(18))
                    .show(ui, |ui| {
                        let body_w = (modal_w - 38.0).max(240.0);
                        ui.set_width(body_w);
                        widgets::row_centered(ui, 30.0, |ui| {
                            ui.label(fonts::rich_bold("Rename Folder", 17.0, theme::text()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::ghost_icon_btn(ui, icon::X, 15.0, 26.0, "Close (Esc)")
                                    .clicked()
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(10.0);
                        let r = widgets::text_input(
                            ui,
                            &mut self.state.rename_folder_name,
                            body_w,
                            "Folder name",
                        );
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.add_space(14.0);
                        widgets::row_centered(ui, 34.0, |ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if (widgets::primary_btn(ui, "Save", accent).clicked() || enter)
                                    && !self.state.rename_folder_name.trim().is_empty()
                                {
                                    reqs.push(UiRequest::RenamePlaylistFolder {
                                        id: folder_id,
                                        name: self.state.rename_folder_name.trim().to_owned(),
                                    });
                                    close = true;
                                }
                                if widgets::secondary_btn(ui, "Cancel").clicked() {
                                    close = true;
                                }
                            });
                        });
                    });
            });
        if close {
            self.state.rename_folder_id = None;
        }
    }

    fn draw_import_folders_modal(
        &mut self,
        ctx: &egui::Context,
        screen: Rect,
        accent: Color32,
        reqs: &mut Vec<UiRequest>,
    ) {
        let mut close = Self::draw_modal_scrim(ctx, "import_folders_scrim", screen);
        let modal_w = (screen.width() - 48.0).clamp(360.0, 540.0);
        let modal_pos = pos2(
            screen.center().x - modal_w * 0.5,
            (screen.center().y - 180.0).max(screen.top() + 56.0),
        );
        egui::Area::new(egui::Id::unique("import_folders_modal"))
            .order(egui::Order::Foreground)
            .movable(false)
            .fixed_pos(modal_pos)
            .show(ctx, |ui| {
                widgets::popover_frame(&ctx.global_style())
                    .inner_margin(Margin::same(18))
                    .show(ui, |ui| {
                        let body_w = (modal_w - 38.0).max(300.0);
                        ui.set_width(body_w);
                        widgets::row_centered(ui, 30.0, |ui| {
                            ui.label(fonts::rich_bold(
                                "Import / Export Playlist Folders",
                                17.0,
                                theme::text(),
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::ghost_icon_btn(ui, icon::X, 15.0, 26.0, "Close (Esc)")
                                    .clicked()
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(6.0);
                        ui.label(fonts::rich_regular(
                            "Spotify Web API does not expose Desktop folder trees directly. Export spitefy folders as JSON or paste a Spotify rootlist/spitefy folder JSON export below.",
                            12.0,
                            theme::text_dim(),
                        ));
                        ui.add_space(10.0);
                        ScrollArea::vertical()
                            .id_salt("import_folders_scroll")
                            .max_height(190.0)
                            .show(ui, |ui| {
                                ui.add_sized(
                                    vec2(body_w - 8.0, 180.0),
                                    TextEdit::multiline(&mut self.state.import_folders_json)
                                        .font(fonts::regular(12.0))
                                        .hint_text("{\"folders\": [{\"name\": \"Workout\", \"playlist_ids\": [...]}]}"),
                                );
                            });
                        ui.add_space(12.0);
                        widgets::row_centered(ui, 34.0, |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if widgets::secondary_btn(ui, "Refresh Export").clicked() {
                                reqs.push(UiRequest::ExportPlaylistFolders);
                            }
                            if widgets::secondary_btn(ui, "Copy").clicked() {
                                ctx.copy_text(self.state.import_folders_json.clone());
                                self.state.set_toast("Copied folder JSON to clipboard.");
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if widgets::primary_btn(ui, "Import JSON", accent).clicked()
                                    && !self.state.import_folders_json.trim().is_empty()
                                {
                                    reqs.push(UiRequest::ImportPlaylistFolders(
                                        self.state.import_folders_json.clone(),
                                    ));
                                    close = true;
                                }
                                if widgets::secondary_btn(ui, "Close").clicked() {
                                    close = true;
                                }
                            });
                        });
                    });
            });
        if close {
            self.state.import_folders_open = false;
        }
    }

    fn draw_smart_playlist_modal(
        &mut self,
        ctx: &egui::Context,
        screen: Rect,
        accent: Color32,
        reqs: &mut Vec<UiRequest>,
    ) {
        let mut close = Self::draw_modal_scrim(ctx, "smart_playlist_scrim", screen);
        let modal_w = (screen.width() - 48.0).clamp(360.0, 560.0);
        let modal_pos = pos2(
            screen.center().x - modal_w * 0.5,
            (screen.center().y - 220.0).max(screen.top() + 56.0),
        );

        egui::Area::new(egui::Id::unique("smart_playlist_modal"))
            .order(egui::Order::Foreground)
            .movable(false)
            .fixed_pos(modal_pos)
            .show(ctx, |ui| {
                widgets::popover_frame(&ctx.global_style())
                    .inner_margin(Margin::same(18))
                    .show(ui, |ui| {
                        let body_w = (modal_w - 38.0).max(300.0);
                        ui.set_width(body_w);

                        widgets::row_centered(ui, 30.0, |ui| {
                            ui.label(fonts::rich_bold(
                                "Smart Playlist Builder",
                                17.5,
                                theme::text(),
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::ghost_icon_btn(ui, icon::X, 15.0, 26.0, "Close")
                                    .clicked()
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(10.0);

                        widgets::row_centered(ui, 34.0, |ui| {
                            ui.label(fonts::rich_regular("Name", 13.0, theme::text_dim()));
                            widgets::text_input(
                                ui,
                                &mut self.state.smart_playlist_draft.name,
                                (body_w - 72.0).max(160.0),
                                "e.g. Heavy Rotation Local FLACs",
                            );
                        });
                        ui.add_space(8.0);

                        widgets::row_centered(ui, 30.0, |ui| {
                            ui.label(fonts::rich_regular("Match:", 12.5, theme::text_dim()));
                            for (mode, label) in [
                                (spite_core::MatchMode::All, "All Rules"),
                                (spite_core::MatchMode::Any, "Any Rule"),
                            ] {
                                if widgets::chip(
                                    ui,
                                    label,
                                    self.state.smart_playlist_draft.match_mode == mode,
                                    accent,
                                )
                                .clicked()
                                {
                                    self.state.smart_playlist_draft.match_mode = mode;
                                }
                            }
                            ui.add_space(8.0);
                            ui.label(fonts::rich_regular("Limit:", 12.5, theme::text_dim()));
                            widgets::text_input(
                                ui,
                                &mut self.state.smart_playlist_limit_input,
                                68.0,
                                "50",
                            );
                        });
                        ui.add_space(10.0);

                        let mut remove_idx: Option<usize> = None;
                        ScrollArea::vertical()
                            .id_salt("smart_rules_scroll")
                            .max_height(210.0)
                            .show(ui, |ui| {
                                for (idx, rule) in
                                    self.state.smart_playlist_draft.rules.iter_mut().enumerate()
                                {
                                    ui.horizontal(|ui| {
                                        match rule {
                                            spite_core::SmartRule::ArtistContains { needle } => {
                                                ui.label(fonts::rich_semibold(
                                                    "Artist contains",
                                                    12.0,
                                                    theme::text_dim(),
                                                ));
                                                widgets::text_input(ui, needle, 200.0, "artist…");
                                            }
                                            spite_core::SmartRule::TitleContains { needle } => {
                                                ui.label(fonts::rich_semibold(
                                                    "Title contains",
                                                    12.0,
                                                    theme::text_dim(),
                                                ));
                                                widgets::text_input(ui, needle, 200.0, "title…");
                                            }
                                            spite_core::SmartRule::AlbumContains { needle } => {
                                                ui.label(fonts::rich_semibold(
                                                    "Album contains",
                                                    12.0,
                                                    theme::text_dim(),
                                                ));
                                                widgets::text_input(ui, needle, 200.0, "album…");
                                            }
                                            spite_core::SmartRule::IsLocal { value } => {
                                                ui.label(fonts::rich_semibold(
                                                    "Source:",
                                                    12.0,
                                                    theme::text_dim(),
                                                ));
                                                if widgets::chip(ui, "Local File", *value, accent)
                                                    .clicked()
                                                {
                                                    *value = true;
                                                }
                                                if widgets::chip(ui, "Spotify", !*value, accent)
                                                    .clicked()
                                                {
                                                    *value = false;
                                                }
                                            }
                                            spite_core::SmartRule::MinPlayCount { count } => {
                                                ui.label(fonts::rich_semibold(
                                                    "Min plays:",
                                                    12.0,
                                                    theme::text_dim(),
                                                ));
                                                ui.add(
                                                    egui::DragValue::new(count)
                                                        .range(1..=1000)
                                                        .speed(1),
                                                );
                                            }
                                            spite_core::SmartRule::MinDurationMs { ms } => {
                                                ui.label(fonts::rich_semibold(
                                                    "Min secs:",
                                                    12.0,
                                                    theme::text_dim(),
                                                ));
                                                let mut secs = *ms / 1000;
                                                if ui
                                                    .add(
                                                        egui::DragValue::new(&mut secs)
                                                            .range(0..=3600),
                                                    )
                                                    .changed()
                                                {
                                                    *ms = secs * 1000;
                                                }
                                            }
                                            spite_core::SmartRule::MaxDurationMs { ms } => {
                                                ui.label(fonts::rich_semibold(
                                                    "Max secs:",
                                                    12.0,
                                                    theme::text_dim(),
                                                ));
                                                let mut secs = *ms / 1000;
                                                if ui
                                                    .add(
                                                        egui::DragValue::new(&mut secs)
                                                            .range(10..=7200),
                                                    )
                                                    .changed()
                                                {
                                                    *ms = secs * 1000;
                                                }
                                            }
                                        }
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if widgets::ghost_icon_btn(
                                                    ui,
                                                    icon::TRASH_2,
                                                    13.0,
                                                    24.0,
                                                    "Remove rule",
                                                )
                                                .clicked()
                                                {
                                                    remove_idx = Some(idx);
                                                }
                                            },
                                        );
                                    });
                                    ui.add_space(6.0);
                                }
                            });
                        if let Some(i) = remove_idx {
                            self.state.smart_playlist_draft.rules.remove(i);
                        }

                        ui.add_space(6.0);
                        widgets::row_wrapped_centered(ui, 28.0, |ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                            if widgets::secondary_btn(ui, "+ Artist").clicked() {
                                self.state.smart_playlist_draft.rules.push(
                                    spite_core::SmartRule::ArtistContains {
                                        needle: String::new(),
                                    },
                                );
                            }
                            if widgets::secondary_btn(ui, "+ Title").clicked() {
                                self.state.smart_playlist_draft.rules.push(
                                    spite_core::SmartRule::TitleContains {
                                        needle: String::new(),
                                    },
                                );
                            }
                            if widgets::secondary_btn(ui, "+ Local/Spotify").clicked() {
                                self.state
                                    .smart_playlist_draft
                                    .rules
                                    .push(spite_core::SmartRule::IsLocal { value: true });
                            }
                            if widgets::secondary_btn(ui, "+ Min Plays").clicked() {
                                self.state
                                    .smart_playlist_draft
                                    .rules
                                    .push(spite_core::SmartRule::MinPlayCount { count: 3 });
                            }
                            if widgets::secondary_btn(ui, "+ Min Duration").clicked() {
                                self.state
                                    .smart_playlist_draft
                                    .rules
                                    .push(spite_core::SmartRule::MinDurationMs { ms: 180_000 });
                            }
                        });

                        ui.add_space(12.0);
                        widgets::row_centered(ui, 34.0, |ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if widgets::primary_btn(ui, "Save Smart Playlist", accent).clicked()
                                    && !self.state.smart_playlist_draft.name.trim().is_empty()
                                {
                                    let mut spec = self.state.smart_playlist_draft.clone();
                                    spec.limit = self
                                        .state
                                        .smart_playlist_limit_input
                                        .trim()
                                        .parse::<usize>()
                                        .ok()
                                        .filter(|&v| v > 0);
                                    reqs.push(UiRequest::SaveSmartPlaylist(spec));
                                    close = true;
                                }
                                if widgets::secondary_btn(ui, "Cancel").clicked() {
                                    close = true;
                                }
                            });
                        });
                    });
            });

        if close {
            self.state.smart_playlist_modal_open = false;
        }
    }

    /// Whether the playlist still has the tracks at the positions the cleaner found.
    fn duplicates_still_match(&self) -> bool {
        let state = &self.state;
        state.playlist_detail.as_ref().is_some_and(|playlist| {
            playlist.id == state.duplicate_playlist_id
                && state
                    .duplicate_positions
                    .iter()
                    .zip(&state.duplicate_tracks_ref)
                    .all(|(&position, track)| {
                        playlist
                            .item_list()
                            .get(position)
                            .and_then(|item| item.track())
                            .is_some_and(|t| t.uri == track.uri)
                    })
        })
    }

    fn draw_duplicate_cleaner_modal(
        &mut self,
        ctx: &egui::Context,
        screen: Rect,
        accent: Color32,
        reqs: &mut Vec<UiRequest>,
    ) {
        let mut close = Self::draw_modal_scrim(ctx, "duplicate_cleaner_scrim", screen);
        let modal_w = (screen.width() - 48.0).clamp(360.0, 560.0);
        let modal_pos = pos2(
            screen.center().x - modal_w * 0.5,
            (screen.center().y - 210.0).max(screen.top() + 56.0),
        );

        egui::Area::new(egui::Id::unique("duplicate_cleaner_modal"))
            .order(egui::Order::Foreground)
            .movable(false)
            .fixed_pos(modal_pos)
            .show(ctx, |ui| {
                widgets::popover_frame(&ctx.global_style())
                    .inner_margin(Margin::same(18))
                    .show(ui, |ui| {
                        let body_w = (modal_w - 38.0).max(300.0);
                        ui.set_width(body_w);

                        widgets::row_centered(ui, 30.0, |ui| {
                            ui.label(fonts::rich_bold(
                                "Playlist Duplicate Cleaner",
                                17.5,
                                theme::text(),
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::ghost_icon_btn(ui, icon::X, 15.0, 26.0, "Close")
                                    .clicked()
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(8.0);

                        if self.state.duplicate_hits.is_empty() {
                            ui.label(fonts::rich_regular(
                                "No exact or fuzzy duplicates detected in the loaded playlist tracks.",
                                13.0,
                                theme::text_dim(),
                            ));
                        } else {
                            ui.label(fonts::rich_regular(
                                format!(
                                    "Found {} duplicate(s). Spotify removes all exact copies together, so exact matches are read-only. Fuzzy matches use title, artist and duration within ±3s.",
                                    self.state.duplicate_hits.len()
                                ),
                                12.5,
                                theme::text_dim(),
                            ));
                            ui.add_space(8.0);
                            ScrollArea::vertical()
                                .id_salt("dup_cleaner_scroll")
                                .max_height(240.0)
                                .show(ui, |ui| {
                                    for hit in &self.state.duplicate_hits {
                                        let Some(tr) = self.state.duplicate_tracks_ref.get(hit.index)
                                        else {
                                            continue;
                                        };
                                        let mut checked =
                                            self.state.duplicate_selected.contains(&hit.index);
                                        let tag = if hit.exact_uri { "Exact" } else { "Fuzzy" };
                                        let label = format!(
                                            "[{tag}] #{} {} — {} (matches #{})",
                                            hit.index + 1,
                                            tr.name,
                                            tr.artist_line(),
                                            hit.original_index + 1
                                        );
                                        if ui.add_enabled(!hit.exact_uri,egui::Checkbox::new(&mut checked,label)).changed() {
                                            if checked {
                                                self.state.duplicate_selected.insert(hit.index);
                                            } else {
                                                self.state.duplicate_selected.remove(&hit.index);
                                            }
                                        }
                                    }
                                });
                        }

                        ui.add_space(12.0);
                        widgets::row_centered(ui, 34.0, |ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if self.state.duplicate_playlist_owned
                                    && !self.state.duplicate_selected.is_empty()
                                    && widgets::primary_btn(
                                        ui,
                                        &format!(
                                            "Remove {} Selected",
                                            self.state.duplicate_selected.len()
                                        ),
                                        accent,
                                    )
                                    .clicked()
                                {
                                    let playlist_id = self.state.duplicate_playlist_id.clone();
                                    let positions: Vec<usize> = self
                                        .state
                                        .duplicate_selected
                                        .iter()
                                        .filter_map(|&i| self.state.duplicate_positions.get(i))
                                        .copied()
                                        .collect();
                                    if self.duplicates_still_match() {
                                        self.state.remove_playlist_entries(
                                            &playlist_id,
                                            &positions,
                                            reqs,
                                        );
                                    } else {
                                        self.state.set_error(
                                            "The playlist changed. Check for duplicates again.",
                                        );
                                    }
                                    close = true;
                                }
                                if widgets::secondary_btn(ui, "Close").clicked() {
                                    close = true;
                                }
                            });
                        });
                    });
            });

        if close {
            self.state.duplicate_modal_open = false;
        }
    }
}
