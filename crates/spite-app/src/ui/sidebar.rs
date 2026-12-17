use egui::{Align, Color32, CornerRadius, Layout, RichText, ScrollArea, Sense, Stroke, Ui, pos2, vec2};
use spite_engine::types::{Playlist, RootlistNode};
use spite_visuals::theme::ThemeTokens;

use crate::images::CoverCache;

use super::controls;
use super::fonts;
use super::icons::{self, Icon};
use super::state::{AppData, Route, UiAction, cover_box, playlist_cover_url};

pub fn draw(
    ui: &mut Ui,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    collapsed: bool,
    actions: &mut Vec<UiAction>,
) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if !collapsed {
            ui.add_space(8.0);
            ui.label(fonts::rich_semibold("Browse", 12.0, tokens.text_faint));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let icon = if collapsed {
                Icon::SidebarOpen
            } else {
                Icon::SidebarClose
            };
            let tip = if collapsed { "Expand sidebar" } else { "Collapse sidebar" };
            if controls::icon_btn(
                ui,
                icon,
                15.0,
                vec2(28.0, 28.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                8.0,
                tip,
            )
            .clicked()
            {
                actions.push(UiAction::ToggleSidebar);
            }
        });
    });
    ui.add_space(4.0);

    ui.spacing_mut().item_spacing.y = 2.0;

    if nav_row(
        ui,
        "Home",
        collapsed,
        Some(Icon::Home),
        0.0,
        matches!(data.route, Route::Home),
        tokens,
    ) {
        actions.push(UiAction::Navigate(Route::Home));
    }

    if nav_row(
        ui,
        "Library",
        collapsed,
        Some(Icon::Library),
        0.0,
        matches!(data.route, Route::Library(_)),
        tokens,
    ) {
        actions.push(UiAction::Navigate(Route::Library(Default::default())));
    }

    if nav_row(
        ui,
        "Liked Songs",
        collapsed,
        Some(Icon::Heart),
        0.0,
        matches!(data.route, Route::LikedSongs),
        tokens,
    ) {
        actions.push(UiAction::Navigate(Route::LikedSongs));
    }

    if nav_row(
        ui,
        "Local Files",
        collapsed,
        Some(Icon::Folder),
        0.0,
        matches!(data.route, Route::LocalFiles),
        tokens,
    ) {
        actions.push(UiAction::Navigate(Route::LocalFiles));
    }

    if nav_row(
        ui,
        "Search",
        collapsed,
        Some(Icon::Search),
        0.0,
        matches!(data.route, Route::Search(_)),
        tokens,
    ) {
        actions.push(UiAction::Navigate(Route::Search(data.search_query.clone())));
    }

    if nav_row(
        ui,
        "Settings",
        collapsed,
        Some(Icon::Settings),
        0.0,
        matches!(data.route, Route::Settings),
        tokens,
    ) {
        actions.push(UiAction::Navigate(Route::Settings));
    }

    if collapsed {
        return;
    }

    ui.add_space(16.0);
    ui.separator();
    ui.add_space(12.0);

    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(fonts::rich_semibold("Playlists", 12.0, tokens.text_faint));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if controls::icon_btn(
                ui,
                Icon::Refresh,
                14.0,
                vec2(24.0, 24.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                6.0,
                "Refresh playlists",
            )
            .clicked()
            {
                actions.push(UiAction::RefreshLibrary);
            }
        });
    });
    ui.add_space(6.0);

    if data.playlist_tree_loading && data.playlist_tree.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.spinner();
            ui.label(fonts::rich_regular("Loading playlists", 12.5, tokens.text_muted));
        });
        return;
    }
    if let Some(err) = &data.playlist_tree_error {
        ui.label(fonts::rich_regular(err, 12.0, tokens.danger));
        return;
    }

    ScrollArea::vertical()
        .id_salt("sidebar_playlists")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let tree = data.playlist_tree.clone();
            render_nodes(ui, &tree, 0, data, covers, tokens, actions);
        });
}

fn render_nodes(
    ui: &mut Ui,
    nodes: &[RootlistNode],
    depth: usize,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    let indent = (depth as f32) * 12.0;
    for node in nodes {
        match node {
            RootlistNode::Folder { id, name, children } => {
                if name.trim().is_empty() {
                    continue;
                }
                let open = data.expanded_folders.contains(id);
                let icon = if open {
                    Icon::FolderOpen
                } else {
                    Icon::Folder
                };
                if folder_row(ui, name, icon, open, indent, tokens) {
                    if open {
                        data.expanded_folders.remove(id);
                    } else {
                        data.expanded_folders.insert(id.clone());
                    }
                }
                if open {
                    render_nodes(ui, children, depth + 1, data, covers, tokens, actions);
                }
            }
            RootlistNode::Playlist { playlist } => {
                if playlist.id.is_empty() || playlist.name.trim().is_empty() {
                    continue;
                }
                let merged: &Playlist = data.playlist_meta.get(&playlist.id).unwrap_or(playlist);
                let cover = playlist_cover_url(merged);
                let active = matches!(&data.route, Route::Playlist(pid) if pid == &playlist.id);
                if playlist_row(ui, &playlist.name, cover, indent, active, covers, tokens) {
                    actions.push(UiAction::Navigate(Route::Playlist(playlist.id.clone())));
                }
            }
        }
    }
}

