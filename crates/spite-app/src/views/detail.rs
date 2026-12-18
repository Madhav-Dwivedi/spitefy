use std::path::PathBuf;

use egui::RichText;
use spite_core::{TrackRef, TrackSource};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::state::{Route, UiState};
use crate::theme::{DARK, accent_button, draw_cover};
use crate::views::widgets::{TrackRowOptions, album_card, card_frame, empty_box, section_heading, track_row};

pub fn draw_playlist(
    ui: &mut egui::Ui,
    playlist_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(pl) = state.playlist_detail.clone().filter(|p| p.id == playlist_id) else {
        if state.loading_detail {
            ui.label(RichText::new("Loading playlist…").color(DARK.text_muted));
        } else {
            empty_box(ui, "Playlist could not be loaded.");
            if ui.button("Retry").clicked() {
                state.loading_detail = true;
                reqs.push(UiRequest::LoadPlaylist(playlist_id.to_owned()));
            }
        }
        return;
    };

    let cover_url = pl
        .images
        .as_ref()
        .and_then(|imgs| imgs.first())
        .map(|i| i.url.clone())
        .unwrap_or_default();

    ui.horizontal(|ui| {
        draw_cover(ui, covers, &cover_url, 128.0, 8);
        ui.add_space(14.0);
        ui.vertical(|ui| {
            ui.label(RichText::new("PLAYLIST").size(11.0).color(DARK.text_muted).strong());
            ui.label(RichText::new(&pl.name).size(26.0).strong());
            if let Some(ref desc) = pl.description
                && !desc.is_empty()
            {
                ui.label(RichText::new(desc).size(12.5).color(DARK.text_secondary));
            }
            let owner = pl.owner.display_name.as_deref().unwrap_or(&pl.owner.id);
            ui.label(
                RichText::new(format!("{} · {} tracks", owner, pl.total_items()))
                    .size(12.5)
                    .color(DARK.text_secondary),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if accent_button(ui, "▶ Play").clicked() {
                    reqs.push(UiRequest::PlayUri(pl.uri.clone()));
                }
                if ui.button("Edit Details").clicked() {
                    state.edit_playlist_name = pl.name.clone();
                    state.edit_playlist_desc = pl.description.clone().unwrap_or_default();
                    state.edit_playlist_public = pl.public.unwrap_or(false);
                    state.edit_playlist_open = !state.edit_playlist_open;
                }
                if ui.button("Refresh").clicked() {
                    state.loading_detail = true;
                    reqs.push(UiRequest::LoadPlaylist(pl.id.clone()));
                }
            });
        });
    });

    if state.edit_playlist_open {
        ui.add_space(10.0);
        card_frame(ui, |ui| {
            ui.label(RichText::new("Edit Playlist Details").strong());
            ui.horizontal(|ui| {
                ui.label("Name:");
                ui.text_edit_singleline(&mut state.edit_playlist_name);
            });
            ui.horizontal(|ui| {
                ui.label("Description:");
                ui.text_edit_singleline(&mut state.edit_playlist_desc);
            });
            ui.checkbox(&mut state.edit_playlist_public, "Public playlist");
            ui.horizontal(|ui| {
                if accent_button(ui, "Save").clicked() && !state.edit_playlist_name.trim().is_empty()
                {
                    reqs.push(UiRequest::UpdatePlaylistDetails {
                        id: pl.id.clone(),
                        name: Some(state.edit_playlist_name.trim().to_owned()),
                        description: Some(state.edit_playlist_desc.clone()),
                        public: Some(state.edit_playlist_public),
                    });
                    state.edit_playlist_open = false;
                }
                if ui.button("Cancel").clicked() {
                    state.edit_playlist_open = false;
                }
            });
        });
    }

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(6.0);

    egui::ScrollArea::vertical().show(ui, |ui| {
        let items = pl.item_list();
        if items.is_empty() {
            empty_box(
                ui,
                "No playlist items available (or this editorial playlist omits track listings).",
            );
            return;
        }
        for (idx, item) in items.iter().enumerate() {
            if let Some(t) = item.track() {
                let tr = TrackRef::from_api_track(t);
                track_row(
                    ui,
                    &tr,
                    state,
                    covers,
                    reqs,
                    TrackRowOptions {
                        index: Some(idx),
                        remove_from_playlist: Some((&pl.id, &pl.snapshot_id)),
                        ..Default::default()
                    },
                );
                ui.add_space(4.0);
            }
        }
    });
}

