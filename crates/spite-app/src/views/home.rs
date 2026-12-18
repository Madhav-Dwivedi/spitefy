use egui::vec2;
use spite_api::TimeRange;

use crate::bridge::UiRequest;
use crate::controls;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::UiState;
use crate::theme::ThemeTokens;

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    ui.horizontal(|ui| {
        ui.label(fonts::rich_bold("Home", 24.0, tokens.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if state.app.auth.connected && controls::secondary_btn(ui, "Refresh", tokens).clicked() {
                state.loading_home = true;
                reqs.push(UiRequest::LoadHome);
            }
        });
    });
    ui.add_space(10.0);

    if !state.app.auth.connected {
        controls::empty_box(
            ui,
            "You are not signed in to Spotify yet. Open Setup or Settings to sign in.",
            tokens,
        );
        return;
    }

    if state.loading_home && !state.home_loaded {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(fonts::rich_regular(
                "Loading your dashboard…",
                13.0,
                tokens.text_muted,
            ));
        });
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("home_scroll")
        .show(ui, |ui| {
            // Quick Playlists
            controls::section_heading(ui, "Quick Playlists", tokens);
            if state.home.quick_playlists.is_empty() {
                controls::empty_box(ui, "No playlists yet.", tokens);
            } else {
                let pls: Vec<_> = state.home.quick_playlists.iter().take(6).cloned().collect();
                controls::card_grid(ui, &pls, 168.0, 236.0, 14.0, |ui, _, pl, w| {
                    controls::playlist_card(ui, pl, w, state, covers, tokens, reqs);
                });
            }
            ui.add_space(20.0);

            // Top Tracks with range switcher
            ui.horizontal(|ui| {
                ui.label(fonts::rich_semibold("Your Top Tracks", 16.0, tokens.text));
                ui.add_space(10.0);
                for (range, label) in [
                    (TimeRange::ShortTerm, "4 Weeks"),
                    (TimeRange::MediumTerm, "6 Months"),
                    (TimeRange::LongTerm, "All Time"),
                ] {
                    if controls::pill_tab(ui, label, state.top_tracks_range == range, tokens)
                        .clicked()
                    {
                        state.top_tracks_range = range;
                        reqs.push(UiRequest::LoadTopTracks(range));
                    }
                }
            });
            ui.add_space(6.0);
            if state.home.top_tracks.is_empty() {
                controls::empty_box(ui, "No top tracks returned for this range.", tokens);
            } else {
                let tracks = state.home.top_tracks.clone();
                for (idx, tr) in tracks.iter().take(8).enumerate() {
                    controls::track_row(ui, idx, tr, state, covers, tokens, reqs, None);
                    ui.add_space(4.0);
                }
            }
            ui.add_space(20.0);

            // Recently Played
            controls::section_heading(ui, "Recently Played", tokens);
            if state.home.recently_played.is_empty() {
                controls::empty_box(ui, "No recently played history yet.", tokens);
            } else {
                let recent = state.home.recently_played.clone();
                for (idx, tr) in recent.iter().take(8).enumerate() {
                    controls::track_row(ui, idx, tr, state, covers, tokens, reqs, None);
                    ui.add_space(4.0);
                }
            }
            ui.add_space(20.0);

            // Saved Albums
            controls::section_heading(ui, "Saved Albums", tokens);
            if state.home.saved_albums.is_empty() {
                controls::empty_box(ui, "No saved albums yet.", tokens);
            } else {
                let albums: Vec<_> = state.home.saved_albums.iter().take(8).cloned().collect();
                controls::card_grid(ui, &albums, 168.0, 240.0, 14.0, |ui, _, album, w| {
                    controls::album_card(ui, album, w, state, covers, tokens, reqs);
                });
            }
            ui.add_space(20.0);

            // Top Artists
            controls::section_heading(ui, "Top Artists", tokens);
            if state.home.top_artists.is_empty() {
                controls::empty_box(ui, "No top artists yet.", tokens);
            } else {
                let artists: Vec<_> = state.home.top_artists.iter().take(8).cloned().collect();
                controls::card_grid(ui, &artists, 152.0, 204.0, 14.0, |ui, _, artist, w| {
                    controls::artist_card(
                        ui,
                        &artist.id,
                        &artist.name,
                        &artist.image_url,
                        w,
                        state,
                        covers,
                        tokens,
                        reqs,
                    );
                });
            }
            ui.add_space(vec2(0.0, 16.0).y);
        });
}
