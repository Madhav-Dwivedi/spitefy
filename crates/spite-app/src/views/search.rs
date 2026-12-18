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
    ui.label(fonts::rich_bold("Search", 24.0, tokens.text));
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(&mut state.search_input)
                .desired_width(380.0)
                .hint_text("Search tracks, albums, artists, or playlists…"),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (controls::primary_btn(ui, "Search", tokens).clicked() || enter)
            && !state.search_input.trim().is_empty()
        {
            state.loading_search = true;
            reqs.push(UiRequest::Search(state.search_input.trim().to_owned()));
        }
        if state.loading_search {
            ui.spinner();
            ui.label(fonts::rich_regular("Searching…", 12.5, tokens.text_muted));
        }
    });
    ui.add_space(14.0);

    if !state.app.auth.connected {
        controls::empty_box(ui, "Sign in with Spotify to search the catalog.", tokens);
        return;
    }

    if state.search.query.is_empty() {
        controls::empty_box(
            ui,
            "Type a query above or press Ctrl+K to search Spotify tracks, albums, artists, and playlists.",
            tokens,
        );
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("search_scroll")
        .show(ui, |ui| {
            if !state.search.tracks.is_empty() {
                controls::section_heading(ui, "Tracks", tokens);
                let tracks = state.search.tracks.clone();
                for (idx, tr) in tracks.iter().enumerate() {
                    controls::track_row(ui, idx, tr, state, covers, tokens, reqs, None);
                    ui.add_space(4.0);
                }
                ui.add_space(18.0);
            }

            if !state.search.albums.is_empty() {
                controls::section_heading(ui, "Albums", tokens);
                let albums = state.search.albums.clone();
                controls::card_grid(ui, &albums, 168.0, 240.0, 14.0, |ui, _, album, w| {
                    controls::album_card(ui, album, w, state, covers, tokens, reqs);
                });
                ui.add_space(18.0);
            }

            if !state.search.artists.is_empty() {
                controls::section_heading(ui, "Artists", tokens);
                let artists = state.search.artists.clone();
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
                ui.add_space(18.0);
            }

            if !state.search.playlists.is_empty() {
                controls::section_heading(ui, "Playlists", tokens);
                let pls = state.search.playlists.clone();
                controls::card_grid(ui, &pls, 168.0, 236.0, 14.0, |ui, _, pl, w| {
                    controls::playlist_card(ui, pl, w, state, covers, tokens, reqs);
                });
                ui.add_space(16.0);
            }
        });
}
