//! Frosted right-click / 3-dot overflow context menu for tracks, playlists, albums, and artists.

use egui::{
    Color32, CornerRadius, CursorIcon, Id, Margin, Order, Rect, Sense, Stroke, Ui, pos2, vec2,
};

use spite_discovery::RadioSeed;

use crate::bridge::UiRequest;
use crate::fonts::{self, icon};
use crate::preset;
use crate::shader;
use crate::state::{ContextMenuTarget, Route, UiState};
use crate::theme;
use crate::views::{discover, widgets};

const MENU_W: f32 = 228.0;

pub fn draw(
    ctx: &egui::Context,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(menu) = state.context_menu.clone() else {
        return;
    };

    let screen = ctx.content_rect();
    let est_h = match &menu.target {
        ContextMenuTarget::Track { playlist_ctx, .. } => {
            if playlist_ctx.is_some() { 456.0 } else { 408.0 }
        }
        ContextMenuTarget::Playlist(_) => {
            244.0 + (state.playlist_folders.len().min(8) as f32 * 28.0) + 56.0
        }
        ContextMenuTarget::Album(_) => 188.0,
        ContextMenuTarget::Artist(_) => 260.0,
    };

    let min_pos = screen.min + vec2(8.0, 8.0);
    let max_pos = pos2(
        (screen.right() - MENU_W - 8.0).max(min_pos.x),
        (screen.bottom() - est_h - 8.0).max(min_pos.y),
    );
    let clamped_pos = pos2(
        menu.pos.x.clamp(min_pos.x, max_pos.x),
        menu.pos.y.clamp(min_pos.y, max_pos.y),
    );

    let mut close = false;
    let app = &preset::active().app;
    let last_h_id = Id::unique("spite_context_menu_h");
    let last_h = ctx.data(|d| d.get_temp::<f32>(last_h_id).unwrap_or(est_h));

    // Transparent scrim below context menu prevents outside clicks from clicking through to underlying cards/rows
    egui::Area::new(Id::unique("spite_context_menu_scrim"))
        .order(Order::Middle)
        .movable(false)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let s_resp = ui.allocate_rect(screen, Sense::click());
            if s_resp.clicked() || s_resp.secondary_clicked() {
                close = true;
            }
        });

    let area_resp = egui::Area::new(Id::unique("spite_context_menu"))
        .order(Order::Foreground)
        .movable(false)
        .fixed_pos(clamped_pos)
        .show(ctx, |ui| {
            let est_rect = Rect::from_min_size(clamped_pos, vec2(MENU_W, last_h));
            if let Some(glass) = app.glass.menu
                && shader::glass_ready()
            {
                shader::frost(
                    ui.painter(),
                    est_rect,
                    shader::Frost {
                        look: glass,
                        radius: f32::from(theme::menu_radius()),
                        opacity: 1.0,
                        fade: 0.0,
                    },
                );
            }

            let frame = widgets::popover_frame(&ctx.global_style()).inner_margin(Margin::same(6));
            frame.show(ui, |ui| {
                let row_w = MENU_W - 14.0;
                ui.set_width(row_w);
                ui.spacing_mut().item_spacing.y = 2.0;

                match &menu.target {
                    ContextMenuTarget::Track {
                        track,
                        playlist_ctx,
                    } => {
                        if state.is_jam_safe_queue() {
                            if menu_item(
                                ui,
                                row_w,
                                icon::LIST_PLUS,
                                "Add to Jam Queue",
                                false,
                                accent,
                            )
                            .clicked()
                            {
                                reqs.push(UiRequest::AddToQueue(track.uri.clone()));
                                close = true;
                            }
                            if menu_item(
                                ui,
                                row_w,
                                icon::PLAY,
                                "Play Now (Interrupt Jam)",
                                true,
                                accent,
                            )
                            .clicked()
                            {
                                reqs.push(UiRequest::PlayUriForce(track.uri.clone()));
                                close = true;
                            }
                        } else {
                            if menu_item(ui, row_w, icon::PLAY, "Play Now", false, accent)
                                .clicked()
                            {
                                reqs.push(UiRequest::PlayUri(track.uri.clone()));
                                close = true;
                            }
                            if menu_item(ui, row_w, icon::LIST_PLUS, "Add to Queue", false, accent)
                                .clicked()
                            {
                                reqs.push(UiRequest::AddToQueue(track.uri.clone()));
                                close = true;
                            }
                        }
                        if !track.id.is_empty() {
                            let saved = state.saved_track_ids.contains(&track.id);
                            let lbl = if saved {
                                "Remove from Liked Songs"
                            } else {
                                "Save to Liked Songs"
                            };
                            if menu_item(ui, row_w, icon::HEART, lbl, false, accent).clicked() {
                                reqs.push(UiRequest::ToggleSaveTrack(track.id.clone()));
                                close = true;
                            }
                        }
                        if menu_item(ui, row_w, icon::PLUS, "Add to Playlist…", false, accent)
                            .clicked()
                        {
                            state.add_to_playlist_uri = Some(track.uri.clone());
                            close = true;
                        }
                        if menu_item(ui, row_w, icon::RADIO, "Start Song Radio", false, accent)
                            .clicked()
                        {
                            let artist = track.artists.first().cloned().unwrap_or_default();
                            discover::start_radio(
                                state,
                                RadioSeed::Track {
                                    name: track.name.clone(),
                                    artist,
                                },
                                true,
                                reqs,
                            );
                            close = true;
                        }
                        if let Some(first_artist) =
                            track.artists.first().filter(|a| !a.trim().is_empty())
                            && menu_item(
                                ui,
                                row_w,
                                icon::RADIO,
                                "Start Artist Radio",
                                false,
                                accent,
                            )
                            .clicked()
                        {
                            discover::start_radio(
                                state,
                                RadioSeed::Artist {
                                    name: first_artist.clone(),
                                },
                                false,
                                reqs,
                            );
                            close = true;
                        }
                        if menu_item(
                            ui,
                            row_w,
                            icon::THUMBS_DOWN,
                            "Don't Recommend Track",
                            true,
                            accent,
                        )
                        .clicked()
                        {
                            let target = if !track.id.is_empty() {
                                track.id.clone()
                            } else {
                                track.uri.clone()
                            };
                            reqs.push(UiRequest::BlockTrack {
                                uri_or_id: target,
                                name: track.name.clone(),
                            });
                            close = true;
                        }
                        if let Some(first_artist) =
                            track.artists.first().filter(|a| !a.trim().is_empty())
                            && menu_item(
                                ui,
                                row_w,
                                icon::THUMBS_DOWN,
                                "Don't Recommend Artist",
                                true,
                                accent,
                            )
                            .clicked()
                        {
                            reqs.push(UiRequest::BlockArtist(first_artist.clone()));
                            close = true;
                        }

                        if let Some((pl_id, snap)) = playlist_ctx {
                            menu_divider(ui, row_w);
                            if menu_item(
                                ui,
                                row_w,
                                icon::TRASH_2,
                                "Remove from Playlist",
                                true,
                                accent,
                            )
                            .clicked()
                            {
                                reqs.push(UiRequest::RemoveFromPlaylist {
                                    playlist_id: pl_id.clone(),
                                    track_uri: track.uri.clone(),
                                    snapshot_id: snap.clone(),
                                });
                                close = true;
                            }
                        }

                        menu_divider(ui, row_w);
                        if let Some(aid) = track.artist_ids.first().filter(|s| !s.is_empty())
                            && menu_item(ui, row_w, icon::USER, "Go to Artist", false, accent)
                                .clicked()
                        {
                            state.now_playing_open = false;
                            state.loading_detail = true;
                            state.navigate(Route::Artist(aid.clone()));
                            reqs.push(UiRequest::LoadArtist(aid.clone()));
                            close = true;
                        }
                        if !track.album_id.is_empty()
                            && menu_item(ui, row_w, icon::DISC_3, "Go to Album", false, accent)
                                .clicked()
                        {
                            state.now_playing_open = false;
                            state.loading_detail = true;
                            state.navigate(Route::Album(track.album_id.clone()));
                            reqs.push(UiRequest::LoadAlbum(track.album_id.clone()));
                            close = true;
                        }
                        if !track.id.is_empty()
                            && menu_item(ui, row_w, icon::EXPAND, "Open in Spotify", false, accent)
                                .clicked()
                        {
                            reqs.push(UiRequest::OpenExternalUrl(format!(
                                "https://open.spotify.com/track/{}",
                                track.id
                            )));
                            close = true;
                        }
                        if menu_item(ui, row_w, icon::LINK, "Copy Spotify Link", false, accent)
                            .clicked()
                        {
                            let link = if !track.id.is_empty() {
                                format!("https://open.spotify.com/track/{}", track.id)
                            } else {
                                track.uri.clone()
                            };
                            ctx.copy_text(link);
                            state.set_toast("Copied Spotify link.");
                            close = true;
                        }
                    }
                    ContextMenuTarget::Playlist(pl) => {
                        if menu_item(ui, row_w, icon::PLAY, "Play Playlist", false, accent)
                            .clicked()
                        {
                            reqs.push(UiRequest::PlayUri(pl.uri.clone()));
                            close = true;
                        }
                        if menu_item(ui, row_w, icon::LIST_MUSIC, "Open Playlist", false, accent)
                            .clicked()
                        {
                            state.now_playing_open = false;
                            state.loading_detail = true;
                            state.navigate(Route::Playlist(pl.id.clone()));
                            reqs.push(UiRequest::LoadPlaylist(pl.id.clone()));
                            close = true;
                        }
                        let pinned = state.is_pinned(&pl.id);
                        let pin_glyph = if pinned { icon::PIN_OFF } else { icon::PIN };
                        let pin_lbl = if pinned {
                            "Unpin from Sidebar"
                        } else {
                            "Pin to Sidebar"
                        };
                        if menu_item(ui, row_w, pin_glyph, pin_lbl, false, accent).clicked() {
                            let mut next = state.app.settings.pinned_playlists.clone();
                            if let Some(pos) = next.iter().position(|id| id == &pl.id) {
                                next.remove(pos);
                                state.set_toast("Unpinned playlist from sidebar.");
                            } else {
                                next.push(pl.id.clone());
                                state.set_toast("Pinned playlist to sidebar.");
                            }
                            state.app.settings.pinned_playlists = next.clone();
                            reqs.push(UiRequest::SetPinnedPlaylists(next));
                            close = true;
                        }
                        menu_divider(ui, row_w);
                        ui.label(fonts::rich_semibold(
                            "Move to Folder",
                            11.0,
                            theme::text_faint(),
                        ));
                        let folders = state.playlist_folders.clone();
                        let mut in_any_folder = false;
                        for folder in &folders {
                            let is_here = folder.playlist_ids.iter().any(|id| id == &pl.id);
                            if is_here {
                                in_any_folder = true;
                            }
                            let icon_ch = if is_here {
                                icon::CHECK
                            } else {
                                icon::FOLDER_OPEN
                            };
                            if menu_item(ui, row_w, icon_ch, &folder.name, false, accent).clicked()
                            {
                                reqs.push(UiRequest::MovePlaylistToFolder {
                                    playlist_id: pl.id.clone(),
                                    folder_id: Some(folder.id.clone()),
                                });
                                close = true;
                            }
                        }
                        if in_any_folder
                            && menu_item(
                                ui,
                                row_w,
                                icon::X,
                                "Remove from Folder",
                                false,
                                accent,
                            )
                            .clicked()
                        {
                            reqs.push(UiRequest::MovePlaylistToFolder {
                                playlist_id: pl.id.clone(),
                                folder_id: None,
                            });
                            close = true;
                        }
                        if menu_item(ui, row_w, icon::PLUS, "New Folder…", false, accent)
                            .clicked()
                        {
                            state.create_folder_open = true;
                            state.new_folder_name.clear();
                            close = true;
                        }
                        menu_divider(ui, row_w);
                        if menu_item(ui, row_w, icon::EXPAND, "Open in Spotify", false, accent)
                            .clicked()
                        {
                            reqs.push(UiRequest::OpenExternalUrl(format!(
                                "https://open.spotify.com/playlist/{}",
                                pl.id
                            )));
                            close = true;
                        }
                        if menu_item(ui, row_w, icon::LINK, "Copy Spotify Link", false, accent)
                            .clicked()
                        {
                            ctx.copy_text(format!("https://open.spotify.com/playlist/{}", pl.id));
                            state.set_toast("Copied playlist link.");
                            close = true;
                        }
                    }
                    ContextMenuTarget::Album(alb) => {
                        if menu_item(ui, row_w, icon::PLAY, "Play Album", false, accent).clicked()
                        {
                            reqs.push(UiRequest::PlayUri(alb.uri.clone()));
                            close = true;
                        }
                        if menu_item(ui, row_w, icon::DISC_3, "Open Album", false, accent)
                            .clicked()
                        {
                            state.now_playing_open = false;
                            state.loading_detail = true;
                            state.navigate(Route::Album(alb.id.clone()));
                            reqs.push(UiRequest::LoadAlbum(alb.id.clone()));
                            close = true;
                        }
                        if menu_item(ui, row_w, icon::HEART, "Toggle Save Album", false, accent)
                            .clicked()
                        {
                            reqs.push(UiRequest::ToggleSaveAlbum(alb.id.clone()));
                            close = true;
                        }
                        menu_divider(ui, row_w);
                        if menu_item(ui, row_w, icon::EXPAND, "Open in Spotify", false, accent)
                            .clicked()
                        {
                            reqs.push(UiRequest::OpenExternalUrl(format!(
                                "https://open.spotify.com/album/{}",
                                alb.id
                            )));
                            close = true;
                        }
                        if menu_item(ui, row_w, icon::LINK, "Copy Spotify Link", false, accent)
                            .clicked()
                        {
                            ctx.copy_text(format!("https://open.spotify.com/album/{}", alb.id));
                            state.set_toast("Copied album link.");
                            close = true;
                        }
                    }
                    ContextMenuTarget::Artist(art) => {
                        if menu_item(ui, row_w, icon::PLAY, "Play Artist", false, accent)
                            .clicked()
                        {
                            reqs.push(UiRequest::PlayUri(art.uri.clone()));
                            close = true;
                        }
                        if menu_item(ui, row_w, icon::USER, "Open Artist", false, accent).clicked()
                        {
                            state.now_playing_open = false;
                            state.loading_detail = true;
                            state.navigate(Route::Artist(art.id.clone()));
                            reqs.push(UiRequest::LoadArtist(art.id.clone()));
                            close = true;
                        }
                        if menu_item(ui, row_w, icon::RADIO, "Start Artist Radio", false, accent)
                            .clicked()
                        {
                            discover::start_radio(
                                state,
                                RadioSeed::Artist {
                                    name: art.name.clone(),
                                },
                                false,
                                reqs,
                            );
                            close = true;
                        }
                        if menu_item(
                            ui,
                            row_w,
                            icon::THUMBS_DOWN,
                            "Don't Recommend Artist",
                            true,
                            accent,
                        )
                        .clicked()
                        {
                            reqs.push(UiRequest::BlockArtist(art.name.clone()));
                            close = true;
                        }
                        if menu_item(
                            ui,
                            row_w,
                            icon::USERS,
                            "Toggle Follow Artist",
                            false,
                            accent,
                        )
                        .clicked()
                        {
                            reqs.push(UiRequest::ToggleFollowArtist(art.id.clone()));
                            close = true;
                        }
                        menu_divider(ui, row_w);
                        if menu_item(ui, row_w, icon::EXPAND, "Open in Spotify", false, accent)
                            .clicked()
                        {
                            reqs.push(UiRequest::OpenExternalUrl(format!(
                                "https://open.spotify.com/artist/{}",
                                art.id
                            )));
                            close = true;
                        }
                        if menu_item(ui, row_w, icon::LINK, "Copy Spotify Link", false, accent)
                            .clicked()
                        {
                            ctx.copy_text(format!("https://open.spotify.com/artist/{}", art.id));
                            state.set_toast("Copied artist link.");
                            close = true;
                        }
                    }
                }
            });
        });

    let menu_rect = area_resp.response.rect;
    ctx.data_mut(|d| d.insert_temp(last_h_id, menu_rect.height().max(48.0)));
    if !close && ctx.cumulative_frame_nr() > menu.opened_frame {
        let any_click =
            ctx.input(|i| i.pointer.primary_clicked() || i.pointer.secondary_clicked());
        let ptr_pos = ctx.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()));
        if any_click && ptr_pos.is_none_or(|p| !menu_rect.contains(p)) {
            close = true;
        }
    }

    if close {
        state.context_menu = None;
    }
}

