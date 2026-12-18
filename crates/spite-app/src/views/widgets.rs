use egui::{Color32, CornerRadius, Margin, RichText, Stroke, Vec2, vec2};
use spite_core::{AlbumSummary, PlaylistSummary, TrackRef};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::state::{Route, UiState};
use crate::theme::{DARK, draw_cover, format_ms};

pub struct TrackRowOptions<'a> {
    pub index: Option<usize>,
    pub show_album: bool,
    pub show_cover: bool,
    pub remove_from_playlist: Option<(&'a str, &'a str)>,
}

impl<'a> Default for TrackRowOptions<'a> {
    fn default() -> Self {
        Self {
            index: None,
            show_album: true,
            show_cover: true,
            remove_from_playlist: None,
        }
    }
}

pub fn track_row(
    ui: &mut egui::Ui,
    track: &TrackRef,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
    opts: TrackRowOptions<'_>,
) {
    let is_playing = state
        .app
        .playback
        .current_track
        .as_ref()
        .is_some_and(|t| t.uri == track.uri);
    let is_saved = !track.id.is_empty() && state.saved_track_ids.contains(&track.id);

    let bg = if is_playing {
        DARK.accent.gamma_multiply(0.14)
    } else {
        DARK.surface
    };

    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(
            1.0,
            if is_playing {
                DARK.accent.gamma_multiply(0.45)
            } else {
                DARK.border
            },
        ))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(idx) = opts.index {
                    ui.add_sized(
                        vec2(26.0, 20.0),
                        egui::Label::new(
                            RichText::new(format!("{}", idx + 1))
                                .size(12.0)
                                .color(if is_playing { DARK.accent } else { DARK.text_muted }),
                        ),
                    );
                }

                if opts.show_cover {
                    if draw_cover(ui, covers, &track.cover_url, 38.0, 4).clicked()
                        && !track.uri.is_empty()
                    {
                        reqs.push(UiRequest::PlayUri(track.uri.clone()));
                    }
                    ui.add_space(4.0);
                }

                ui.vertical(|ui| {
                    ui.set_min_width(180.0);
                    ui.horizontal(|ui| {
                        let title_color = if is_playing {
                            DARK.accent_hover
                        } else {
                            DARK.text_primary
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(&track.name)
                                        .size(13.5)
                                        .color(title_color)
                                        .strong(),
                                )
                                .frame(false),
                            )
                            .clicked()
                            && !track.uri.is_empty()
                        {
                            reqs.push(UiRequest::PlayUri(track.uri.clone()));
                        }
                        if track.explicit {
                            ui.label(RichText::new("E").size(10.0).color(DARK.text_muted));
                        }
                    });

                    ui.horizontal_wrapped(|ui| {
                        if let (Some(name), Some(id)) =
                            (track.artists.first(), track.artist_ids.first())
                            && !id.is_empty()
                        {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(name).size(12.0).color(DARK.text_secondary),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                state.loading_detail = true;
                                state.navigate(Route::Artist(id.clone()));
                                reqs.push(UiRequest::LoadArtist(id.clone()));
                            }
                            if track.artists.len() > 1 {
                                ui.label(
                                    RichText::new(format!(", {}", track.artists[1..].join(", ")))
                                        .size(12.0)
                                        .color(DARK.text_secondary),
                                );
                            }
                        } else {
                            ui.label(
                                RichText::new(track.artist_line())
                                    .size(12.0)
                                    .color(DARK.text_secondary),
                            );
                        }

                        if opts.show_album && !track.album_name.is_empty() {
                            ui.label(RichText::new("·").size(12.0).color(DARK.text_muted));
                            if !track.album_id.is_empty() {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(&track.album_name)
                                                .size(12.0)
                                                .color(DARK.text_muted),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    state.loading_detail = true;
                                    state.navigate(Route::Album(track.album_id.clone()));
                                    reqs.push(UiRequest::LoadAlbum(track.album_id.clone()));
                                }
                            } else {
                                ui.label(
                                    RichText::new(&track.album_name)
                                        .size(12.0)
                                        .color(DARK.text_muted),
                                );
                            }
                        }
                    });
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some((playlist_id, snapshot_id)) = opts.remove_from_playlist {
                        if ui
                            .small_button("Remove")
                            .on_hover_text("Remove from this playlist")
                            .clicked()
                        {
                            reqs.push(UiRequest::RemoveFromPlaylist {
                                playlist_id: playlist_id.to_owned(),
                                track_uri: track.uri.clone(),
                                snapshot_id: (!snapshot_id.is_empty())
                                    .then(|| snapshot_id.to_owned()),
                            });
                        }
                    } else if !track.uri.is_empty() && ui.small_button("+ List").clicked() {
                        state.add_to_playlist_uri = Some(track.uri.clone());
                        if !state.library_loaded {
                            state.loading_library = true;
                            reqs.push(UiRequest::LoadLibrary);
                        }
                    }

                    if !track.id.is_empty() {
                        let heart = if is_saved { "♥" } else { "♡" };
                        let heart_color = if is_saved {
                            DARK.accent
                        } else {
                            DARK.text_secondary
                        };
                        if ui
                            .add(egui::Button::new(RichText::new(heart).color(heart_color)).small())
                            .on_hover_text(if is_saved {
                                "Remove from Liked Songs"
                            } else {
                                "Save to Liked Songs"
                            })
                            .clicked()
                        {
                            reqs.push(UiRequest::ToggleSaveTrack(track.id.clone()));
                        }
                    }

                    if !track.uri.is_empty() && ui.small_button("Queue").clicked() {
                        reqs.push(UiRequest::AddToQueue(track.uri.clone()));
                    }

                    if !track.uri.is_empty() && ui.small_button("Play").clicked() {
                        reqs.push(UiRequest::PlayUri(track.uri.clone()));
                    }

                    ui.label(
                        RichText::new(format_ms(track.duration_ms))
                            .size(12.0)
                            .color(DARK.text_muted),
                    );
                });
            });
        });
}

