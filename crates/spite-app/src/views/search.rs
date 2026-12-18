use egui::RichText;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::state::{Route, UiState};
use crate::theme::{DARK, draw_cover};
use crate::views::widgets::{
    TrackRowOptions, album_card, empty_box, playlist_card, section_heading, track_row,
};

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    ui.label(RichText::new("Search").size(24.0).strong());
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(&mut state.search_input)
                .desired_width(360.0)
                .hint_text("Search tracks, albums, artists, or playlists…"),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (ui.button("Search").clicked() || enter) && !state.search_input.trim().is_empty() {
            state.loading_search = true;
            reqs.push(UiRequest::Search(state.search_input.trim().to_owned()));
        }
        if state.loading_search {
            ui.label(RichText::new("Searching…").color(DARK.text_muted));
        }
    });
    ui.add_space(12.0);

    if !state.app.auth.connected {
        empty_box(ui, "Sign in with Spotify to search the catalog.");
        return;
    }

    if state.search.query.is_empty() {
        empty_box(ui, "Type a query above to search Spotify tracks, albums, artists, and playlists.");
        return;
    }

    egui::ScrollArea::vertical().show(ui, |ui| {
        if !state.search.tracks.is_empty() {
            section_heading(ui, "Tracks");
            let tracks = state.search.tracks.clone();
            for tr in &tracks {
                track_row(ui, tr, state, covers, reqs, TrackRowOptions::default());
                ui.add_space(4.0);
            }
            ui.add_space(14.0);
        }

        if !state.search.albums.is_empty() {
            section_heading(ui, "Albums");
            let albums = state.search.albums.clone();
            ui.horizontal_wrapped(|ui| {
                for album in &albums {
                    album_card(ui, album, state, covers, reqs);
                }
            });
            ui.add_space(14.0);
        }

        if !state.search.artists.is_empty() {
            section_heading(ui, "Artists");
            let artists = state.search.artists.clone();
            ui.horizontal_wrapped(|ui| {
                for artist in &artists {
                    egui::Frame::NONE
                        .fill(DARK.surface)
                        .stroke(egui::Stroke::new(1.0, DARK.border))
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(136.0);
                            if draw_cover(ui, covers, &artist.image_url, 116.0, 58).clicked() {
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
            ui.add_space(14.0);
        }

        if !state.search.playlists.is_empty() {
            section_heading(ui, "Playlists");
            let pls = state.search.playlists.clone();
            ui.horizontal_wrapped(|ui| {
                for pl in &pls {
                    playlist_card(ui, pl, state, covers, reqs);
                }
            });
        }
    });
}