fn menu_item(
    ui: &mut Ui,
    width: f32,
    glyph: char,
    label: &str,
    danger: bool,
    accent: Color32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 31.0), Sense::click());
    let hv = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.08);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if hv > 0.01 {
            let fill = if danger {
                Color32::from_rgba_unmultiplied(220, 68, 68, (46.0 * hv) as u8)
            } else {
                theme::glass(0.11 * hv)
            };
            p.rect_filled(rect, CornerRadius::same(6), fill);
        }
        let icon_col = if danger && hv > 0.2 {
            Color32::from_rgb(240, 100, 100)
        } else if hv > 0.3 {
            theme::accent_fg(accent)
        } else {
            theme::text_dim()
        };
        let text_col = if danger && hv > 0.2 {
            Color32::from_rgb(245, 120, 120)
        } else if hv > 0.2 {
            theme::text()
        } else {
            theme::text_dim()
        };
        p.text(
            pos2(rect.left() + 14.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            glyph.to_string(),
            fonts::icon_font(14.0),
            icon_col,
        );
        p.text(
            pos2(rect.left() + 30.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            fonts::regular(13.0),
            text_col,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn menu_divider(ui: &mut Ui, width: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(width, 7.0), Sense::hover());
    ui.painter().hline(
        r.left() + 6.0..=r.right() - 6.0,
        r.center().y,
        Stroke::new(1.0, theme::glass(0.08)),
    );
}
