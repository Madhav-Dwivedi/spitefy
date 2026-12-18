use crate::bridge::UiRequest;
use crate::controls;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{LibraryTab, UiState};
use crate::theme::ThemeTokens;

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    ui.horizontal(|ui| {
        ui.label(fonts::rich_bold("Your Library", 24.0, tokens.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if state.app.auth.connected {
                if controls::secondary_btn(ui, "Refresh", tokens).clicked() {
                    state.loading_library = true;
                    reqs.push(UiRequest::LoadLibrary);
                }
                if controls::primary_btn(ui, "+ New Playlist", tokens).clicked() {
                    state.new_playlist_name.clear();
                    state.new_playlist_desc.clear();
                    state.new_playlist_public = false;
                    state.create_playlist_open = true;
                }
            }
        });
    });
    ui.add_space(10.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (tab, label) in [
            (LibraryTab::Playlists, "Playlists"),
            (LibraryTab::SavedTracks, "Liked Songs"),
            (LibraryTab::SavedAlbums, "Albums"),
            (LibraryTab::FollowedArtists, "Artists"),
        ] {
            if controls::pill_tab(ui, label, state.library_tab == tab, tokens).clicked() {
                state.library_tab = tab;
            }
        }
    });
    ui.add_space(14.0);

    if !state.app.auth.connected {
        controls::empty_box(ui, "Sign in with Spotify to view your library.", tokens);
        return;
    }
    if state.loading_library && !state.library_loaded {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(fonts::rich_regular(
                "Loading your library…",
                13.0,
                tokens.text_muted,
            ));
        });
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("library_scroll")
        .show(ui, |ui| match state.library_tab {
            LibraryTab::Playlists => {
                if state.library.playlists.is_empty() {
                    controls::empty_box(ui, "No playlists found.", tokens);
                    return;
                }
                let pls = state.library.playlists.clone();
                controls::card_grid(ui, &pls, 168.0, 236.0, 14.0, |ui, _, pl, w| {
                    controls::playlist_card(ui, pl, w, state, covers, tokens, reqs);
                });
            }
            LibraryTab::SavedTracks => {
                if state.library.saved_tracks.is_empty() {
                    controls::empty_box(ui, "No saved tracks found.", tokens);
                    return;
                }
                let tracks = state.library.saved_tracks.clone();
                for (idx, tr) in tracks.iter().enumerate() {
                    controls::track_row(ui, idx, tr, state, covers, tokens, reqs, None);
                    ui.add_space(4.0);
                }
            }
            LibraryTab::SavedAlbums => {
                if state.library.saved_albums.is_empty() {
                    controls::empty_box(ui, "No saved albums found.", tokens);
                    return;
                }
                let albums = state.library.saved_albums.clone();
                controls::card_grid(ui, &albums, 168.0, 240.0, 14.0, |ui, _, alb, w| {
                    controls::album_card(ui, alb, w, state, covers, tokens, reqs);
                });
            }
            LibraryTab::FollowedArtists => {
                if state.library.followed_artists.is_empty() {
                    controls::empty_box(ui, "No followed artists found.", tokens);
                    return;
                }
                let artists = state.library.followed_artists.clone();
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
        });
}
