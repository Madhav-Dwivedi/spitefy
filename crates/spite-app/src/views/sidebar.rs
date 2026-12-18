//! Collapsible and edge-resizable navigation sidebar matching `ytm-rs`,
//! with pinned playlists, hover-cover play, context menus, and official Spotify attribution.

use std::collections::HashSet;

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, Rect, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, pos2, vec2,
};

use spite_core::PlaylistSummary;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset::{self, NavStyle, SidebarStyle};
use crate::state::{Route, UiState};
use crate::theme;

use super::widgets;

#[allow(dead_code)]
pub const DEFAULT_EXPANDED_W: f32 = 240.0;

pub fn target_width(state: &UiState) -> f32 {
    if let Some(dw) = state.sidebar_drag_width {
        return dw.clamp(64.0, 360.0);
    }
    let app = &preset::active().app;
    if state.sidebar_collapsed {
        app.nav_item.rail_px.clamp(60.0, 88.0)
    } else {
        app.nav_item
            .width
            .unwrap_or(state.sidebar_width)
            .clamp(180.0, 360.0)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    collapse_k: f32,
    reqs: &mut Vec<UiRequest>,
) {
    let app = &preset::active().app;
    let rect = ui.available_rect_before_wrap();
    let collapsed = collapse_k > 0.55;

    // Optional sidebar background styling from preset
    match app.sidebar {
        SidebarStyle::Solid => {
            ui.painter().rect_filled(rect, 0.0, theme::surface_fill());
        }
        SidebarStyle::Glass | SidebarStyle::Floating => {
            let r = if app.sidebar == SidebarStyle::Floating {
                CornerRadius::same(theme::panel_radius())
            } else {
                CornerRadius::ZERO
            };
            let alpha = if theme::light() {
                app.sidebar_alpha.clamp(0.38, 0.72)
            } else {
                app.sidebar_alpha.clamp(0.0, 0.72)
            };
            if alpha > 0.01 {
                ui.painter().rect_filled(rect, r, theme::panel(alpha));
            }
        }
        SidebarStyle::Transparent => {}
    }

    if app.sidebar_border > 0.0 && !app.nav_item.hide_divider {
        ui.painter().vline(
            rect.right(),
            rect.top() + 8.0..=rect.bottom() - 8.0,
            Stroke::new(1.0, theme::glass(app.sidebar_border)),
        );
    }

    // Draggable right edge resize handle (works in both expanded and art-only rail states)
    let edge_r = Rect::from_min_max(
        pos2(rect.right() - 4.0, rect.top() + 12.0),
        pos2(rect.right() + 4.0, rect.bottom() - 12.0),
    );
    let resize_resp = ui
        .interact(edge_r, egui::Id::unique("sidebar_resize_edge"), Sense::drag())
        .on_hover_cursor(CursorIcon::ResizeHorizontal);
    if resize_resp.dragged() {
        let base = state.sidebar_drag_width.unwrap_or_else(|| rect.width());
        let next_w = (base + resize_resp.drag_delta().x).clamp(64.0, 360.0);
        state.sidebar_drag_width = Some(next_w);
        state.sidebar_collapsed = next_w < 130.0;
        if next_w >= 130.0 {
            state.sidebar_width = next_w.clamp(180.0, 360.0);
        }
    }
    if resize_resp.drag_stopped() {
        if let Some(dw) = state.sidebar_drag_width.take() {
            state.sidebar_collapsed = dw < 130.0;
            state.app.settings.sidebar_collapsed = state.sidebar_collapsed;
            reqs.push(UiRequest::SetSidebarCollapsed(state.sidebar_collapsed));
            if !state.sidebar_collapsed {
                state.sidebar_width = dw.clamp(180.0, 360.0);
                state.app.settings.sidebar_width = state.sidebar_width;
                reqs.push(UiRequest::SetSidebarWidth(state.sidebar_width));
            }
        }
    }

    let floating_bar = super::player_bar::effective_floating(state);
    let cap_rect = super::player_bar::floating_capsule_rect(ui.ctx().content_rect());
    let pill_clear = if floating_bar
        && rect.right() > cap_rect.left() - 6.0
        && rect.bottom() > cap_rect.top() - 4.0
    {
        (rect.bottom() - cap_rect.top() + 6.0).max(0.0)
    } else {
        0.0
    };

    let side_pad = if collapsed { 10 } else { 12 };
    Frame::NONE
        .inner_margin(Margin {
            left: side_pad,
            right: side_pad,
            top: 8,
            bottom: 10,
        })
        .show(ui, |ui| {
            // Primary navigation destinations
            let navs = [
                (Route::Home, icon::HOUSE, "Home"),
                (Route::Discover, icon::COMPASS, "Discover"),
                (Route::Library, icon::LIBRARY, "Library"),
                (Route::Search, icon::SEARCH, "Search"),
            ];
            for (route, glyph, label) in navs {
                let selected = matches!(
                    (&state.route, &route),
                    (Route::Home, Route::Home)
                        | (Route::Discover, Route::Discover)
                        | (Route::Library, Route::Library)
                        | (Route::Search, Route::Search)
                );
                if nav_item(ui, &route, glyph, label, selected, collapsed, accent).clicked() {
                    let target = route.clone();
                    state.navigate(target.clone());
                    match target {
                        Route::Home if !state.home_loaded => {
                            state.loading_home = true;
                            reqs.push(UiRequest::LoadHome(state.top_tracks_range));
                        }
                        Route::Discover if !state.discover_loaded => {
                            state.loading_discover = true;
                            reqs.push(UiRequest::LoadDiscover {
                                fresh_days: state.fresh_days,
                            });
                        }
                        Route::Library if !state.library_loaded => {
                            state.loading_library = true;
                            reqs.push(UiRequest::LoadLibrary);
                        }
                        Route::Search => {
                            state.focus_search_box = true;
                        }
                        _ => {}
                    }
                }
            }

            if !app.nav_item.hide_divider {
                ui.add_space(10.0);
                ui.painter().hline(
                    ui.available_rect_before_wrap().left() + 6.0
                        ..=ui.available_rect_before_wrap().right() - 6.0,
                    ui.cursor().top(),
                    Stroke::new(1.0, theme::glass(0.08)),
                );
                ui.add_space(10.0);
            } else {
                ui.add_space(12.0);
            }

            // Playlists section header
            if collapsed {
                widgets::row_centered(ui, 30.0, |ui| {
                    let avail = ui.available_width();
                    ui.add_space(((avail - 28.0) * 0.5).max(0.0));
                    let plus_btn = widgets::ghost_icon_btn(
                        ui,
                        icon::PLUS,
                        15.0,
                        28.0,
                        "Create playlist",
                    );
                    if plus_btn.clicked() {
                        state.create_playlist_open = true;
                        state.new_playlist_name.clear();
                        state.new_playlist_desc.clear();
                        state.new_playlist_public = false;
                    }
                });
                ui.add_space(4.0);
            } else {
                let label = if app.nav_item.playlists_label.is_empty() {
                    "Playlists"
                } else {
                    &app.nav_item.playlists_label
                };
                widgets::row_centered(ui, 26.0, |ui| {
                    ui.add_space(6.0);
                    ui.label(fonts::rich_semibold(label, 12.5, theme::text_dim()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let plus_btn = widgets::ghost_icon_btn(
                            ui,
                            icon::PLUS,
                            15.0,
                            24.0,
                            "Create playlist",
                        );
                        if plus_btn.clicked() {
                            state.create_playlist_open = true;
                            state.new_playlist_name.clear();
                            state.new_playlist_desc.clear();
                            state.new_playlist_public = false;
                        }
                        let io_btn = widgets::ghost_icon_btn(
                            ui,
                            icon::UPLOAD,
                            14.0,
                            24.0,
                            "Import / Export folders",
                        );
                        if io_btn.clicked() {
                            state.import_folders_open = true;
                            state.import_folders_json.clear();
                            reqs.push(UiRequest::ExportPlaylistFolders);
                        }
                        let folder_btn = widgets::ghost_icon_btn(
                            ui,
                            icon::FOLDER_OPEN,
                            14.5,
                            24.0,
                            "New folder",
                        );
                        if folder_btn.clicked() {
                            state.create_folder_open = true;
                            state.new_folder_name.clear();
                        }
                    });
                });
                ui.add_space(6.0);
            }

            // Reserve space at bottom for Settings + Spotify attribution footer
            let footer_h = if collapsed { 72.0 } else { 80.0 } + pill_clear;
            let list_h = (ui.available_height() - footer_h).max(60.0);

            ScrollArea::vertical()
                .id_salt("sidebar_playlists_scroll")
                .max_height(list_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Partition pinned playlists first, preserving pin order
                    let mut ordered = Vec::with_capacity(state.library.playlists.len());
                    for pid in &state.app.settings.pinned_playlists {
                        if let Some(pl) = state.library.playlists.iter().find(|p| &p.id == pid) {
                            ordered.push((true, pl.clone()));
                        }
                    }
                    for pl in &state.library.playlists {
                        if !state.is_pinned(&pl.id) {
                            ordered.push((false, pl.clone()));
                        }
                    }

                    if ordered.is_empty() && state.playlist_folders.is_empty() {
                        if !collapsed {
                            ui.add_space(6.0);
                            ui.label(fonts::rich_regular(
                                if state.loading_library {
                                    "Loading playlists…"
                                } else {
                                    "No playlists yet"
                                },
                                12.0,
                                theme::text_faint(),
                            ));
                        }
                        return;
                    }

                    if collapsed {
                        for (pinned, pl) in &ordered {
                            draw_playlist_row(
                                ui,
                                state,
                                covers,
                                accent,
                                true,
                                *pinned,
                                pl,
                                0.0,
                                reqs,
                            );
                        }
                        return;
                    }

                    let mut foldered_ids: HashSet<String> = HashSet::new();
                    for f in &state.playlist_folders {
                        for pid in &f.playlist_ids {
                            foldered_ids.insert(pid.clone());
                        }
                    }

                    let pointer_up = !ui.input(|i| i.pointer.primary_down());
                    let mut pending_drop: Option<(String, Option<String>)> = None;
                    let folders_snapshot = state.playlist_folders.clone();
                    let mut toggle_collapse: Option<(String, bool)> = None;

                    for folder in &folders_snapshot {
                        let folder_playlists: Vec<(bool, PlaylistSummary)> = folder
                            .playlist_ids
                            .iter()
                            .filter_map(|pid| {
                                state
                                    .library
                                    .playlists
                                    .iter()
                                    .find(|p| &p.id == pid)
                                    .map(|p| (state.is_pinned(&p.id), p.clone()))
                            })
                            .collect();

                        let row_w = ui.available_width().max(60.0);
                        let (f_rect, f_resp) =
                            ui.allocate_exact_size(vec2(row_w, 34.0), Sense::click());
                        let dragging = state.sidebar_drag_playlist_id.is_some();
                        let ptr_in = ui.rect_contains_pointer(f_rect);
                        let hovered = f_resp.hovered() || ptr_in;
                        let hv = theme::anim_bool(
                            ui.ctx(),
                            egui::Id::unique(("sb_folder", &folder.id)),
                            hovered,
                            0.10,
                        );
                        let drop_hot = dragging && ptr_in;

                        let mut ren_clicked = false;
                        let mut del_clicked = false;
                        if hovered && !dragging {
                            let del_r = Rect::from_center_size(
                                pos2(f_rect.right() - 14.0, f_rect.center().y),
                                vec2(20.0, 22.0),
                            );
                            let ren_r = Rect::from_center_size(
                                pos2(f_rect.right() - 36.0, f_rect.center().y),
                                vec2(20.0, 22.0),
                            );
                            ren_clicked = ui
                                .interact(
                                    ren_r,
                                    egui::Id::unique(("sb_f_ren", &folder.id)),
                                    Sense::click(),
                                )
                                .on_hover_text("Rename folder")
                                .clicked();
                            del_clicked = ui
                                .interact(
                                    del_r,
                                    egui::Id::unique(("sb_f_del", &folder.id)),
                                    Sense::click(),
                                )
                                .on_hover_text("Delete folder")
                                .clicked();
                        }

                        if ui.is_rect_visible(f_rect) {
                            let p = ui.painter();
                            let r = CornerRadius::same(8);
                            if drop_hot {
                                p.rect_filled(f_rect, r, theme::with_alpha(accent, 0.18));
                                p.rect_stroke(
                                    f_rect,
                                    r,
                                    Stroke::new(1.2, accent),
                                    StrokeKind::Inside,
                                );
                            } else if hv > 0.01 {
                                p.rect_filled(f_rect, r, theme::glass(0.06 * hv));
                            }

                            let chev = if folder.collapsed {
                                icon::CHEVRON_RIGHT
                            } else {
                                icon::CHEVRON_DOWN
                            };
                            p.text(
                                pos2(f_rect.left() + 10.0, f_rect.center().y),
                                egui::Align2::CENTER_CENTER,
                                chev.to_string(),
                                fonts::icon_font(12.5),
                                theme::text_dim(),
                            );
                            p.text(
                                pos2(f_rect.left() + 26.0, f_rect.center().y),
                                egui::Align2::CENTER_CENTER,
                                icon::FOLDER_OPEN.to_string(),
                                fonts::icon_font(14.5),
                                if drop_hot {
                                    accent
                                } else {
                                    theme::accent_fg(accent)
                                },
                            );

                            let right_reserve = if hovered && !dragging { 52.0 } else { 28.0 };
                            let max_w = (f_rect.right() - right_reserve - (f_rect.left() + 38.0))
                                .max(36.0);
                            let name_col = if drop_hot {
                                theme::text()
                            } else {
                                theme::lerp_color(theme::text_dim(), theme::text(), hv)
                            };
                            let g = widgets::truncate_to_width(
                                p,
                                &folder.name,
                                fonts::semibold(12.5),
                                name_col,
                                max_w,
                            );
                            p.galley(
                                pos2(f_rect.left() + 38.0, f_rect.center().y - g.size().y * 0.5),
                                g,
                                name_col,
                            );

                            if hovered && !dragging {
                                p.text(
                                    pos2(f_rect.right() - 36.0, f_rect.center().y),
                                    egui::Align2::CENTER_CENTER,
                                    icon::ELLIPSIS_VERTICAL.to_string(),
                                    fonts::icon_font(13.0),
                                    theme::text_dim(),
                                );
                                p.text(
                                    pos2(f_rect.right() - 14.0, f_rect.center().y),
                                    egui::Align2::CENTER_CENTER,
                                    icon::TRASH_2.to_string(),
                                    fonts::icon_font(13.0),
                                    Color32::from_rgb(225, 95, 95),
                                );
                            } else {
                                p.text(
                                    pos2(f_rect.right() - 12.0, f_rect.center().y),
                                    egui::Align2::CENTER_CENTER,
                                    folder_playlists.len().to_string(),
                                    fonts::regular(11.0),
                                    theme::text_faint(),
                                );
                            }
                        }

                        if drop_hot
                            && pointer_up
                            && let Some(drag_pid) = state.sidebar_drag_playlist_id.clone()
                        {
                            pending_drop = Some((drag_pid, Some(folder.id.clone())));
                        }

                        if f_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if ren_clicked || f_resp.secondary_clicked() {
                            state.rename_folder_id = Some(folder.id.clone());
                            state.rename_folder_name = folder.name.clone();
                        } else if del_clicked {
                            reqs.push(UiRequest::DeletePlaylistFolder(folder.id.clone()));
                        } else if f_resp.clicked() && !dragging {
                            toggle_collapse = Some((folder.id.clone(), !folder.collapsed));
                        }

                        if !folder.collapsed {
                            for (pinned, pl) in &folder_playlists {
                                draw_playlist_row(
                                    ui,
                                    state,
                                    covers,
                                    accent,
                                    false,
                                    *pinned,
                                    pl,
                                    10.0,
                                    reqs,
                                );
                            }
                        }
                    }

                    if let Some((fid, next_collapsed)) = toggle_collapse {
                        if let Some(f) = state.playlist_folders.iter_mut().find(|f| f.id == fid) {
                            f.collapsed = next_collapsed;
                        }
                        reqs.push(UiRequest::SetPlaylistFolderCollapsed {
                            id: fid,
                            collapsed: next_collapsed,
                        });
                    }

                    if let Some(drag_pid) = state.sidebar_drag_playlist_id.clone()
                        && foldered_ids.contains(&drag_pid)
                    {
                        let row_w = ui.available_width().max(60.0);
                        let (u_rect, _) =
                            ui.allocate_exact_size(vec2(row_w, 28.0), Sense::hover());
                        let u_hot = ui.rect_contains_pointer(u_rect);
                        if ui.is_rect_visible(u_rect) {
                            let p = ui.painter();
                            let r = CornerRadius::same(7);
                            p.rect_filled(
                                u_rect,
                                r,
                                if u_hot {
                                    theme::with_alpha(accent, 0.16)
                                } else {
                                    theme::glass(0.05)
                                },
                            );
                            p.rect_stroke(
                                u_rect,
                                r,
                                Stroke::new(
                                    1.0,
                                    if u_hot { accent } else { theme::glass(0.14) },
                                ),
                                StrokeKind::Inside,
                            );
                            p.text(
                                u_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "Drop here to remove from folder",
                                fonts::regular(11.0),
                                if u_hot { theme::text() } else { theme::text_dim() },
                            );
                        }
                        if u_hot && pointer_up {
                            pending_drop = Some((drag_pid, None));
                        }
                        ui.add_space(4.0);
                    }

                    for (pinned, pl) in &ordered {
                        if foldered_ids.contains(&pl.id) {
                            continue;
                        }
                        draw_playlist_row(
                            ui,
                            state,
                            covers,
                            accent,
                            false,
                            *pinned,
                            pl,
                            0.0,
                            reqs,
                        );
                    }

                    if let Some((pid, fid)) = pending_drop {
                        reqs.push(UiRequest::MovePlaylistToFolder {
                            playlist_id: pid,
                            folder_id: fid,
                        });
                        state.sidebar_drag_playlist_id = None;
                    } else if pointer_up {
                        state.sidebar_drag_playlist_id = None;
                    } else if let Some(ref drag_pid) = state.sidebar_drag_playlist_id
                        && let Some(pos) = ui.input(|i| i.pointer.latest_pos())
                        && let Some(pl) = state.library.playlists.iter().find(|p| &p.id == drag_pid)
                    {
                        egui::Area::new(egui::Id::unique("sidebar_pl_drag_chip"))
                            .order(egui::Order::Tooltip)
                            .interactable(false)
                            .fixed_pos(pos + vec2(12.0, 10.0))
                            .show(ui.ctx(), |ui| {
                                Frame::NONE
                                    .fill(theme::menu_fill_solid())
                                    .stroke(Stroke::new(1.0, accent))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(10, 5))
                                    .show(ui, |ui| {
                                        ui.label(fonts::rich_semibold(
                                            format!("Move: {}", widgets::ellipsis(&pl.name, 22)),
                                            11.5,
                                            theme::text(),
                                        ));
                                    });
                            });
                    }
                });

            // Footer: Settings button + official Spotify attribution
            ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                if pill_clear > 0.0 {
                    ui.add_space(pill_clear);
                }
                ui.add_space(2.0);
                widgets::row_centered(ui, 22.0, |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if collapsed {
                        ui.add_space((ui.available_width() - 18.0).max(0.0) * 0.5);
                        theme::draw_spotify_mark(ui, 18.0);
                    } else {
                        ui.add_space(6.0);
                        theme::draw_spotify_mark(ui, 16.0);
                        ui.label(fonts::rich_regular(
                            "Powered by Spotify",
                            11.5,
                            theme::text_faint(),
                        ));
                    }
                });
                ui.add_space(4.0);

                let settings_selected = state.route == Route::Settings;
                if nav_item(
                    ui,
                    &Route::Settings,
                    icon::SETTINGS,
                    "Settings",
                    settings_selected,
                    collapsed,
                    accent,
                )
                .clicked()
                {
                    state.navigate(Route::Settings);
                }
            });
        });
}

