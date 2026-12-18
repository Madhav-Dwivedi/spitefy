//! Discover view: ListenBrainz Artist Radio, Release Radar, Fresh Releases, and Genres.

use egui::{Color32, CornerRadius, Frame, Margin, Stroke, Ui, vec2};
use spite_core::TrackRef;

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

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(fonts::rich_bold("Discover", 26.0, theme::text()));
            ui.label(fonts::rich_regular(
                "Followed-artist release radar and ListenBrainz fresh releases & artist radio",
                13.0,
                theme::text_dim(),
            ));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::secondary_btn(ui, "Refresh").clicked() {
                state.loading_discover = true;
                reqs.push(UiRequest::LoadDiscover {
                    fresh_days: state.fresh_days,
                });
            }
        });
    });
    ui.add_space(16.0);

    // 1. ListenBrainz Artist Radio generator
    let a0 = arrive::step(ui, entered, now, 0);
    if a0.alpha > 0.01 {
        Frame::NONE
            .fill(theme::glass(0.05))
            .stroke(Stroke::new(1.0, theme::glass(0.09)))
            .corner_radius(CornerRadius::same(theme::panel_radius()))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.label(fonts::rich_semibold(
                    "ListenBrainz Artist Radio",
                    16.0,
                    theme::text(),
                ));
                ui.add_space(8.0);
                widgets::row_wrapped_centered(ui, 36.0, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    let edit = widgets::text_input(
                        ui,
                        &mut state.radio_seed_input,
                        300.0,
                        "Enter artist name (e.g. Linkin Park)…",
                    );
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (widgets::primary_btn(ui, "Generate Radio", accent).clicked() || enter)
                        && !state.radio_seed_input.trim().is_empty()
                    {
                        state.loading_radio = true;
                        reqs.push(UiRequest::LoadArtistRadio(
                            state.radio_seed_input.trim().to_owned(),
                        ));
                    }
                    if state.loading_radio {
                        ui.add_space(4.0);
                        let r = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover()).0;
                        widgets::paint_loader(ui, r.center(), 7.0, accent);
                        ui.label(fonts::rich_regular(
                            "Resolving radio tracks…",
                            12.5,
                            theme::text_dim(),
                        ));
                    }
                });

                if let Some(radio) = state.artist_radio.clone() {
                    ui.add_space(12.0);
                    if !radio.similar_artists.is_empty() {
                        widgets::row_wrapped_centered(ui, 30.0, |ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                            ui.label(fonts::rich_regular("Similar:", 12.5, theme::text_dim()));
                            for s in radio.similar_artists.iter().take(10) {
                                if widgets::chip(ui, &s.name, false, accent).clicked() {
                                    state.radio_seed_input = s.name.clone();
                                    state.loading_radio = true;
                                    reqs.push(UiRequest::LoadArtistRadio(s.name.clone()));
                                }
                            }
                        });
                        ui.add_space(10.0);
                    }
                    let row_w = ui.available_width();
                    let cur_uri = state
                        .app
                        .playback
                        .current_track
                        .as_ref()
                        .map(|t| t.uri.clone())
                        .unwrap_or_default();
                    for (idx, t) in radio.tracks.iter().enumerate() {
                        let tr = TrackRef::from_api_track(t);
                        let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
                        let row = widgets::track_row(
                            ui,
                            covers,
                            ("radio", idx, &tr.uri),
                            row_w,
                            Some(idx),
                            &tr.cover_url,
                            &tr.name,
                            &tr.artist_line(),
                            (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
                            tr.duration_ms,
                            tr.uri == cur_uri,
                            is_saved,
                            accent,
                            true,
                        );
                        if row.play {
                            reqs.push(UiRequest::PlayUri(tr.uri.clone()));
                        } else if row.toggle_save && !tr.id.is_empty() {
                            reqs.push(UiRequest::ToggleSaveTrack(tr.id.clone()));
                        } else if row.artist_clicked
                            && let Some(aid) = tr.artist_ids.first().filter(|s| !s.is_empty())
                        {
                            state.loading_detail = true;
                            state.navigate(Route::Artist(aid.clone()));
                            reqs.push(UiRequest::LoadArtist(aid.clone()));
                        } else if row.album_clicked && !tr.album_id.is_empty() {
                            state.loading_detail = true;
                            state.navigate(Route::Album(tr.album_id.clone()));
                            reqs.push(UiRequest::LoadAlbum(tr.album_id.clone()));
                        } else if row.menu {
                            let pos = row
                                .menu_pos
                                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                                .unwrap_or(row.rect.center());
                            state.open_context_menu(
                                ui.ctx(),
                                pos,
                                ContextMenuTarget::Track {
                                    track: tr,
                                    playlist_ctx: None,
                                },
                            );
                        }
                    }
                }
            });
    }
    ui.add_space(24.0);

    // 2. Followed-Artist Release Radar
    let a1 = arrive::step(ui, entered, now, 1);
    if a1.alpha > 0.01 {
        let playing_ctx = state.app.playback.context_uri.clone().unwrap_or_default();
        if !state.app.auth.connected {
            widgets::section_heading(ui, "Followed-Artist Release Radar", None);
            ui.add_space(8.0);
            crate::views::home::empty_panel(
                ui,
                "Sign in with Spotify to load your followed-artist release radar.",
            );
        } else if state.loading_discover && !state.discover_loaded {
            widgets::section_heading(ui, "Followed-Artist Release Radar", None);
            ui.add_space(8.0);
            widgets::row_centered(ui, 24.0, |ui| {
                let r = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover()).0;
                widgets::paint_loader(ui, r.center(), 7.0, accent);
                ui.label(fonts::rich_regular(
                    "Loading release radar…",
                    13.0,
                    theme::text_dim(),
                ));
            });
        } else if state.discover.release_radar.is_empty() {
            widgets::section_heading(ui, "Followed-Artist Release Radar", None);
            ui.add_space(8.0);
            crate::views::home::empty_panel(
                ui,
                "No releases cached yet. Follow artists on Spotify or refresh.",
            );
        } else {
            let radar = state.discover.release_radar.clone();
            widgets::horizontal_shelf(
                ui,
                "discover_release_radar",
                "Followed-Artist Release Radar",
                Some("New drops from artists you follow"),
                242.0,
                |ui| {
                    for alb in radar.iter().take(16) {
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("radar_alb", &alb.id),
                            172.0,
                            &alb.name,
                            &alb.artists.join(", "),
                            &alb.cover_url,
                            false,
                            playing_ctx == alb.uri,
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
        }
    }
    ui.add_space(24.0);

    // 3. ListenBrainz Fresh Releases
    let a2 = arrive::step(ui, entered, now, 2);
    if a2.alpha > 0.01 {
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            widgets::section_heading(ui, "Fresh Releases", Some("Powered by ListenBrainz"));
            ui.add_space(4.0);
            for days in [7_u16, 14, 30] {
                if widgets::chip(ui, &format!("{days}d"), state.fresh_days == days, accent).clicked()
                {
                    state.fresh_days = days;
                    state.loading_discover = true;
                    reqs.push(UiRequest::LoadDiscover { fresh_days: days });
                }
            }
        });
        ui.add_space(10.0);

        if state.discover.fresh_releases.is_empty() {
            crate::views::home::empty_panel(
                ui,
                "Click Refresh to fetch fresh releases from ListenBrainz.",
            );
        } else {
            let fresh = state.discover.fresh_releases.clone();
            for item in &fresh {
                Frame::NONE
                    .fill(theme::glass(0.04))
                    .stroke(Stroke::new(1.0, theme::glass(0.07)))
                    .corner_radius(CornerRadius::same(theme::panel_radius()))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        widgets::row_centered(ui, 40.0, |ui| {
                            ui.vertical(|ui| {
                                ui.label(fonts::rich_semibold(
                                    &item.release.release_name,
                                    14.0,
                                    theme::text(),
                                ));
                                ui.label(fonts::rich_regular(
                                    format!(
                                        "{} · {}",
                                        item.release.artist_credit_name, item.release.release_date
                                    ),
                                    12.5,
                                    theme::text_dim(),
                                ));
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    ui.spacing_mut().interact_size.y = 34.0;
                                    if let Some(ref alb) = item.spotify_album {
                                        if widgets::primary_btn(ui, "Play", accent).clicked() {
                                            reqs.push(UiRequest::PlayUri(alb.uri.clone()));
                                        }
                                        if widgets::secondary_btn(ui, "Open Album").clicked() {
                                            state.loading_detail = true;
                                            state.navigate(Route::Album(alb.id.clone()));
                                            reqs.push(UiRequest::LoadAlbum(alb.id.clone()));
                                        }
                                    } else if widgets::secondary_btn(ui, "Find on Spotify").clicked()
                                    {
                                        let q = format!(
                                            "{} {}",
                                            item.release.artist_credit_name,
                                            item.release.release_name
                                        );
                                        state.search_input = q.clone();
                                        state.title_search_input = q.clone();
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
    }
    ui.add_space(24.0);

    // 4. Explore Genres
    let a3 = arrive::step(ui, entered, now, 3);
    if a3.alpha > 0.01 && !state.discover.genre_shelves.is_empty() {
        widgets::section_heading(ui, "Explore Genres", Some("Quick catalog searches"));
        ui.add_space(10.0);
        let shelves = state.discover.genre_shelves.clone();
        widgets::row_wrapped_centered(ui, 30.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for shelf in &shelves {
                if widgets::chip(ui, &shelf.label, false, accent).clicked() {
                    state.search_input = shelf.query.clone();
                    state.title_search_input = shelf.query.clone();
                    state.loading_search = true;
                    state.navigate(Route::Search);
                    reqs.push(UiRequest::Search(shelf.query.clone()));
                }
            }
        });
        ui.add_space(16.0);
    }
}
