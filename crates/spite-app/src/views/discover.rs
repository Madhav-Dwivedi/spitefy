use spite_core::TrackRef;

use crate::bridge::UiRequest;
use crate::controls;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{Route, UiState};
use crate::theme::ThemeTokens;

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    ui.horizontal(|ui| {
        ui.label(fonts::rich_bold("Discover", 24.0, tokens.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if controls::secondary_btn(ui, "Refresh", tokens).clicked() {
                state.loading_discover = true;
                reqs.push(UiRequest::LoadDiscover {
                    fresh_days: state.fresh_days,
                });
            }
        });
    });
    ui.label(fonts::rich_regular(
        "Followed-artist release radar and ListenBrainz fresh releases & artist radio",
        12.5,
        tokens.text_muted,
    ));
    ui.add_space(12.0);

    egui::ScrollArea::vertical()
        .id_salt("discover_scroll")
        .show(ui, |ui| {
            // Artist Radio Generator
            controls::card_frame(ui, tokens, |ui| {
                ui.label(fonts::rich_semibold(
                    "ListenBrainz Artist Radio",
                    15.0,
                    tokens.text,
                ));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut state.radio_seed_input)
                            .desired_width(280.0)
                            .hint_text("Enter artist name (e.g. Linkin Park)"),
                    );
                    let enter =
                        edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (controls::primary_btn(ui, "Generate Radio", tokens).clicked() || enter)
                        && !state.radio_seed_input.trim().is_empty()
                    {
                        state.loading_radio = true;
                        reqs.push(UiRequest::LoadArtistRadio(
                            state.radio_seed_input.trim().to_owned(),
                        ));
                    }
                    if state.loading_radio {
                        ui.spinner();
                        ui.label(fonts::rich_regular(
                            "Resolving radio tracks…",
                            12.5,
                            tokens.text_muted,
                        ));
                    }
                });

                if let Some(radio) = state.artist_radio.clone() {
                    ui.add_space(10.0);
                    if !radio.similar_artists.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(fonts::rich_regular(
                                "Similar:",
                                12.0,
                                tokens.text_muted,
                            ));
                            for s in radio.similar_artists.iter().take(8) {
                                if controls::pill_tab(ui, &s.name, false, tokens).clicked() {
                                    state.radio_seed_input = s.name.clone();
                                    state.loading_radio = true;
                                    reqs.push(UiRequest::LoadArtistRadio(s.name.clone()));
                                }
                            }
                        });
                        ui.add_space(8.0);
                    }
                    for (idx, t) in radio.tracks.iter().enumerate() {
                        let tr = TrackRef::from_api_track(t);
                        controls::track_row(ui, idx, &tr, state, covers, tokens, reqs, None);
                        ui.add_space(3.0);
                    }
                }
            });

            ui.add_space(20.0);

            // Followed-Artist Release Radar
            controls::section_heading(ui, "Followed-Artist Release Radar", tokens);
            if !state.app.auth.connected {
                controls::empty_box(
                    ui,
                    "Sign in with Spotify to load your followed-artist release radar.",
                    tokens,
                );
            } else if state.loading_discover && !state.discover_loaded {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(fonts::rich_regular(
                        "Loading release radar…",
                        13.0,
                        tokens.text_muted,
                    ));
                });
            } else if state.discover.release_radar.is_empty() {
                controls::empty_box(
                    ui,
                    "No releases cached yet. Follow artists on Spotify or refresh.",
                    tokens,
                );
            } else {
                let radar: Vec<_> = state
                    .discover
                    .release_radar
                    .iter()
                    .take(12)
                    .cloned()
                    .collect();
                controls::card_grid(ui, &radar, 168.0, 240.0, 14.0, |ui, _, album, w| {
                    controls::album_card(ui, album, w, state, covers, tokens, reqs);
                });
            }

            ui.add_space(20.0);

            // ListenBrainz Fresh Releases
            ui.horizontal(|ui| {
                ui.label(fonts::rich_semibold(
                    "Fresh Releases (ListenBrainz)",
                    16.0,
                    tokens.text,
                ));
                ui.add_space(10.0);
                for days in [7_u16, 14, 30] {
                    if controls::pill_tab(
                        ui,
                        &format!("{days}d"),
                        state.fresh_days == days,
                        tokens,
                    )
                    .clicked()
                    {
                        state.fresh_days = days;
                        state.loading_discover = true;
                        reqs.push(UiRequest::LoadDiscover { fresh_days: days });
                    }
                }
            });
            ui.add_space(6.0);

            if state.discover.fresh_releases.is_empty() {
                controls::empty_box(
                    ui,
                    "Click Refresh to fetch fresh releases from ListenBrainz.",
                    tokens,
                );
            } else {
                let fresh = state.discover.fresh_releases.clone();
                for item in &fresh {
                    controls::card_frame(ui, tokens, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(fonts::rich_semibold(
                                    &item.release.release_name,
                                    13.5,
                                    tokens.text,
                                ));
                                ui.label(fonts::rich_regular(
                                    format!(
                                        "{} · {}",
                                        item.release.artist_credit_name, item.release.release_date
                                    ),
                                    12.0,
                                    tokens.text_muted,
                                ));
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if let Some(ref alb) = item.spotify_album {
                                        if controls::primary_btn(ui, "Play", tokens).clicked() {
                                            reqs.push(UiRequest::PlayUri(alb.uri.clone()));
                                        }
                                        if controls::secondary_btn(ui, "Open Album", tokens)
                                            .clicked()
                                        {
                                            state.loading_detail = true;
                                            state.navigate(Route::Album(alb.id.clone()));
                                            reqs.push(UiRequest::LoadAlbum(alb.id.clone()));
                                        }
                                    } else if controls::secondary_btn(ui, "Find on Spotify", tokens)
                                        .clicked()
                                    {
                                        let q = format!(
                                            "{} {}",
                                            item.release.artist_credit_name,
                                            item.release.release_name
                                        );
                                        state.search_input = q.clone();
                                        state.loading_search = true;
                                        state.navigate(Route::Search);
                                        reqs.push(UiRequest::Search(q));
                                    }
                                },
                            );
                        });
                    });
                    ui.add_space(6.0);
                }
            }

            ui.add_space(20.0);

            // Genre Exploration Shelves
            controls::section_heading(ui, "Explore Genres", tokens);
            let shelves = state.discover.genre_shelves.clone();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for shelf in shelves {
                    if controls::pill_tab(ui, &shelf.label, false, tokens).clicked() {
                        state.search_input = shelf.query.clone();
                        state.loading_search = true;
                        state.navigate(Route::Search);
                        reqs.push(UiRequest::Search(shelf.query));
                    }
                }
            });
            ui.add_space(16.0);
        });
}
