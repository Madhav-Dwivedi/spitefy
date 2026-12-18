//! Collapsible and edge-resizable navigation sidebar matching `ytm-rs`,
//! with pinned playlists, hover-cover play, context menus, and official Spotify attribution.

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, Rect, ScrollArea, Sense,
    Stroke, Ui, pos2, vec2,
};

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
            ui.painter()
                .rect_filled(rect, r, theme::glass_panel(app.sidebar_alpha));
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

    // Draggable right edge resize handle when expanded
    if !state.sidebar_collapsed {
        let edge_r = Rect::from_min_max(
            pos2(rect.right() - 4.0, rect.top() + 12.0),
            pos2(rect.right() + 3.0, rect.bottom() - 12.0),
        );
        let resize_resp = ui
            .interact(edge_r, egui::Id::unique("sidebar_resize_edge"), Sense::drag())
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        if resize_resp.dragged() {
            state.sidebar_width = (state.sidebar_width + resize_resp.drag_delta().x).clamp(180.0, 360.0);
        }
        if resize_resp.drag_stopped() {
            reqs.push(UiRequest::SetSidebarWidth(state.sidebar_width));
        }
    }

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
                            reqs.push(UiRequest::LoadHome);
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
            if !collapsed {
                let label = if app.nav_item.playlists_label.is_empty() {
                    "Playlists"
                } else {
                    &app.nav_item.playlists_label
                };
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.label(fonts::rich_semibold(label, 12.5, theme::text_dim()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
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
                    });
                });
                ui.add_space(6.0);
            }

            // Reserve space at bottom for Settings + Spotify attribution footer
            let footer_h = if collapsed { 72.0 } else { 80.0 };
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

                    if ordered.is_empty() {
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

                    let mut pin_toggle: Option<(String, bool)> = None;
                    for (pinned, pl) in ordered {
                        let selected =
                            matches!(&state.route, Route::Playlist(id) if *id == pl.id);
                        let row_w = ui.available_width().max(36.0);
                        let row_h = if collapsed { 44.0 } else { 40.0 };
                        let (row_rect, resp) =
                            ui.allocate_exact_size(vec2(row_w, row_h), Sense::click());
                        let hovered = resp.hovered() || ui.rect_contains_pointer(row_rect);
                        let hv = theme::anim_bool(
                            ui.ctx(),
                            egui::Id::unique(("sb_pl", &pl.id)),
                            hovered,
                            0.12,
                        );

                        if ui.is_rect_visible(row_rect) {
                            let p = ui.painter();
                            let r = CornerRadius::same(8);
                            if selected {
                                p.rect_filled(row_rect, r, theme::glass(0.11));
                            } else if hv > 0.01 {
                                p.rect_filled(row_rect, r, theme::glass(0.06 * hv));
                            }

                            let thumb_sz = if collapsed { 32.0 } else { 28.0 };
                            let thumb_x = if collapsed {
                                row_rect.center().x - thumb_sz * 0.5
                            } else {
                                row_rect.left() + 6.0
                            };
                            let thumb_r = Rect::from_min_size(
                                pos2(thumb_x, row_rect.center().y - thumb_sz * 0.5),
                                vec2(thumb_sz, thumb_sz),
                            );
                            widgets::paint_cover(
                                ui,
                                covers,
                                &pl.cover_url,
                                thumb_r,
                                theme::thumb_radius(),
                                false,
                                hv,
                                0.04,
                                0.35,
                                Color32::WHITE,
                            );

                            // Clickable Play badge directly on cover hover
                            if hv > 0.2 {
                                let play_hit = ui.interact(
                                    thumb_r,
                                    egui::Id::unique(("sb_pl_play", &pl.id)),
                                    Sense::click(),
                                );
                                p.text(
                                    thumb_r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    icon::PLAY.to_string(),
                                    fonts::icon_font(12.5),
                                    Color32::WHITE,
                                );
                                if play_hit.clicked() && !pl.uri.is_empty() {
                                    reqs.push(UiRequest::PlayUri(pl.uri.clone()));
                                }
                            }

                            if !collapsed {
                                let right_pad = if pinned { 22.0 } else { 8.0 };
                                let max_w = (row_rect.right() - right_pad - (thumb_r.right() + 10.0))
                                    .max(40.0);
                                let col = if selected {
                                    theme::text()
                                } else {
                                    theme::lerp_color(theme::text_dim(), theme::text(), hv)
                                };
                                let g = p.layout_no_wrap(
                                    widgets::ellipsis(&pl.name, 26),
                                    if selected {
                                        fonts::semibold(13.0)
                                    } else {
                                        fonts::regular(13.0)
                                    },
                                    col,
                                );
                                let text_pos = pos2(
                                    thumb_r.right() + 10.0,
                                    row_rect.center().y - g.size().y * 0.5,
                                );
                                let mut clipped = p.clone();
                                clipped.set_clip_rect(p.clip_rect().intersect(Rect::from_min_size(
                                    pos2(thumb_r.right() + 8.0, row_rect.top()),
                                    vec2(max_w + 4.0, row_rect.height()),
                                )));
                                clipped.galley(text_pos, g, col);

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

                        let resp = if collapsed {
                            resp.on_hover_text(&pl.name)
                        } else {
                            resp
                        };
                        resp.context_menu(|ui| {
                            if !pl.uri.is_empty() && ui.button("Play playlist").clicked() {
                                reqs.push(UiRequest::PlayUri(pl.uri.clone()));
                                ui.close();
                            }
                            if ui
                                .button(if pinned { "Unpin from top" } else { "Pin to top" })
                                .clicked()
                            {
                                pin_toggle = Some((pl.id.clone(), pinned));
                                ui.close();
                            }
                        });
                    }

                    if let Some((pid, was_pinned)) = pin_toggle {
                        if was_pinned {
                            state.app.settings.pinned_playlists.retain(|id| id != &pid);
                        } else if !state.app.settings.pinned_playlists.contains(&pid) {
                            state.app.settings.pinned_playlists.push(pid);
                        }
                        reqs.push(UiRequest::SetPinnedPlaylists(
                            state.app.settings.pinned_playlists.clone(),
                        ));
                    }
                });

            // Footer: Settings button + official Spotify attribution
            ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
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
            (NavStyle::Text, true) => (Color32::TRANSPARENT, accent),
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
