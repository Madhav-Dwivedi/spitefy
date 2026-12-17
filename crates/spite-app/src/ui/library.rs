use egui::{ScrollArea, Ui, vec2};
use spite_visuals::theme::ThemeTokens;

use crate::images::CoverCache;

use super::browse::{self, CardClick};
use super::controls;
use super::fonts;
use super::icons::Icon;
use super::state::{AppData, LibraryTab, Route, UiAction, playlist_cover_url};

pub fn draw(
    ui: &mut Ui,
    tab: LibraryTab,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        ui.label(fonts::rich_semibold("Library", 26.0, tokens.text));

        if let Some(next_tab) = controls::segmented_control(
            ui,
            &[
                (LibraryTab::Playlists, "Playlists"),
                (LibraryTab::LikedSongs, "Liked Songs"),
                (LibraryTab::Artists, "Artists"),
                (LibraryTab::LocalFiles, "Local Files"),
            ],
            tab,
            tokens,
        ) {
            actions.push(UiAction::Navigate(Route::Library(next_tab)));
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if controls::icon_btn(
                ui,
                Icon::Refresh,
                15.0,
                vec2(30.0, 30.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                8.0,
                "Refresh library",
            )
            .clicked()
            {
                actions.push(UiAction::RefreshLibrary);
            }
        });
    });
    ui.add_space(18.0);

    match tab {
        LibraryTab::Playlists => draw_playlists_tab(ui, data, covers, tokens, actions),
        LibraryTab::LikedSongs => draw_liked_tab(ui, data, covers, tokens, actions),
        LibraryTab::Artists => draw_artists_tab(ui, data, covers, tokens, actions),
        LibraryTab::LocalFiles => browse::draw_local_files_body(ui, data, covers, tokens, actions),
    }
}

fn draw_playlists_tab(
    ui: &mut Ui,
    data: &AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    let playlists = data.flattened_playlists();
    if data.playlist_tree_loading && playlists.is_empty() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(fonts::rich_regular("Loading playlists", 13.0, tokens.text_muted));
        });
        return;
    }
    if let Some(err) = &data.playlist_tree_error {
        ui.label(fonts::rich_regular(err, 13.0, tokens.danger));
        return;
    }
    if playlists.is_empty() {
        ui.label(fonts::rich_regular("No playlists in your library yet", 13.0, tokens.text_muted));
        return;
    }

    ScrollArea::vertical()
        .id_salt("library_playlists_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
                for pl in &playlists {
                    let cover = playlist_cover_url(pl);
                    let sub = if pl.owner.is_empty() {
                        "Playlist".to_owned()
                    } else {
                        pl.owner.clone()
                    };
                    match browse::media_card_action(ui, cover, &pl.name, &sub, 8.0, true, covers, tokens) {
                        CardClick::Play => actions.push(UiAction::PlayPlaylistById {
                            id: pl.id.clone(),
                            shuffle: false,
                        }),
                        CardClick::Open => actions.push(UiAction::Navigate(Route::Playlist(pl.id.clone()))),
                        CardClick::None => {}
                    }
                }
            });
        });
}

fn draw_liked_tab(
    ui: &mut Ui,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if !data.liked_tracks.is_empty() {
            if controls::accent_play_btn(ui, "Play", tokens).clicked() {
                actions.push(UiAction::PlayQueue {
                    tracks: data.liked_tracks.clone(),
                    index: 0,
                    context: "liked".to_owned(),
                });
            }
            if controls::secondary_btn(ui, Some(Icon::Shuffle), "Shuffle", tokens).clicked() {
                actions.push(UiAction::SetShuffle(true));
                actions.push(UiAction::PlayQueue {
                    tracks: data.liked_tracks.clone(),
                    index: 0,
                    context: "liked".to_owned(),
                });
            }
        }
        if data.liked_next_cursor.is_some()
            && !data.liked_loading
            && controls::secondary_btn(ui, None, "Load more", tokens).clicked()
        {
            actions.push(UiAction::LoadMoreLikedSongs);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(fonts::rich_mono(
                format!("{} loaded tracks", data.liked_tracks.len()),
                12.0,
                tokens.text_muted,
            ));
        });
    });
    ui.add_space(14.0);

    browse::draw_liked_songs_body(ui, data, covers, tokens, actions);
}

fn draw_artists_tab(
    ui: &mut Ui,
    data: &AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    if data.followed_artists_loading && data.followed_artists.is_empty() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(fonts::rich_regular("Loading followed artists", 13.0, tokens.text_muted));
        });
        return;
    }
    if let Some(err) = &data.followed_artists_error {
        ui.label(fonts::rich_regular(err, 13.0, tokens.danger));
        return;
    }
    if data.followed_artists.is_empty() {
        ui.label(fonts::rich_regular("No followed artists found", 13.0, tokens.text_muted));
        return;
    }

    ScrollArea::vertical()
        .id_salt("library_artists_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
                for artist in &data.followed_artists {
                    if browse::media_card_action(
                        ui,
                        &artist.cover_url,
                        &artist.name,
                        "Artist",
                        74.0,
                        false,
                        covers,
                        tokens,
                    ) == CardClick::Open
                    {
                        actions.push(UiAction::Navigate(Route::Artist(artist.id.clone())));
                    }
                }
            });
        });
}