pub fn album_card(
    ui: &mut egui::Ui,
    album: &AlbumSummary,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    let card_w = 156.0;
    egui::Frame::NONE
        .fill(DARK.surface)
        .stroke(Stroke::new(1.0, DARK.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(card_w);
            if draw_cover(ui, covers, &album.cover_url, card_w, 6).clicked() && !album.id.is_empty()
            {
                state.loading_detail = true;
                state.navigate(Route::Album(album.id.clone()));
                reqs.push(UiRequest::LoadAlbum(album.id.clone()));
            }
            ui.add_space(6.0);
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(&album.name)
                            .size(13.0)
                            .color(DARK.text_primary)
                            .strong(),
                    )
                    .frame(false),
                )
                .clicked()
                && !album.id.is_empty()
            {
                state.loading_detail = true;
                state.navigate(Route::Album(album.id.clone()));
                reqs.push(UiRequest::LoadAlbum(album.id.clone()));
            }
            let artist_str = if album.artists.is_empty() {
                "Unknown Artist".to_owned()
            } else {
                album.artists.join(", ")
            };
            ui.label(
                RichText::new(artist_str)
                    .size(11.5)
                    .color(DARK.text_secondary),
            );
            ui.horizontal(|ui| {
                if !album.release_date.is_empty() {
                    ui.label(
                        RichText::new(&album.release_date)
                            .size(11.0)
                            .color(DARK.text_muted),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !album.uri.is_empty() && ui.small_button("▶").clicked() {
                        reqs.push(UiRequest::PlayUri(album.uri.clone()));
                    }
                });
            });
        });
}

pub fn playlist_card(
    ui: &mut egui::Ui,
    pl: &PlaylistSummary,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    let card_w = 156.0;
    egui::Frame::NONE
        .fill(DARK.surface)
        .stroke(Stroke::new(1.0, DARK.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(card_w);
            if draw_cover(ui, covers, &pl.cover_url, card_w, 6).clicked() {
                state.loading_detail = true;
                state.navigate(Route::Playlist(pl.id.clone()));
                reqs.push(UiRequest::LoadPlaylist(pl.id.clone()));
            }
            ui.add_space(6.0);
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(&pl.name)
                            .size(13.0)
                            .color(DARK.text_primary)
                            .strong(),
                    )
                    .frame(false),
                )
                .clicked()
            {
                state.loading_detail = true;
                state.navigate(Route::Playlist(pl.id.clone()));
                reqs.push(UiRequest::LoadPlaylist(pl.id.clone()));
            }
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} tracks", pl.track_count))
                        .size(11.5)
                        .color(DARK.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("▶").clicked() {
                        reqs.push(UiRequest::PlayUri(pl.uri.clone()));
                    }
                });
            });
        });
}

pub fn section_heading(ui: &mut egui::Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .size(17.0)
            .color(DARK.text_primary)
            .strong(),
    );
    ui.add_space(4.0);
}

pub fn card_frame(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .fill(DARK.surface)
        .stroke(Stroke::new(1.0, DARK.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(14))
        .show(ui, add_contents);
}

pub fn empty_box(ui: &mut egui::Ui, msg: &str) {
    egui::Frame::NONE
        .fill(Color32::from_rgb(20, 20, 26))
        .stroke(Stroke::new(1.0, DARK.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width(Vec2::new(260.0, 0.0).x);
            ui.label(RichText::new(msg).color(DARK.text_secondary));
        });
}
