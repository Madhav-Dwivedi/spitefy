use std::path::PathBuf;

use egui::vec2;
use spite_core::{TrackRef, TrackSource};

use crate::bridge::UiRequest;
use crate::controls;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{Route, UiState};
use crate::theme::ThemeTokens;

pub fn draw_playlist(
    ui: &mut egui::Ui,
    playlist_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(pl) = state
        .playlist_detail
        .clone()
        .filter(|p| p.id == playlist_id)
    else {
        if state.loading_detail {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(fonts::rich_regular(
                    "Loading playlist…",
                    13.0,
                    tokens.text_muted,
                ));
            });
        } else {
            controls::empty_box(ui, "Playlist could not be loaded.", tokens);
            ui.add_space(8.0);
            if controls::secondary_btn(ui, "Retry", tokens).clicked() {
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
        controls::cover_box(ui, covers, &cover_url, vec2(176.0, 176.0), 10, tokens);
        ui.add_space(18.0);
        ui.vertical(|ui| {
            ui.label(fonts::rich_semibold("Playlist", 12.0, tokens.text_muted));
            ui.label(fonts::rich_bold(&pl.name, 28.0, tokens.text));
            if let Some(ref desc) = pl.description
                && !desc.is_empty()
            {
                ui.label(fonts::rich_regular(desc, 13.0, tokens.text_muted));
            }
            let owner = pl.owner.display_name.as_deref().unwrap_or(&pl.owner.id);
            ui.label(fonts::rich_regular(
                format!("{} · {} tracks", owner, pl.total_items()),
                12.5,
                tokens.text_faint,
            ));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if controls::primary_btn(ui, "Play", tokens).clicked() {
                    reqs.push(UiRequest::PlayUri(pl.uri.clone()));
                }
                if controls::secondary_btn(ui, "Edit Details", tokens).clicked() {
                    state.edit_playlist_name = pl.name.clone();
                    state.edit_playlist_desc = pl.description.clone().unwrap_or_default();
                    state.edit_playlist_public = pl.public.unwrap_or(false);
                    state.edit_playlist_open = !state.edit_playlist_open;
                }
                if controls::secondary_btn(ui, "Refresh", tokens).clicked() {
                    state.loading_detail = true;
                    reqs.push(UiRequest::LoadPlaylist(pl.id.clone()));
                }
            });
        });
    });

    if state.edit_playlist_open {
        ui.add_space(12.0);
        controls::card_frame(ui, tokens, |ui| {
            ui.label(fonts::rich_semibold(
                "Edit Playlist Details",
                14.5,
                tokens.text,
            ));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(fonts::rich_regular("Name:", 12.5, tokens.text_muted));
                ui.text_edit_singleline(&mut state.edit_playlist_name);
            });
            ui.horizontal(|ui| {
                ui.label(fonts::rich_regular("Description:", 12.5, tokens.text_muted));
                ui.text_edit_singleline(&mut state.edit_playlist_desc);
            });
            ui.checkbox(&mut state.edit_playlist_public, "Public playlist");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if controls::primary_btn(ui, "Save", tokens).clicked()
                    && !state.edit_playlist_name.trim().is_empty()
                {
                    reqs.push(UiRequest::UpdatePlaylistDetails {
                        id: pl.id.clone(),
                        name: Some(state.edit_playlist_name.trim().to_owned()),
                        description: Some(state.edit_playlist_desc.clone()),
                        public: Some(state.edit_playlist_public),
                    });
                    state.edit_playlist_open = false;
                }
                if controls::secondary_btn(ui, "Cancel", tokens).clicked() {
                    state.edit_playlist_open = false;
                }
            });
        });
    }

    ui.add_space(14.0);
    ui.separator();
    ui.add_space(8.0);

    egui::ScrollArea::vertical()
        .id_salt(("playlist_detail_scroll", playlist_id))
        .show(ui, |ui| {
            let items = pl.item_list();
            if items.is_empty() {
                controls::empty_box(
                    ui,
                    "No playlist items available (or this editorial playlist omits track listings).",
                    tokens,
                );
                return;
            }
            for (idx, item) in items.iter().enumerate() {
                if let Some(t) = item.track() {
                    let tr = TrackRef::from_api_track(t);
                    controls::track_row(
                        ui,
                        idx,
                        &tr,
                        state,
                        covers,
                        tokens,
                        reqs,
                        Some((
                            pl.id.as_str(),
                            (!pl.snapshot_id.is_empty()).then_some(pl.snapshot_id.as_str()),
                        )),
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
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(album) = state.album_detail.clone().filter(|a| a.id == album_id) else {
        if state.loading_detail {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(fonts::rich_regular(
                    "Loading album…",
                    13.0,
                    tokens.text_muted,
                ));
            });
        } else {
            controls::empty_box(ui, "Album could not be loaded.", tokens);
        }
        return;
    };

    let cover_url = album
        .images
        .first()
        .map(|i| i.url.clone())
        .unwrap_or_default();

    ui.horizontal(|ui| {
        controls::cover_box(ui, covers, &cover_url, vec2(176.0, 176.0), 10, tokens);
        ui.add_space(18.0);
        ui.vertical(|ui| {
            let kind = title_case(&album.album_type);
            ui.label(fonts::rich_semibold(kind, 12.0, tokens.text_muted));
            ui.label(fonts::rich_bold(&album.name, 28.0, tokens.text));
            ui.horizontal_wrapped(|ui| {
                for (i, artist) in album.artists.iter().enumerate() {
                    if i > 0 {
                        ui.label(fonts::rich_regular(",", 13.0, tokens.text_muted));
                    }
                    if !artist.id.is_empty() {
                        if controls::link_label(ui, &artist.name, tokens.text, 13.5).clicked() {
                            state.loading_detail = true;
                            state.navigate(Route::Artist(artist.id.clone()));
                            reqs.push(UiRequest::LoadArtist(artist.id.clone()));
                        }
                    } else {
                        ui.label(fonts::rich_regular(&artist.name, 13.5, tokens.text));
                    }
                }
            });
            ui.label(fonts::rich_regular(
                format!(
                    "{} · {} tracks{}",
                    album.release_date,
                    album.total_tracks,
                    album
                        .label
                        .as_deref()
                        .map(|l| format!(" · {l}"))
                        .unwrap_or_default()
                ),
                12.5,
                tokens.text_faint,
            ));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if controls::primary_btn(ui, "Play Album", tokens).clicked() {
                    reqs.push(UiRequest::PlayUri(album.uri.clone()));
                }
                let save_lbl = if state.album_saved {
                    "Saved to Library"
                } else {
                    "Save Album"
                };
                if controls::secondary_btn(ui, save_lbl, tokens).clicked() {
                    reqs.push(UiRequest::ToggleSaveAlbum(album.id.clone()));
                }
            });
        });
    });

    ui.add_space(14.0);
    ui.separator();
    ui.add_space(8.0);

    egui::ScrollArea::vertical()
        .id_salt(("album_detail_scroll", album_id))
        .show(ui, |ui| {
            let Some(ref paging) = album.tracks else {
                controls::empty_box(ui, "No track listing available.", tokens);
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
                controls::track_row(ui, idx, &tr, state, covers, tokens, reqs, None);
                ui.add_space(4.0);
            }
        });
}