fn nav_item(
    ui: &mut Ui,
    route: &Route,
    glyph: char,
    label: &str,
    selected: bool,
    collapsed: bool,
    accent: Color32,
) -> egui::Response {
    let app = &preset::active().app;
    let item = &app.nav_item;
    let h = if collapsed {
        item.rail_height.unwrap_or(item.height)
    } else {
        item.height
    }
    .clamp(36.0, 52.0);
    let w = ui.available_width().max(38.0);
    let (alloc_rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hv = theme::anim_bool(
        ui.ctx(),
        egui::Id::unique(("sb_nav", format!("{route:?}"))),
        resp.hovered(),
        0.12,
    );
    let slide = if selected { 0.0 } else { item.slide * hv };
    let rect = alloc_rect.translate(vec2(slide, 0.0));

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let r = CornerRadius::same(
            item.radius
                .unwrap_or(theme::panel_radius() as f32)
                .clamp(0.0, 26.0) as u8,
        );

        let (fill, text_col) = match (app.nav, selected) {
            (NavStyle::Accent, true) => {
                let f = if !item.selected_fill.is_empty() {
                    preset::paint(&item.selected_fill, accent)
                } else {
                    accent
                };
                (f, theme::on_fill(f))
            }
            (NavStyle::Inverse, true) => {
                let f = if theme::light() {
                    Color32::from_gray(22)
                } else {
                    Color32::WHITE
                };
                (f, theme::on_fill(f))
            }
            (NavStyle::Bar, true) => {
                let bar = Rect::from_min_size(
                    pos2(rect.left() + 2.0, rect.center().y - item.bar_px * 0.5),
                    vec2(3.5, item.bar_px),
                );
                p.rect_filled(bar, CornerRadius::same(2), accent);
                (theme::glass(item.selected), theme::text())
            }
            (NavStyle::Text, true) => (Color32::TRANSPARENT, theme::accent_fg(accent)),
            (_, true) => {
                let f = if !item.selected_fill.is_empty() {
                    preset::paint(&item.selected_fill, accent)
                } else {
                    theme::glass(item.selected)
                };
                (f, theme::text())
            }
            (_, false) => (
                theme::glass(item.hover * hv * theme::hover_k()),
                theme::lerp_color(theme::text_dim(), theme::text(), hv),
            ),
        };

        if fill != Color32::TRANSPARENT {
            p.rect_filled(rect, r, fill);
        }

        if collapsed {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                glyph.to_string(),
                fonts::icon_font(19.0),
                text_col,
            );
        } else {
            let icon_center = pos2(rect.left() + 18.0, rect.center().y);
            p.text(
                icon_center,
                egui::Align2::CENTER_CENTER,
                glyph.to_string(),
                fonts::icon_font(18.0),
                text_col,
            );
            let font = if selected {
                fonts::semibold(14.0)
            } else {
                fonts::regular(14.0)
            };
            p.text(
                pos2(rect.left() + 38.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                font,
                text_col,
            );
        }
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if collapsed {
        resp.on_hover_text(label)
    } else {
        resp
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_playlist_row(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    collapsed: bool,
    pinned: bool,
    pl: &PlaylistSummary,
    indent: f32,
    reqs: &mut Vec<UiRequest>,
) {
    let selected = matches!(&state.route, Route::Playlist(id) if *id == pl.id);
    let row_w = ui.available_width().max(36.0);
    let row_h = if collapsed { 52.0 } else { 40.0 };
    let (row_rect, resp) =
        ui.allocate_exact_size(vec2(row_w, row_h), Sense::click_and_drag());
    let hovered = resp.hovered() || ui.rect_contains_pointer(row_rect);
    let hv = theme::anim_bool(
        ui.ctx(),
        egui::Id::unique(("sb_pl", &pl.id)),
        hovered,
        0.12,
    );

    if resp.drag_started() && !collapsed {
        state.sidebar_drag_playlist_id = Some(pl.id.clone());
    }

    if ui.is_rect_visible(row_rect) {
        let p = ui.painter();
        let r = CornerRadius::same(8);
        let dragging_this = state
            .sidebar_drag_playlist_id
            .as_deref()
            .is_some_and(|id| id == pl.id);
        if dragging_this {
            p.rect_filled(row_rect, r, theme::with_alpha(accent, 0.12));
        } else if selected {
            p.rect_filled(row_rect, r, theme::glass(0.11));
        } else if hv > 0.01 {
            p.rect_filled(row_rect, r, theme::glass(0.06 * hv));
        }

        let thumb_sz = if collapsed { 44.0 } else { 28.0 };
        let thumb_x = if collapsed {
            row_rect.center().x - thumb_sz * 0.5
        } else {
            row_rect.left() + 6.0 + indent
        };
        let thumb_r = Rect::from_min_size(
            pos2(thumb_x, row_rect.center().y - thumb_sz * 0.5),
            vec2(thumb_sz, thumb_sz),
        );
        let thumb_radius = if collapsed {
            theme::thumb_radius().max(6.0)
        } else {
            theme::thumb_radius()
        };
        widgets::paint_cover(
            ui,
            covers,
            &pl.cover_url,
            thumb_r,
            thumb_radius,
            false,
            hv,
            0.04,
            0.35,
            Color32::WHITE,
        );

        // Clickable Play badge directly on cover hover
        if hv > 0.2 && state.sidebar_drag_playlist_id.is_none() {
            let play_hit = ui.interact(
                thumb_r,
                egui::Id::unique(("sb_pl_play", &pl.id)),
                Sense::click(),
            );
            p.text(
                thumb_r.center(),
                egui::Align2::CENTER_CENTER,
                icon::PLAY.to_string(),
                fonts::icon_font(if collapsed { 14.0 } else { 12.5 }),
                Color32::WHITE,
            );
            if play_hit.clicked() && !pl.uri.is_empty() {
                reqs.push(UiRequest::PlayUri(pl.uri.clone()));
            }
        }

        if !collapsed {
            let right_pad = if pinned { 22.0 } else { 8.0 };
            let max_w = (row_rect.right() - right_pad - (thumb_r.right() + 10.0)).max(40.0);
            let col = if selected {
                theme::text()
            } else {
                theme::lerp_color(theme::text_dim(), theme::text(), hv)
            };
            let font = if selected {
                fonts::semibold(13.0)
            } else {
                fonts::regular(13.0)
            };
            let g = widgets::truncate_to_width(p, &pl.name, font, col, max_w);
            let text_pos = pos2(
                thumb_r.right() + 10.0,
                row_rect.center().y - g.size().y * 0.5,
            );
            p.galley(text_pos, g, col);

            if pinned {
                p.text(
                    pos2(row_rect.right() - 12.0, row_rect.center().y),
                    egui::Align2::CENTER_CENTER,
                    icon::PIN.to_string(),
                    fonts::icon_font(12.0),
                    accent,
                );
            }
        }
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if resp.clicked() {
        state.loading_detail = true;
        state.navigate(Route::Playlist(pl.id.clone()));
        reqs.push(UiRequest::LoadPlaylist(pl.id.clone()));
    }

    if resp.secondary_clicked() {
        let pos = resp
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.latest_pos()))
            .unwrap_or(row_rect.center());
        state.open_context_menu(
            ui.ctx(),
            pos,
            crate::state::ContextMenuTarget::Playlist(pl.clone()),
        );
    }
    if collapsed {
        resp.on_hover_text(&pl.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_width_honors_drag_override_and_collapsed_rail_bounds() {
        let mut st = UiState::new(spite_core::AppState::default(), None);
        st.sidebar_collapsed = false;
        st.sidebar_width = 240.0;
        st.sidebar_drag_width = None;
        let expanded = target_width(&st);
        assert!(expanded >= 180.0);

        st.sidebar_collapsed = true;
        let rail = target_width(&st);
        assert!((60.0..=88.0).contains(&rail));

        st.sidebar_drag_width = Some(92.0);
        assert_eq!(target_width(&st), 92.0);
    }
}
