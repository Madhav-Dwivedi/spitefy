use egui::{CornerRadius, RichText, Stroke, pos2};

use crate::bridge::UiRequest;
use crate::state::{Route, UiState};
use crate::theme::{DARK, draw_spotify_mark};

pub fn draw(ui: &mut egui::Ui, state: &mut UiState, reqs: &mut Vec<UiRequest>) {
    let rect = ui.max_rect();
    ui.painter().line_segment(
        [pos2(rect.right(), rect.top()), pos2(rect.right(), rect.bottom())],
        Stroke::new(1.0, DARK.border),
    );

    ui.add_space(10.0);
    nav_item(ui, "Home", state.route == Route::Home, || {
        state.navigate(Route::Home);
        if !state.home_loaded && state.app.auth.connected {
            state.loading_home = true;
            reqs.push(UiRequest::LoadHome);
        }
    });
    nav_item(ui, "Discover", state.route == Route::Discover, || {
        state.navigate(Route::Discover);
        if !state.discover_loaded {
            state.loading_discover = true;
            reqs.push(UiRequest::LoadDiscover {
                fresh_days: state.fresh_days,
            });
        }
    });
    nav_item(ui, "Search", state.route == Route::Search, || {
        state.navigate(Route::Search);
        state.focus_search_box = true;
    });
    nav_item(ui, "Library", state.route == Route::Library, || {
        state.navigate(Route::Library);
        if !state.library_loaded && state.app.auth.connected {
            state.loading_library = true;
            reqs.push(UiRequest::LoadLibrary);
        }
    });
    nav_item(ui, "Settings", state.route == Route::Settings, || {
        state.navigate(Route::Settings);
    });
    if !state.app.settings.setup_completed {
        nav_item(ui, "Setup Wizard", state.route == Route::Setup, || {
            state.navigate(Route::Setup);
        });
    }

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("PLAYLISTS")
                .size(11.0)
                .color(DARK.text_muted)
                .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if state.app.auth.connected
                && ui
                    .small_button("+ New")
                    .on_hover_text("Create playlist")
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
    let bottom_h = 40.0;
    let list_h = (ui.available_height() - bottom_h).max(60.0);
    egui::ScrollArea::vertical()
        .max_height(list_h)
        .show(ui, |ui| {
            if !state.app.auth.connected {
                ui.label(
                    RichText::new("Sign in to load playlists")
                        .size(12.0)
                        .color(DARK.text_muted),
                );
                return;
            }
            if state.library.playlists.is_empty() {
                ui.label(
                    RichText::new(if state.loading_library {
                        "Loading playlists…"
                    } else {
                        "No playlists loaded"
                    })
                    .size(12.0)
                    .color(DARK.text_muted),
                );
                return;
            }
            let playlists = state.library.playlists.clone();
            for pl in playlists {
                let active = matches!(&state.route, Route::Playlist(id) if *id == pl.id);
                let text = RichText::new(&pl.name).size(12.5).color(if active {
                    DARK.accent
                } else {
                    DARK.text_secondary
                });
                let resp = ui.add(
                    egui::Button::new(text)
                        .frame(false)
                        .truncate(),
                );
                if resp.clicked() {
                    state.loading_detail = true;
                    state.navigate(Route::Playlist(pl.id.clone()));
                    reqs.push(UiRequest::LoadPlaylist(pl.id));
                }
            }
        });

    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            draw_spotify_mark(ui, 16.0);
            ui.label(
                RichText::new("Powered by Spotify")
                    .size(11.5)
                    .color(DARK.text_muted),
            );
        });
        ui.separator();
    });
}

fn nav_item(ui: &mut egui::Ui, label: &str, active: bool, mut on_click: impl FnMut()) {
    let fill = if active {
        DARK.accent.gamma_multiply(0.16)
    } else {
        egui::Color32::TRANSPARENT
    };
    let text_color = if active {
        DARK.accent_hover
    } else {
        DARK.text_primary
    };
    let btn = egui::Button::new(RichText::new(label).size(13.5).color(text_color).strong())
        .fill(fill)
        .corner_radius(CornerRadius::same(6))
        .min_size(egui::vec2(ui.available_width(), 30.0));
    if ui.add(btn).clicked() {
        on_click();
    }
}