pub fn draw_album(
    ui: &mut egui::Ui,
    album_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(album) = state.album_detail.clone().filter(|a| a.id == album_id) else {
        if state.loading_detail {
            ui.label(RichText::new("Loading album…").color(DARK.text_muted));
        } else {
            empty_box(ui, "Album could not be loaded.");
        }
        return;
    };

    let cover_url = album
        .images
        .first()
        .map(|i| i.url.clone())
        .unwrap_or_default();

    ui.horizontal(|ui| {
        draw_cover(ui, covers, &cover_url, 128.0, 8);
        ui.add_space(14.0);
        ui.vertical(|ui| {
            ui.label(
                RichText::new(album.album_type.to_uppercase())
                    .size(11.0)
                    .color(DARK.text_muted)
                    .strong(),
            );
            ui.label(RichText::new(&album.name).size(26.0).strong());
            ui.horizontal_wrapped(|ui| {
                for (i, artist) in album.artists.iter().enumerate() {
                    if i > 0 {
                        ui.label(RichText::new(",").color(DARK.text_secondary));
                    }
                    if !artist.id.is_empty() {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(&artist.name)
                                        .size(13.0)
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
                    } else {
                        ui.label(&artist.name);
                    }
                }
            });
            ui.label(
                RichText::new(format!(
                    "{} · {} tracks{}",
                    album.release_date,
                    album.total_tracks,
                    album
                        .label
                        .as_deref()
                        .map(|l| format!(" · {l}"))
                        .unwrap_or_default()
                ))
                .size(12.0)
                .color(DARK.text_secondary),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if accent_button(ui, "▶ Play Album").clicked() {
                    reqs.push(UiRequest::PlayUri(album.uri.clone()));
                }
                let save_lbl = if state.album_saved {
                    "♥ Saved"
                } else {
                    "♡ Save Album"
                };
                if ui.button(save_lbl).clicked() {
                    reqs.push(UiRequest::ToggleSaveAlbum(album.id.clone()));
                }
            });
        });
    });

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(6.0);

    egui::ScrollArea::vertical().show(ui, |ui| {
        let Some(ref paging) = album.tracks else {
            empty_box(ui, "No track listing available.");
            return;
        };
        for (idx, st) in paging.items.iter().enumerate() {
            let tr = TrackRef {
                id: st.id.clone(),
                uri: st.uri.clone(),
                name: st.name.clone(),
                artists: st.artists.iter().map(|a| a.name.clone()).collect(),
                artist_ids: st.artists.iter().map(|a| a.id.clone()).collect(),
                album_id: album.id.clone(),
                album_name: album.name.clone(),
                cover_url: cover_url.clone(),
                duration_ms: st.duration_ms,
                explicit: st.explicit,
                source: if st.is_local {
                    TrackSource::Local(PathBuf::new())
                } else {
                    TrackSource::Spotify
                },
            };
            track_row(
                ui,
                &tr,
                state,
                covers,
                reqs,
                TrackRowOptions {
                    index: Some(idx),
                    show_album: false,
                    show_cover: false,
                    remove_from_playlist: None,
                },
            );
            ui.add_space(4.0);
        }
    });
}

pub fn draw_artist(
    ui: &mut egui::Ui,
    artist_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(detail) = state
        .artist_detail
        .clone()
        .filter(|d| d.artist.id == artist_id)
    else {
        if state.loading_detail {
            ui.label(RichText::new("Loading artist…").color(DARK.text_muted));
        } else {
            empty_box(ui, "Artist could not be loaded.");
        }
        return;
    };

    ui.horizontal(|ui| {
        draw_cover(ui, covers, &detail.artist.image_url, 120.0, 60);
        ui.add_space(14.0);
        ui.vertical(|ui| {
            ui.label(RichText::new("ARTIST").size(11.0).color(DARK.text_muted).strong());
            ui.label(RichText::new(&detail.artist.name).size(28.0).strong());
            if !detail.artist.genres.is_empty() {
                ui.label(
                    RichText::new(detail.artist.genres.join(" · "))
                        .size(12.0)
                        .color(DARK.text_secondary),
                );
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if accent_button(ui, "▶ Play Artist").clicked() {
                    reqs.push(UiRequest::PlayUri(detail.artist.uri.clone()));
                }
                let follow_lbl = if detail.following {
                    "Following ✓"
                } else {
                    "Follow"
                };
                if ui.button(follow_lbl).clicked() {
                    reqs.push(UiRequest::ToggleFollowArtist(detail.artist.id.clone()));
                }
                if ui.button("Start Artist Radio").clicked() {
                    state.radio_seed_input = detail.artist.name.clone();
                    state.loading_radio = true;
                    state.navigate(Route::Discover);
                    reqs.push(UiRequest::LoadArtistRadio(detail.artist.name.clone()));
                }
            });
        });
    });

    ui.add_space(14.0);
    egui::ScrollArea::vertical().show(ui, |ui| {
        section_heading(ui, "Popular Tracks");
        if detail.top_tracks.is_empty() {
            empty_box(ui, "No top tracks found for this artist.");
        } else {
            for (idx, tr) in detail.top_tracks.iter().enumerate() {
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

        section_heading(ui, "Releases");
        if detail.albums.is_empty() {
            empty_box(ui, "No releases returned.");
        } else {
            ui.horizontal_wrapped(|ui| {
                for album in &detail.albums {
                    album_card(ui, album, state, covers, reqs);
                }
            });
        }
    });
}