pub fn draw_artist(
    ui: &mut egui::Ui,
    artist_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(detail) = state
        .artist_detail
        .clone()
        .filter(|d| d.artist.id == artist_id)
    else {
        if state.loading_detail {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(fonts::rich_regular(
                    "Loading artist…",
                    13.0,
                    tokens.text_muted,
                ));
            });
        } else {
            controls::empty_box(ui, "Artist could not be loaded.", tokens);
        }
        return;
    };

    ui.horizontal(|ui| {
        controls::cover_box(
            ui,
            covers,
            &detail.artist.image_url,
            vec2(168.0, 168.0),
            84,
            tokens,
        );
        ui.add_space(18.0);
        ui.vertical(|ui| {
            ui.label(fonts::rich_semibold("Artist", 12.0, tokens.text_muted));
            ui.label(fonts::rich_bold(&detail.artist.name, 30.0, tokens.text));
            if !detail.artist.genres.is_empty() {
                ui.label(fonts::rich_regular(
                    detail.artist.genres.join(" · "),
                    12.5,
                    tokens.text_muted,
                ));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if controls::primary_btn(ui, "Play Artist", tokens).clicked() {
                    reqs.push(UiRequest::PlayUri(detail.artist.uri.clone()));
                }
                let follow_lbl = if detail.following {
                    "Following"
                } else {
                    "Follow"
                };
                if controls::secondary_btn(ui, follow_lbl, tokens).clicked() {
                    reqs.push(UiRequest::ToggleFollowArtist(detail.artist.id.clone()));
                }
                if controls::secondary_btn(ui, "Artist Radio", tokens).clicked() {
                    state.radio_seed_input = detail.artist.name.clone();
                    state.loading_radio = true;
                    state.navigate(Route::Discover);
                    reqs.push(UiRequest::LoadArtistRadio(detail.artist.name.clone()));
                }
            });
        });
    });

    ui.add_space(16.0);
    egui::ScrollArea::vertical()
        .id_salt(("artist_detail_scroll", artist_id))
        .show(ui, |ui| {
            controls::section_heading(ui, "Popular Tracks", tokens);
            if detail.top_tracks.is_empty() {
                controls::empty_box(ui, "No top tracks found for this artist.", tokens);
            } else {
                for (idx, tr) in detail.top_tracks.iter().enumerate() {
                    controls::track_row(ui, idx, tr, state, covers, tokens, reqs, None);
                    ui.add_space(4.0);
                }
            }
            ui.add_space(20.0);

            controls::section_heading(ui, "Releases", tokens);
            if detail.albums.is_empty() {
                controls::empty_box(ui, "No releases returned.", tokens);
            } else {
                controls::card_grid(ui, &detail.albums, 168.0, 240.0, 14.0, |ui, _, album, w| {
                    controls::album_card(ui, album, w, state, covers, tokens, reqs);
                });
            }
            ui.add_space(16.0);
        });
}

fn title_case(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
