use egui::RichText;
use spite_core::TrackRef;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::state::{Route, UiState};
use crate::theme::DARK;
use crate::views::widgets::{
    TrackRowOptions, album_card, card_frame, empty_box, section_heading, track_row,
};

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Discover").size(24.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Refresh").clicked() {
                state.loading_discover = true;
                reqs.push(UiRequest::LoadDiscover {
                    fresh_days: state.fresh_days,
                });
            }
        });
    });
    ui.label(
        RichText::new("Followed-artist release radar + open ListenBrainz fresh releases & artist radio")
            .size(12.5)
            .color(DARK.text_secondary),
    );
    ui.add_space(10.0);

    egui::ScrollArea::vertical().show(ui, |ui| {
        // Artist Radio Generator
        card_frame(ui, |ui| {
            ui.label(RichText::new("ListenBrainz Artist Radio").size(15.0).strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut state.radio_seed_input)
                        .desired_width(260.0)
                        .hint_text("Enter artist name (e.g. Linkin Park)"),
                );
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button("Generate Radio").clicked() || enter)
                    && !state.radio_seed_input.trim().is_empty()
                {
                    state.loading_radio = true;
                    reqs.push(UiRequest::LoadArtistRadio(
                        state.radio_seed_input.trim().to_owned(),
                    ));
                }
                if state.loading_radio {
                    ui.label(RichText::new("Resolving radio tracks…").color(DARK.text_muted));
                }
            });

            if let Some(radio) = state.artist_radio.clone() {
                ui.add_space(8.0);
                if !radio.similar_artists.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Similar:").size(12.0).color(DARK.text_muted));
                        for s in radio.similar_artists.iter().take(8) {
                            if ui.small_button(&s.name).clicked() {
                                state.radio_seed_input = s.name.clone();
                                state.loading_radio = true;
                                reqs.push(UiRequest::LoadArtistRadio(s.name.clone()));
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
                for t in &radio.tracks {
                    let tr = TrackRef::from_api_track(t);
                    track_row(ui, &tr, state, covers, reqs, TrackRowOptions::default());
                    ui.add_space(3.0);
                }
            }
        });

        ui.add_space(16.0);

        // Followed-Artist Release Radar
        section_heading(ui, "Followed-Artist Release Radar");
        if !state.app.auth.connected {
            empty_box(ui, "Sign in with Spotify to load your followed-artist release radar.");
        } else if state.loading_discover && !state.discover_loaded {
            ui.label(RichText::new("Loading release radar…").color(DARK.text_muted));
        } else if state.discover.release_radar.is_empty() {
            empty_box(ui, "No releases cached yet. Follow artists on Spotify or refresh.");
        } else {
            let radar = state.discover.release_radar.clone();
            ui.horizontal_wrapped(|ui| {
                for album in radar.iter().take(12) {
                    album_card(ui, album, state, covers, reqs);
                }
            });
        }

        ui.add_space(16.0);

        // ListenBrainz Fresh Releases
        ui.horizontal(|ui| {
            section_heading(ui, "Fresh Releases (ListenBrainz)");
            ui.add_space(10.0);
            for days in [7_u16, 14, 30] {
                if ui
                    .selectable_label(state.fresh_days == days, format!("{days}d"))
                    .clicked()
                {
                    state.fresh_days = days;
                    state.loading_discover = true;
                    reqs.push(UiRequest::LoadDiscover { fresh_days: days });
                }
            }
        });
        if state.discover.fresh_releases.is_empty() {
            empty_box(ui, "Click Refresh to fetch fresh releases from ListenBrainz.");
        } else {
            let fresh = state.discover.fresh_releases.clone();
            for item in &fresh {
                egui::Frame::NONE
                    .fill(DARK.surface)
                    .stroke(egui::Stroke::new(1.0, DARK.border))
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(&item.release.release_name)
                                        .color(DARK.text_primary)
                                        .strong(),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {}",
                                        item.release.artist_credit_name,
                                        item.release.release_date
                                    ))
                                    .size(12.0)
                                    .color(DARK.text_secondary),
                                );
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if let Some(ref alb) = item.spotify_album {
                                    if ui.small_button("Play").clicked() {
                                        reqs.push(UiRequest::PlayUri(alb.uri.clone()));
                                    }
                                    if ui.small_button("Open Album").clicked() {
                                        state.loading_detail = true;
                                        state.navigate(Route::Album(alb.id.clone()));
                                        reqs.push(UiRequest::LoadAlbum(alb.id.clone()));
                                    }
                                } else if ui.small_button("Find on Spotify").clicked() {
                                    let q = format!(
                                        "{} {}",
                                        item.release.artist_credit_name, item.release.release_name
                                    );
                                    state.search_input = q.clone();
                                    state.loading_search = true;
                                    state.navigate(Route::Search);
                                    reqs.push(UiRequest::Search(q));
                                }
                            });
                        });
                    });
                ui.add_space(4.0);
            }
        }

        ui.add_space(16.0);

        // Genre Exploration Shelves
        section_heading(ui, "Explore Genres");
        let shelves = state.discover.genre_shelves.clone();
        ui.horizontal_wrapped(|ui| {
            for shelf in shelves {
                if ui.button(&shelf.label).clicked() {
                    state.search_input = shelf.query.clone();
                    state.loading_search = true;
                    state.navigate(Route::Search);
                    reqs.push(UiRequest::Search(shelf.query));
                }
            }
        });
    });
}
