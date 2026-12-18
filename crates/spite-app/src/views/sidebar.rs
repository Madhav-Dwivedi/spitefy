use egui::{CornerRadius, ScrollArea, Sense, Stroke, pos2, vec2};

use crate::bridge::UiRequest;
use crate::controls::{self, cover_box};
use crate::covers::CoverCache;
use crate::fonts;
use crate::icons::{self, Icon};
use crate::state::{Route, UiState};
use crate::theme::{ThemeTokens, draw_spotify_mark};

pub const SIDEBAR_EXPANDED_W: f32 = 232.0;
pub const SIDEBAR_COLLAPSED_W: f32 = 64.0;

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    let rect = ui.max_rect();
    ui.painter().line_segment(
        [pos2(rect.right(), rect.top()), pos2(rect.right(), rect.bottom())],
        Stroke::new(1.0, tokens.border),
    );

    let collapsed = state.sidebar_collapsed;

    // Header row: Browse label + collapse toggle
    ui.horizontal(|ui| {
        if !collapsed {
            ui.add_space(6.0);
            ui.label(fonts::rich_semibold("Browse", 11.5, tokens.text_faint));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if controls::icon_btn(
                ui,
                if collapsed {
                    Icon::SidebarOpen
                } else {
                    Icon::SidebarClose
                },
                15.0,
                vec2(28.0, 28.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                6.0,
                if collapsed {
                    "Expand sidebar"
                } else {
                    "Collapse sidebar"
                },
            )
            .clicked()
            {
                let next = !state.sidebar_collapsed;
                state.sidebar_collapsed = next;
                state.app.settings.sidebar_collapsed = next;
                reqs.push(UiRequest::SetSidebarCollapsed(next));
            }
        });
    });
    ui.add_space(6.0);

    // Primary navigation items
    let nav_items = [
        (Route::Home, Icon::Home, "Home"),
        (Route::Discover, Icon::Discover, "Discover"),
        (Route::Search, Icon::Search, "Search"),
        (Route::Library, Icon::Library, "Library"),
        (Route::Settings, Icon::Settings, "Settings"),
    ];

    for (route, icon, label) in nav_items {
        let active = state.route == route && !state.now_playing_open;
        if nav_row(ui, icon, label, active, collapsed, tokens) {
            state.now_playing_open = false;
            state.navigate(route.clone());
            match route {
                Route::Home if !state.home_loaded && state.app.auth.connected => {
                    state.loading_home = true;
                    reqs.push(UiRequest::LoadHome);
                }
                Route::Discover if !state.discover_loaded => {
                    state.loading_discover = true;
                    reqs.push(UiRequest::LoadDiscover {
                        fresh_days: state.fresh_days,
                    });
                }
                Route::Library if !state.library_loaded && state.app.auth.connected => {
                    state.loading_library = true;
                    reqs.push(UiRequest::LoadLibrary);
                }
                _ => {}
            }
        }
    }

    if !state.app.auth.connected
        && nav_row(
            ui,
            Icon::Setup,
            "Setup",
            state.route == Route::Setup,
            collapsed,
            tokens,
        )
    {
        state.now_playing_open = false;
        state.navigate(Route::Setup);
    }

    ui.add_space(10.0);
    let div_y = ui.cursor().top();
    ui.painter().line_segment(
        [
            pos2(ui.max_rect().left() + 6.0, div_y),
            pos2(ui.max_rect().right() - 6.0, div_y),
        ],
        Stroke::new(1.0, tokens.border),
    );
    ui.add_space(10.0);

    // Playlists header + "+" button
    if !collapsed {
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label(fonts::rich_semibold("Playlists", 11.5, tokens.text_faint));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if state.app.auth.connected
                    && controls::icon_btn(
                        ui,
                        Icon::Plus,
                        13.5,
                        vec2(24.0, 24.0),
                        tokens.text_muted,
                        tokens.surface_hover,
                        None,
                        6.0,
                        "New playlist",
                    )
                    .clicked()
                {
                    state.new_playlist_name.clear();
                    state.new_playlist_desc.clear();
                    state.new_playlist_public = false;
                    state.create_playlist_open = true;
                }
            });
        });
        ui.add_space(4.0);
    }

    // Reserve footer space for Spotify attribution
    let footer_h = 34.0;
    let scroll_h = (ui.available_height() - footer_h).max(60.0);

    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), scroll_h),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ScrollArea::vertical()
                .id_salt("sidebar_playlists")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let playlists = state.library.playlists.clone();
                    if playlists.is_empty() && !collapsed {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add_space(6.0);
                            ui.label(fonts::rich_regular(
                                if state.app.auth.connected {
                                    "Loading playlists..."
                                } else {
                                    "Sign in to browse"
                                },
                                12.0,
                                tokens.text_faint,
                            ));
                        });
                        return;
                    }

                    for pl in playlists {
                        let active = matches!(&state.route, Route::Playlist(id) if id == &pl.id)
                            && !state.now_playing_open;
                        let row_w = ui.available_width();
                        let row_h = 34.0;
                        let (r, mut resp) = ui.allocate_exact_size(vec2(row_w, row_h), Sense::click());
                        if ui.is_rect_visible(r) {
                            if active {
                                ui.painter().rect_filled(r, CornerRadius::same(7), tokens.surface);
                                ui.painter().rect_stroke(
                                    r,
                                    CornerRadius::same(7),
                                    Stroke::new(1.0, tokens.border),
                                    egui::StrokeKind::Inside,
                                );
                            } else if resp.hovered() {
                                ui.painter().rect_filled(
                                    r,
                                    CornerRadius::same(7),
                                    tokens.surface_hover,
                                );
                            }
                        }

                        ui.scope_builder(
                            egui::UiBuilder::new().max_rect(r.shrink2(vec2(6.0, 4.0))),
                            |ui| {
                                ui.horizontal_centered(|ui| {
                                    ui.spacing_mut().item_spacing.x = 9.0;
                                    cover_box(
                                        ui,
                                        covers,
                                        &pl.cover_url,
                                        vec2(24.0, 24.0),
                                        4,
                                        tokens,
                                    );
                                    if !collapsed {
                                        let col = if active {
                                            tokens.text
                                        } else {
                                            tokens.text_muted
                                        };
                                        ui.add(
                                            egui::Label::new(fonts::rich_regular(&pl.name, 12.5, col))
                                                .selectable(false)
                                                .truncate(),
                                        );
                                    }
                                });
                            },
                        );

                        if collapsed {
                            resp = resp.on_hover_text(&pl.name);
                        }
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            state.now_playing_open = false;
                            state.loading_detail = true;
                            state.navigate(Route::Playlist(pl.id.clone()));
                            reqs.push(UiRequest::LoadPlaylist(pl.id));
                        }
                    }
                });
        },
    );

    // Bottom official Spotify brand attribution per AGENTS.md
    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(if collapsed { 11.0 } else { 6.0 });
            draw_spotify_mark(ui, 16.0);
            if !collapsed {
                ui.add_space(2.0);
                ui.label(fonts::rich_regular(
                    "Powered by Spotify",
                    11.0,
                    tokens.text_faint,
                ));
            }
        });
    });
}

fn nav_row(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    active: bool,
    collapsed: bool,
    tokens: &ThemeTokens,
) -> bool {
    let w = ui.available_width();
    let h = 34.0;
    let (rect, mut resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    if ui.is_rect_visible(rect) {
        if active {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, tokens.border),
                egui::StrokeKind::Inside,
            );
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface_hover);
        }

        let fg = if active {
            tokens.text
        } else {
            tokens.text_muted
        };
        if collapsed {
            icons::paint_icon(ui.painter(), rect.center(), 17.0, icon, fg);
        } else {
            icons::paint_icon(
                ui.painter(),
                pos2(rect.left() + 18.0, rect.center().y),
                16.0,
                icon,
                fg,
            );
            let font = if active {
                fonts::semibold(13.0)
            } else {
                fonts::regular(13.0)
            };
            ui.painter().text(
                pos2(rect.left() + 36.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                font,
                fg,
            );
        }
    }
    if collapsed {
        resp = resp.on_hover_text(label);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}