fn playlist_row(
    ui: &mut Ui,
    name: &str,
    cover_url: &str,
    indent: f32,
    active: bool,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
) -> bool {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 38.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if active {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface_hover);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, tokens.border),
                egui::StrokeKind::Inside,
            );
            let bar = egui::Rect::from_min_size(
                pos2(rect.left() + 1.0, rect.top() + 8.0),
                vec2(3.0, rect.height() - 16.0),
            );
            ui.painter().rect_filled(bar, CornerRadius::same(2), tokens.accent);
        } else if resp.hovered() {
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(8),
                Color32::from_rgba_unmultiplied(tokens.text.r(), tokens.text.g(), tokens.text.b(), 10),
            );
        }

        let x0 = rect.left() + 8.0 + indent;
        let thumb_rect = egui::Rect::from_center_size(
            pos2(x0 + 14.0, rect.center().y),
            vec2(28.0, 28.0),
        );
        let mut thumb_ui = ui.new_child(egui::UiBuilder::new().max_rect(thumb_rect));
        cover_box(&mut thumb_ui, covers, cover_url, vec2(28.0, 28.0), 6.0, tokens);

        let text_color = if active { tokens.text } else { tokens.text_muted };
        let font = if active {
            fonts::semibold(13.5)
        } else {
            fonts::regular(13.5)
        };
        let label_rect = egui::Rect::from_min_max(
            pos2((thumb_rect.right() + 10.0).min(rect.right()), rect.top() + 10.0),
            pos2(rect.right() - 8.0, rect.bottom() - 6.0),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(label_rect));
        child.add(
            egui::Label::new(RichText::new(name).font(font).color(text_color))
                .selectable(false)
                .truncate(),
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

fn folder_row(
    ui: &mut Ui,
    name: &str,
    folder_icon: Icon,
    open: bool,
    indent: f32,
    tokens: &ThemeTokens,
) -> bool {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface_hover);
        }
        let x0 = rect.left() + 8.0 + indent;
        let chev = if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        icons::paint_icon(
            ui.painter(),
            pos2(x0 + 6.0, rect.center().y),
            12.0,
            chev,
            tokens.text_faint,
        );
        icons::paint_icon(
            ui.painter(),
            pos2(x0 + 22.0, rect.center().y),
            15.0,
            folder_icon,
            tokens.text_muted,
        );
        let label_rect = egui::Rect::from_min_max(
            pos2((x0 + 36.0).min(rect.right()), rect.top() + 7.0),
            pos2(rect.right() - 8.0, rect.bottom() - 4.0),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(label_rect));
        child.add(
            egui::Label::new(RichText::new(name).font(fonts::regular(13.5)).color(tokens.text))
                .selectable(false)
                .truncate(),
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

fn nav_row(
    ui: &mut Ui,
    label: &str,
    collapsed: bool,
    icon: Option<Icon>,
    indent: f32,
    active: bool,
    tokens: &ThemeTokens,
) -> bool {
    let width = ui.available_width();
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if active {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface_hover);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, tokens.border),
                egui::StrokeKind::Inside,
            );
            // Signature 3px active hairline bar
            let bar = egui::Rect::from_min_size(
                pos2(rect.left() + 1.0, rect.top() + 7.0),
                vec2(3.0, rect.height() - 14.0),
            );
            ui.painter().rect_filled(bar, CornerRadius::same(2), tokens.accent);
        } else if resp.hovered() {
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(8),
                Color32::from_rgba_unmultiplied(tokens.text.r(), tokens.text.g(), tokens.text.b(), 10),
            );
        }

        let icon_color = if active { tokens.accent } else { tokens.text_muted };
        let text_color = if active { tokens.text } else { tokens.text_muted };

        if collapsed {
            if let Some(ic) = icon {
                icons::paint_icon(ui.painter(), rect.center(), 16.0, ic, icon_color);
            }
        } else {
            let x0 = rect.left() + 12.0 + indent;
            let label_start = if let Some(ic) = icon {
                icons::paint_icon(
                    ui.painter(),
                    pos2(x0 + 8.0, rect.center().y),
                    16.0,
                    ic,
                    icon_color,
                );
                x0 + 26.0
            } else {
                x0
            };

            let label_rect = egui::Rect::from_min_max(
                pos2(label_start.min(rect.right()), rect.top() + 7.0),
                pos2(rect.right() - 8.0, rect.bottom() - 4.0),
            );
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(label_rect));
            let font = if active {
                fonts::semibold(13.5)
            } else {
                fonts::regular(13.5)
            };
            child.add(
                egui::Label::new(RichText::new(label).font(font).color(text_color))
                    .selectable(false)
                    .truncate(),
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
