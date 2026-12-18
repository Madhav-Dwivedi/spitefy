//! Home view matching `ytm-rs` borderless shelf and Quick Picks rhythm.

use egui::{Color32, CornerRadius, Frame, Margin, Stroke, Ui, vec2};
use spite_api::TimeRange;
use spite_core::{AlbumSummary, PersonalMix, PlaybackStatus, PlaylistSummary, TrackRef};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, Route, UiState};
use crate::theme;
use crate::views::{arrive, widgets};

pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let now = state.last_frame;
    let entered = state.page_changed_secs;

    // Compact top header row
    widgets::row_centered(ui, 34.0, |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.label(fonts::rich_bold("Home", 22.0, theme::text()));
        if state.app.auth.connected {
            let who = state
                .app
                .auth
                .display_name
                .as_deref()
                .or(state.app.auth.user_id.as_deref())
                .unwrap_or("Spotify Listener");
            ui.label(fonts::rich_regular(
                format!("Welcome back, {who}"),
                12.5,
                theme::text_dim(),
            ));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if state.app.auth.connected {
                if widgets::secondary_btn(ui, "Refresh").clicked() {
                    state.loading_home = true;
                    reqs.push(UiRequest::LoadHome(state.top_tracks_range));
                }
            } else if widgets::primary_btn(ui, "Open Setup", accent).clicked() {
                state.navigate(Route::Setup);
            }
        });
    });
    ui.add_space(10.0);

    if !state.app.auth.connected {
        empty_panel(
            ui,
            "You are not signed in to Spotify yet. Open Setup Wizard or Settings to connect your Spotify Personal-tier app.",
        );
        return;
    }

    if state.loading_home && !state.home_loaded {
        widgets::row_centered(ui, 24.0, |ui| {
            let r = ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover()).0;
            widgets::paint_loader(ui, r.center(), 8.0, accent);
            ui.add_space(6.0);
            ui.label(fonts::rich_regular(
                "Loading your Spotify dashboard…",
                13.5,
                theme::text_dim(),
            ));
        });
        return;
    }

    let playing_ctx = state.app.playback.context_uri.clone().unwrap_or_default();
    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };

    // Section 0: Recently Played Playlists shelf
    let a0 = arrive::step(ui, entered, now, 0);
    if a0.alpha > 0.01 {
        let all_pls = &state.home.quick_playlists;
        let pls: Vec<PlaylistSummary> = all_pls
            .iter()
            .filter(|pl| widgets::matches_filter(&filter, &[&pl.name, &pl.owner_name]))
            .take(16)
            .cloned()
            .collect();
        if all_pls.is_empty() {
            widgets::section_heading(
                ui,
                "Recently Played Playlists",
                Some("Playlists from your listening history"),
            );
            ui.add_space(6.0);
            empty_panel(
                ui,
                "No recently played playlists yet. Play any playlist to see it here!",
            );
        } else if pls.is_empty() {
            widgets::section_heading(ui, "Recently Played Playlists", Some("Jump back in"));
            ui.add_space(6.0);
            empty_panel(
                ui,
                &format!("No Recently Played Playlists match \"{filter}\"."),
            );
        } else {
            widgets::horizontal_shelf(
                ui,
                "home_quick_playlists",
                "Recently Played Playlists",
                Some("Jump back in"),
                192.0,
                |ui| {
                    for pl in &pls {
                        let is_playing = playing_ctx == pl.uri;
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("home_pl", &pl.id),
                            148.0,
                            &pl.name,
                            &format!("{} tracks", pl.track_count),
                            &pl.cover_url,
                            false,
                            is_playing,
                            accent,
                        );
                        if card.play {
                            reqs.push(UiRequest::PlayUri(pl.uri.clone()));
                        } else if card.open {
                            state.loading_detail = true;
                            state.navigate(Route::Playlist(pl.id.clone()));
                            reqs.push(UiRequest::LoadPlaylist(pl.id.clone()));
                        } else if card.menu {
                            let pos = card
                                .menu_pos
                                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                                .unwrap_or(ui.cursor().min);
                            state.open_context_menu(
                                ui.ctx(),
                                pos,
                                ContextMenuTarget::Playlist(pl.clone()),
                            );
                        }
                    }
                },
            );
        }
    }
    ui.add_space(16.0);

    // Section 0b: Personalized "Made For You" mixes (Daylist, Daily Mix, On Repeat, Repeat Rewind)
    let made_mixes = state.home.made_for_you.clone();
    draw_made_for_you_shelf(
        ui,
        &made_mixes,
        state.made_for_you_loading,
        &filter,
        state,
        covers,
        "home_made_for_you",
        accent,
        reqs,
    );
    ui.add_space(16.0);

    // Section 1: Quick Picks / Recently Played (3-4 column compact horizontal-paging grid)
    let a1 = arrive::step(ui, entered, now, 1);
    if a1.alpha > 0.01 {
        let recent = state.home.recently_played.clone();
        if recent.is_empty() {
            widgets::section_heading(ui, "Quick Picks", Some("Recently played on Spotify"));
            ui.add_space(6.0);
            empty_panel(ui, "No recently played tracks yet.");
        } else {
            let filtered: Vec<TrackRef> = recent
                .into_iter()
                .filter(|t| {
                    widgets::matches_filter(&filter, &[&t.name, &t.artist_line(), &t.album_name])
                })
                .collect();
            if filtered.is_empty() {
                widgets::section_heading(ui, "Quick Picks", Some("Recently played on Spotify"));
                ui.add_space(6.0);
                empty_panel(ui, &format!("No Quick Picks match \"{filter}\"."));
            } else {
                draw_song_grid(
                    ui,
                    &filtered,
                    24,
                    "home_recent",
                    "Quick Picks",
                    Some("Recently played on Spotify"),
                    &current_uri,
                    state,
                    covers,
                    accent,
                    reqs,
                    |_| {},
                );
            }
        }
    }
    ui.add_space(16.0);

    // Section 2: Top Tracks with inline range chips
    let a2 = arrive::step(ui, entered, now, 2);
    if a2.alpha > 0.01 {
        let top_tracks = state.home.top_tracks.clone();
        let filtered: Vec<TrackRef> = top_tracks
            .iter()
            .filter(|t| {
                widgets::matches_filter(&filter, &[&t.name, &t.artist_line(), &t.album_name])
            })
            .cloned()
            .collect();
        if top_tracks.is_empty() || filtered.is_empty() {
            widgets::row_wrapped_centered(ui, 34.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                widgets::section_heading(ui, "Your Top Tracks", None);
                ui.add_space(4.0);
                for (range, label) in [
                    (TimeRange::ShortTerm, "4 Weeks"),
                    (TimeRange::MediumTerm, "6 Months"),
                    (TimeRange::LongTerm, "All Time"),
                ] {
                    if widgets::chip(ui, label, state.top_tracks_range == range, accent).clicked() {
                        state.top_tracks_range = range;
                        reqs.push(UiRequest::LoadTopTracks(range));
                    }
                }
            });
            ui.add_space(6.0);
            if top_tracks.is_empty() {
                empty_panel(ui, "No top tracks returned for this range.");
            } else {
                empty_panel(ui, &format!("No Top Tracks match \"{filter}\"."));
            }
        } else {
            let mut next_range = None;
            let active_range = state.top_tracks_range;
            draw_song_grid(
                ui,
                &filtered,
                24,
                "home_top",
                "Your Top Tracks",
                None,
                &current_uri,
                state,
                covers,
                accent,
                reqs,
                |ui| {
                    ui.add_space(4.0);
                    for (range, label) in [
                        (TimeRange::ShortTerm, "4 Weeks"),
                        (TimeRange::MediumTerm, "6 Months"),
                        (TimeRange::LongTerm, "All Time"),
                    ] {
                        if widgets::chip(ui, label, active_range == range, accent).clicked() {
                            next_range = Some(range);
                        }
                    }
                },
            );
            if let Some(range) = next_range {
                state.top_tracks_range = range;
                reqs.push(UiRequest::LoadTopTracks(range));
            }
        }
    }
    ui.add_space(16.0);

    // Section 3: Personalized cached "More Like [Seed]" Discovery Mix
    let a3 = arrive::step(ui, entered, now, 3);
    if a3.alpha > 0.01 {
        let mix_opt = state.home.home_mix.clone();
        match mix_opt {
            Some(mix) if !mix.tracks.is_empty() => {
                let filtered: Vec<TrackRef> = mix
                    .tracks
                    .iter()
                    .filter(|t| {
                        widgets::matches_filter(
                            &filter,
                            &[&t.name, &t.artist_line(), &t.album_name],
                        )
                    })
                    .cloned()
                    .collect();
                let heading = format!("More Like {}", mix.seed_artist);
                let subtitle = if mix.quota_limited {
                    "Cached mix (Spotify quota paused)"
                } else if mix.cached_only {
                    "Cached mix from your history"
                } else {
                    mix.source.label()
                };
                if filtered.is_empty() {
                    widgets::section_heading(ui, &heading, Some(subtitle));
                    ui.add_space(6.0);
                    empty_panel(ui, &format!("No {heading} tracks match \"{filter}\"."));
                } else {
                    let mut trigger_refresh = false;
                    let is_loading = state.home_mix_loading;
                    draw_song_grid(
                        ui,
                        &filtered,
                        24,
                        "home_discovery_mix",
                        &heading,
                        Some(subtitle),
                        &current_uri,
                        state,
                        covers,
                        accent,
                        reqs,
                        |ui| {
                            ui.add_space(6.0);
                            if is_loading {
                                let r = ui
                                    .allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover())
                                    .0;
                                widgets::paint_loader(ui, r.center(), 7.0, accent);
                            } else if widgets::secondary_btn(ui, "Refresh Mix").clicked() {
                                trigger_refresh = true;
                            }
                        },
                    );
                    if trigger_refresh {
                        state.home_mix_loading = true;
                        reqs.push(UiRequest::RefreshHomeMix);
                    }
                }
            }
            _ => {
                widgets::section_heading(
                    ui,
                    "More Like Your Listening",
                    Some("Hybrid ListenBrainz + Last.fm mix"),
                );
                ui.add_space(6.0);
                Frame::NONE
                    .fill(theme::glass(0.04))
                    .stroke(Stroke::new(1.0, theme::glass(0.08)))
                    .corner_radius(CornerRadius::same(theme::panel_radius()))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        widgets::row_wrapped_centered(ui, 34.0, |ui| {
                            ui.spacing_mut().item_spacing = vec2(10.0, 6.0);
                            ui.label(fonts::rich_regular(
                                "Build a personalized 'More Like' mix from your recent listening.",
                                13.0,
                                theme::text_dim(),
                            ));
                            if state.home_mix_loading {
                                let r = ui
                                    .allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover())
                                    .0;
                                widgets::paint_loader(ui, r.center(), 7.0, accent);
                            } else if widgets::primary_btn(ui, "Build Mix", accent).clicked() {
                                state.home_mix_loading = true;
                                reqs.push(UiRequest::RefreshHomeMix);
                            }
                        });
                    });
            }
        }
    }
    ui.add_space(16.0);

    // Section 4: Saved Albums shelf
    let a4 = arrive::step(ui, entered, now, 4);
    if a4.alpha > 0.01 && !state.home.saved_albums.is_empty() {
        let albums: Vec<AlbumSummary> = state
            .home
            .saved_albums
            .iter()
            .filter(|alb| widgets::matches_filter(&filter, &[&alb.name, &alb.artists.join(" ")]))
            .take(16)
            .cloned()
            .collect();
        if albums.is_empty() {
            widgets::section_heading(ui, "Saved Albums", Some("From your library"));
            ui.add_space(6.0);
            empty_panel(ui, &format!("No Saved Albums match \"{filter}\"."));
            ui.add_space(16.0);
        } else {
            widgets::horizontal_shelf(
                ui,
                "home_saved_albums",
                "Saved Albums",
                Some("From your library"),
                192.0,
                |ui| {
                    for alb in &albums {
                        let is_playing = playing_ctx == alb.uri;
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("home_alb", &alb.id),
                            148.0,
                            &alb.name,
                            &alb.artists.join(", "),
                            &alb.cover_url,
                            false,
                            is_playing,
                            accent,
                        );
                        if card.play {
                            reqs.push(UiRequest::PlayUri(alb.uri.clone()));
                        } else if card.open {
                            state.loading_detail = true;
                            state.navigate(Route::Album(alb.id.clone()));
                            reqs.push(UiRequest::LoadAlbum(alb.id.clone()));
                        } else if card.menu {
                            let pos = card
                                .menu_pos
                                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                                .unwrap_or(ui.cursor().min);
                            state.open_context_menu(
                                ui.ctx(),
                                pos,
                                ContextMenuTarget::Album(alb.clone()),
                            );
                        }
                    }
                },
            );
            ui.add_space(16.0);
        }
    }

    // Section 5: Top Artists circular shelf
    let a5 = arrive::step(ui, entered, now, 5);
    if a5.alpha > 0.01 && !state.home.top_artists.is_empty() {
        let artists: Vec<_> = state
            .home
            .top_artists
            .iter()
            .filter(|a| widgets::matches_filter(&filter, &[&a.name]))
            .take(12)
            .cloned()
            .collect();
        if artists.is_empty() {
            widgets::section_heading(ui, "Top Artists", Some("Your heavy rotation"));
            ui.add_space(6.0);
            empty_panel(ui, &format!("No Top Artists match \"{filter}\"."));
            ui.add_space(12.0);
        } else {
            widgets::horizontal_shelf(
                ui,
                "home_top_artists",
                "Top Artists",
                Some("Your heavy rotation"),
                180.0,
                |ui| {
                    for artist in &artists {
                        let is_playing = playing_ctx == artist.uri;
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("home_art", &artist.id),
                            136.0,
                            &artist.name,
                            "Artist",
                            &artist.image_url,
                            true,
                            is_playing,
                            accent,
                        );
                        if card.play {
                            reqs.push(UiRequest::PlayUri(artist.uri.clone()));
                        } else if card.open {
                            state.loading_detail = true;
                            state.navigate(Route::Artist(artist.id.clone()));
                            reqs.push(UiRequest::LoadArtist(artist.id.clone()));
                        } else if card.menu {
                            let pos = card
                                .menu_pos
                                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                                .unwrap_or(ui.cursor().min);
                            state.open_context_menu(
                                ui.ctx(),
                                pos,
                                ContextMenuTarget::Artist(artist.clone()),
                            );
                        }
                    }
                },
            );
            ui.add_space(12.0);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_song_grid(
    ui: &mut Ui,
    tracks: &[TrackRef],
    limit: usize,
    salt: &str,
    title: &str,
    subtitle: Option<&str>,
    current_uri: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
    header_extra: impl FnOnce(&mut Ui),
) {
    const ROWS_PER_COL: usize = 4;
    let items: Vec<&TrackRef> = tracks.iter().take(limit).collect();
    if items.is_empty() {
        return;
    }
    let uris: Vec<String> = items.iter().map(|t| t.uri.clone()).collect();
    widgets::song_grid_shelf(
        ui,
        salt,
        title,
        subtitle,
        ROWS_PER_COL,
        items.len(),
        header_extra,
        |ui, col_idx, col_w| {
            let start = col_idx * ROWS_PER_COL;
            let end = (start + ROWS_PER_COL).min(items.len());
            for (offset, tr) in items[start..end].iter().enumerate() {
                handle_compact_track_row(
                    ui,
                    tr,
                    start + offset,
                    &uris,
                    salt,
                    col_w,
                    current_uri,
                    state,
                    covers,
                    accent,
                    reqs,
                );
            }
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn handle_compact_track_row(
    ui: &mut Ui,
    tr: &TrackRef,
    idx: usize,
    uris: &[String],
    salt: &str,
    width: f32,
    current_uri: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let is_cur = tr.uri == current_uri;
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
    let row = widgets::compact_track_row(
        ui,
        covers,
        (salt, idx, &tr.uri),
        width,
        &tr.cover_url,
        &tr.name,
        &tr.artist_line(),
        is_cur,
        is_playing,
        is_saved,
        accent,
    );
    if row.play {
        if is_cur {
            if is_playing {
                reqs.push(UiRequest::Pause);
            } else {
                reqs.push(UiRequest::Play);
            }
        } else {
            reqs.push(UiRequest::PlayTrackList {
                uris: uris.to_vec(),
                start_index: idx,
            });
        }
    } else if row.toggle_save && !tr.id.is_empty() {
        reqs.push(UiRequest::ToggleSaveTrack(tr.id.clone()));
    } else if row.artist_clicked
        && let Some(aid) = tr.artist_ids.first().filter(|s| !s.is_empty())
    {
        state.loading_detail = true;
        state.navigate(Route::Artist(aid.clone()));
        reqs.push(UiRequest::LoadArtist(aid.clone()));
    } else if row.menu {
        let pos = row
            .menu_pos
            .or_else(|| ui.input(|i| i.pointer.latest_pos()))
            .unwrap_or(row.rect.center());
        state.open_context_menu(
            ui.ctx(),
            pos,
            ContextMenuTarget::Track {
                track: tr.clone(),
                playlist_ctx: None,
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_made_for_you_shelf(
    ui: &mut Ui,
    mixes: &[PersonalMix],
    loading: bool,
    filter: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    salt: &str,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let filtered: Vec<&PersonalMix> = mixes
        .iter()
        .filter(|m| widgets::matches_filter(filter, &[&m.title, &m.subtitle, &m.description]))
        .collect();

    if mixes.is_empty() {
        widgets::section_heading(
            ui,
            "Made For You",
            Some("Daylist & Daily Mixes tailored from your listening"),
        );
        ui.add_space(6.0);
        if loading {
            widgets::row_centered(ui, 24.0, |ui| {
                let r = ui
                    .allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover())
                    .0;
                widgets::paint_loader(ui, r.center(), 7.0, accent);
                ui.label(fonts::rich_regular(
                    "Building your personalized mixes…",
                    13.0,
                    theme::text_dim(),
                ));
            });
        } else {
            Frame::NONE
                .fill(theme::glass(0.04))
                .stroke(Stroke::new(1.0, theme::glass(0.08)))
                .corner_radius(CornerRadius::same(theme::panel_radius()))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    widgets::row_wrapped_centered(ui, 34.0, |ui| {
                        ui.spacing_mut().item_spacing = vec2(10.0, 6.0);
                        ui.label(fonts::rich_regular(
                            "Generate Daylist, Daily Mixes, On Repeat & Repeat Rewind from your listening history.",
                            13.0,
                            theme::text_dim(),
                        ));
                        if widgets::primary_btn(ui, "Build Mixes", accent).clicked() {
                            state.made_for_you_loading = true;
                            reqs.push(UiRequest::LoadMadeForYou {
                                force_refresh: false,
                            });
                        }
                    });
                });
        }
        return;
    }

    if filtered.is_empty() {
        widgets::section_heading(
            ui,
            "Made For You",
            Some("Daylist & Daily Mixes tailored from your listening"),
        );
        ui.add_space(6.0);
        empty_panel(ui, &format!("No Made For You mixes match \"{filter}\"."));
        return;
    }

    widgets::horizontal_shelf(
        ui,
        salt,
        "Made For You",
        Some("Daylist & Daily Mixes from your listening"),
        192.0,
        |ui| {
            for mix in filtered {
                let art_url = mix.cover_urls.first().map(String::as_str).unwrap_or("");
                let is_playing = !current_uri.is_empty()
                    && mix.tracks.iter().any(|t| t.uri == current_uri);
                let card = widgets::media_card(
                    ui,
                    covers,
                    (salt, &mix.id),
                    148.0,
                    &mix.title,
                    &mix.subtitle,
                    art_url,
                    false,
                    is_playing,
                    accent,
                );
                if card.play && !mix.tracks.is_empty() {
                    let uris: Vec<String> = mix.tracks.iter().map(|t| t.uri.clone()).collect();
                    reqs.push(UiRequest::PlayTrackList {
                        uris,
                        start_index: 0,
                    });
                } else if card.open {
                    state.active_mix = Some(mix.clone());
                    state.navigate(Route::Mix(mix.id.clone()));
                }
            }
        },
    );
}

pub fn empty_panel(ui: &mut Ui, message: &str) {
    Frame::NONE
        .fill(theme::glass(0.04))
        .stroke(Stroke::new(1.0, theme::glass(0.08)))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.label(fonts::rich_regular(message, 13.5, theme::text_dim()));
        });
}
