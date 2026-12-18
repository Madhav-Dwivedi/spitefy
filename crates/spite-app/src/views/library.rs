use egui::RichText;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::state::{LibraryTab, Route, UiState};
use crate::theme::{DARK, draw_cover};
use crate::views::widgets::{TrackRowOptions, album_card, empty_box, playlist_card, track_row};

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Your Library").size(24.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if state.app.auth.connected {
                if ui.button("Refresh").clicked() {
                    state.loading_library = true;
                    reqs.push(UiRequest::LoadLibrary);
                }
                if ui.button("+ New Playlist").clicked() {
                    state.new_playlist_name.clear();
                    state.new_playlist_desc.clear();
                    state.new_playlist_public = false;
                    state.create_playlist_open = true;
                }
            }
        });
    });
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        for (tab, label) in [
            (LibraryTab::Playlists, "Playlists"),
            (LibraryTab::SavedTracks, "Liked Songs"),
            (LibraryTab::SavedAlbums, "Albums"),
            (LibraryTab::FollowedArtists, "Artists"),
        ] {
            if ui.selectable_label(state.library_tab == tab, label).clicked() {
                state.library_tab = tab;
            }
        }
    });
    ui.separator();
    ui.add_space(6.0);

    if !state.app.auth.connected {
        empty_box(ui, "Sign in with Spotify to view your library.");
        return;
    }
    if state.loading_library && !state.library_loaded {
        ui.label(RichText::new("Loading your library…").color(DARK.text_muted));
        return;
    }

    egui::ScrollArea::vertical().show(ui, |ui| match state.library_tab {
        LibraryTab::Playlists => {
            if state.library.playlists.is_empty() {
                empty_box(ui, "No playlists found.");
                return;
            }
            let pls = state.library.playlists.clone();
            ui.horizontal_wrapped(|ui| {
                for pl in &pls {
                    playlist_card(ui, pl, state, covers, reqs);
                }
            });
        }
        LibraryTab::SavedTracks => {
            if state.library.saved_tracks.is_empty() {
                empty_box(ui, "No saved tracks found.");
                return;
            }
            let tracks = state.library.saved_tracks.clone();
            for (idx, tr) in tracks.iter().enumerate() {
                track_row(
                    ui,
                    tr,
                    state,
                    covers,
                    reqs,
                    TrackRowOptions {
                        index: Some(idx),
                        ..Default::default()
                    },
                );
                ui.add_space(4.0);
            }
        }
        LibraryTab::SavedAlbums => {
            if state.library.saved_albums.is_empty() {
                empty_box(ui, "No saved albums found.");
                return;
            }
            let albums = state.library.saved_albums.clone();
            ui.horizontal_wrapped(|ui| {
                for alb in &albums {
                    album_card(ui, alb, state, covers, reqs);
                }
            });
        }
        LibraryTab::FollowedArtists => {
            if state.library.followed_artists.is_empty() {
                empty_box(ui, "No followed artists found.");
                return;
            }
            let artists = state.library.followed_artists.clone();
            ui.horizontal_wrapped(|ui| {
                for artist in &artists {
                    egui::Frame::NONE
                        .fill(DARK.surface)
                        .stroke(egui::Stroke::new(1.0, DARK.border))
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(142.0);
                            if draw_cover(ui, covers, &artist.image_url, 122.0, 61).clicked() {
                                state.loading_detail = true;
                                state.navigate(Route::Artist(artist.id.clone()));
                                reqs.push(UiRequest::LoadArtist(artist.id.clone()));
                            }
                            ui.add_space(4.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(&artist.name)
                                            .size(12.5)
                                            .color(DARK.text_primary)
                                            .strong(),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                state.loading_detail = true;
                                state.navigate(Route::Artist(artist.id.clone()));
                                reqs.push(UiRequest::LoadArtist(artist.id.clone()));
                            }
                        });
                }
            });
        }
    });
}
