use egui::RichText;
use spite_api::TimeRange;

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
    ui.horizontal(|ui| {
        ui.label(RichText::new("Home").size(24.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Refresh").clicked() && state.app.auth.connected {
                state.loading_home = true;
                reqs.push(UiRequest::LoadHome);
            }
        });
    });
    ui.add_space(8.0);

    if !state.app.auth.connected {
        empty_box(
            ui,
            "You are not signed in to Spotify yet. Open Setup Wizard or Settings to sign in.",
        );
        return;
    }

    if state.loading_home && !state.home_loaded {
        ui.label(RichText::new("Loading your dashboard…").color(DARK.text_muted));
        return;
    }

    egui::ScrollArea::vertical().show(ui, |ui| {
        // Quick Playlists
        section_heading(ui, "Quick Playlists");
        if state.home.quick_playlists.is_empty() {
            empty_box(ui, "No playlists yet.");
        } else {
            let pls = state.home.quick_playlists.clone();
            ui.horizontal_wrapped(|ui| {
                for pl in pls.iter().take(6) {
                    playlist_card(ui, pl, state, covers, reqs);
                }
            });
        }
        ui.add_space(16.0);

        // Top Tracks with range switcher
        ui.horizontal(|ui| {
            section_heading(ui, "Your Top Tracks");
            ui.add_space(12.0);
            for (range, label) in [
                (TimeRange::ShortTerm, "4 Weeks"),
                (TimeRange::MediumTerm, "6 Months"),
                (TimeRange::LongTerm, "All Time"),
            ] {
                if ui
                    .selectable_label(state.top_tracks_range == range, label)
                    .clicked()
                {
                    state.top_tracks_range = range;
                    reqs.push(UiRequest::LoadTopTracks(range));
                }
            }
        });
        if state.home.top_tracks.is_empty() {
            empty_box(ui, "No top tracks returned for this range.");
        } else {
            let tracks = state.home.top_tracks.clone();
            for (idx, tr) in tracks.iter().take(8).enumerate() {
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
        ui.add_space(16.0);

        // Recently Played
        section_heading(ui, "Recently Played");
        if state.home.recently_played.is_empty() {
            empty_box(ui, "No recently played history yet.");
        } else {
            let recent = state.home.recently_played.clone();
            for tr in recent.iter().take(8) {
                track_row(ui, tr, state, covers, reqs, TrackRowOptions::default());
                ui.add_space(4.0);
            }
        }
        ui.add_space(16.0);

        // Saved Albums
        section_heading(ui, "Saved Albums");
        if state.home.saved_albums.is_empty() {
            empty_box(ui, "No saved albums yet.");
        } else {
            let albums = state.home.saved_albums.clone();
            ui.horizontal_wrapped(|ui| {
                for album in albums.iter().take(8) {
                    album_card(ui, album, state, covers, reqs);
                }
            });
        }
        ui.add_space(16.0);

        // Top Artists
        section_heading(ui, "Top Artists");
        let artists = state.home.top_artists.clone();
        ui.horizontal_wrapped(|ui| {
            for artist in artists.iter().take(8) {
                egui::Frame::NONE
                    .fill(DARK.surface)
                    .stroke(egui::Stroke::new(1.0, DARK.border))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(132.0);
                        if draw_cover(ui, covers, &artist.image_url, 112.0, 56).clicked() {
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
    });
}
