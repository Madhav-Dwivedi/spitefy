//! Discover view: Radio Studio, Release Radar, Fresh Releases, Created For You, and Genres.

use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, Stroke, Ui, vec2};
use spite_core::{PlaybackStatus, TrackRef};
use spite_discovery::{DiscoveryPopularity, FlowMode, RadioSeed};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, RadioSeedKind, Route, SettingsCategory, UiState};
use crate::theme;
use crate::views::{arrive, widgets};

pub fn start_radio(
    state: &mut UiState,
    seed: RadioSeed,
    auto_play: bool,
    reqs: &mut Vec<UiRequest>,
) {
    match &seed {
        RadioSeed::Artist { name } => {
            state.radio_seed_kind = RadioSeedKind::Artist;
            state.radio_seed_artist = name.clone();
            state.radio_seed_track.clear();
        }
        RadioSeed::Track { name, artist } => {
            state.radio_seed_kind = RadioSeedKind::Track;
            state.radio_seed_track = name.clone();
            state.radio_seed_artist = artist.clone();
        }
    }
    state.radio_generation = state.radio_generation.saturating_add(1);
    let generation = state.radio_generation;
    state.radio_auto_play_gen = auto_play.then_some(generation);
    state.loading_radio = true;
    state.now_playing_open = false;
    state.navigate(Route::Discover);
    let target_bpm = state
        .radio_bpm_input
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && (40.0..=240.0).contains(v));
    reqs.push(UiRequest::BuildRadio {
        generation,
        seed,
        popularity: state.radio_popularity,
        limit: 16,
        flow_mode: state.radio_flow,
        target_energy: state.radio_energy_preset,
        target_valence: state.radio_valence_preset,
        target_bpm,
    });
}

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
                "Hybrid ListenBrainz + Last.fm Radio Studio, release radar, and Created For You mixes",
                13.0,
                theme::text_dim(),
            ));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::secondary_btn(ui, "Refresh").clicked() {
                state.loading_discover = true;
                reqs.push(UiRequest::LoadDiscover {
                    fresh_days: state.fresh_days,
                });
            }
        });
    });
    ui.add_space(16.0);

    // 1. Radio Studio
    let a0 = arrive::step(ui, entered, now, 0);
    if a0.alpha > 0.01 {
        draw_radio_studio(ui, state, covers, accent, reqs);
    }
    ui.add_space(18.0);

    // 2. Made For You (personalized mixes: Daylist, Daily Mix, On Repeat, Repeat Rewind)
    let made_mixes = if !state.discover.made_for_you.is_empty() {
        state.discover.made_for_you.clone()
    } else {
        state.home.made_for_you.clone()
    };
    crate::views::home::draw_made_for_you_shelf(
        ui,
        &made_mixes,
        state.made_for_you_loading,
        "",
        state,
        covers,
        "discover_mfy",
        accent,
        reqs,
    );
    ui.add_space(18.0);

    // 3. Followed-Artist Release Radar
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
                192.0,
                |ui| {
                    for alb in radar.iter().take(16) {
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("radar_alb", &alb.id),
                            148.0,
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
    ui.add_space(18.0);

    // 4. Tailored Fresh Releases (Spotify-playable only)
    let a2 = arrive::step(ui, entered, now, 2);
    if a2.alpha > 0.01 {
        let chip_h = crate::preset::active().app.chip_look.height.max(30.0);
        widgets::row_wrapped_centered(ui, chip_h, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            widgets::section_heading(
                ui,
                "Fresh Releases",
                Some("Tailored to your taste · Available on Spotify"),
            );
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

        let playable_fresh: Vec<_> = state
            .discover
            .fresh_releases
            .iter()
            .filter(|item| item.spotify_album.is_some())
            .cloned()
            .collect();
        if playable_fresh.is_empty() {
            crate::views::home::empty_panel(
                ui,
                "No Spotify-playable tailored fresh releases found for this window. Try 14d or 30d, or click Refresh.",
            );
        } else {
            for item in &playable_fresh {
                let Some(ref alb) = item.spotify_album else {
                    continue;
                };
                let cover_url = alb.images.first().map(|i| i.url.as_str()).unwrap_or("");
                Frame::NONE
                    .fill(theme::glass(0.04))
                    .stroke(Stroke::new(1.0, theme::glass(0.07)))
                    .corner_radius(CornerRadius::same(theme::panel_radius()))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        widgets::row_centered(ui, 44.0, |ui| {
                            let (art_rect, _) =
                                ui.allocate_exact_size(vec2(44.0, 44.0), egui::Sense::hover());
                            widgets::paint_cover(
                                ui,
                                covers,
                                cover_url,
                                art_rect,
                                theme::thumb_radius(),
                                false,
                                0.0,
                                0.0,
                                0.0,
                                Color32::WHITE,
                            );
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.label(fonts::rich_semibold(
                                    &alb.name,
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
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.spacing_mut().interact_size.y = 34.0;
                                if widgets::primary_btn(ui, "Play", accent).clicked() {
                                    reqs.push(UiRequest::PlayUri(alb.uri.clone()));
                                }
                                if widgets::secondary_btn(ui, "Open Album").clicked() {
                                    state.loading_detail = true;
                                    state.navigate(Route::Album(alb.id.clone()));
                                    reqs.push(UiRequest::LoadAlbum(alb.id.clone()));
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }
        }
    }
    ui.add_space(18.0);

    // 4. ListenBrainz Created For You playlists
    let a3 = arrive::step(ui, entered, now, 3);
    if a3.alpha > 0.01 {
        draw_created_for_you(ui, state, covers, accent, reqs);
    }
    ui.add_space(18.0);

    // 5. Explore Genres
    let a4 = arrive::step(ui, entered, now, 4);
    if a4.alpha > 0.01 && !state.discover.genre_shelves.is_empty() {
        widgets::section_heading(ui, "Explore Genres", Some("Quick catalog searches"));
        ui.add_space(10.0);
        let shelves = state.discover.genre_shelves.clone();
        widgets::row_wrapped_centered(ui, 30.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for shelf in &shelves {
                if widgets::chip(ui, &shelf.label, false, accent).clicked() {
                    state.search_input = shelf.query.clone();
                    state.title_search_input = shelf.query.clone();
                    state.active_search_query = shelf.query.clone();
                    state.loading_search = true;
                    state.navigate(Route::Search);
                    reqs.push(UiRequest::Search(shelf.query.clone()));
                }
            }
        });
        ui.add_space(16.0);
    }
}

fn draw_radio_studio(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    Frame::NONE
        .fill(theme::glass(0.05))
        .stroke(Stroke::new(1.0, theme::glass(0.09)))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            let chip_h = crate::preset::active().app.chip_look.height.max(30.0);
            widgets::row_wrapped_centered(ui, chip_h, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                ui.label(fonts::rich_semibold("Radio Studio", 16.0, theme::text()));
                ui.add_space(6.0);
                for (kind, lbl) in [
                    (RadioSeedKind::Artist, "Artist"),
                    (RadioSeedKind::Track, "Song"),
                ] {
                    if widgets::chip(ui, lbl, state.radio_seed_kind == kind, accent).clicked() {
                        state.radio_seed_kind = kind;
                    }
                }
                ui.add_space(6.0);
                for pop in DiscoveryPopularity::ALL {
                    if widgets::chip(ui, pop.label(), state.radio_popularity == pop, accent)
                        .clicked()
                    {
                        state.radio_popularity = pop;
                        state.app.settings.discovery_popularity = pop.key().to_owned();
                        reqs.push(UiRequest::SetDiscoveryPopularity(pop));
                    }
                }
            });
            ui.add_space(10.0);

            widgets::row_wrapped_centered(ui, 34.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                let mut enter = false;
                if state.radio_seed_kind == RadioSeedKind::Track {
                    let edit_t = widgets::text_input(
                        ui,
                        &mut state.radio_seed_track,
                        220.0,
                        "Song title (e.g. Shy Away)…",
                    );
                    enter |= edit_t.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let edit_a = widgets::text_input(
                        ui,
                        &mut state.radio_seed_artist,
                        210.0,
                        "Artist name (e.g. Twenty One Pilots)…",
                    );
                    enter |= edit_a.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                } else {
                    let edit_a = widgets::text_input(
                        ui,
                        &mut state.radio_seed_artist,
                        280.0,
                        "Enter artist name (e.g. Linkin Park)…",
                    );
                    enter |= edit_a.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                }

                let valid = match state.radio_seed_kind {
                    RadioSeedKind::Artist => !state.radio_seed_artist.trim().is_empty(),
                    RadioSeedKind::Track => !state.radio_seed_track.trim().is_empty(),
                };
                if (widgets::primary_btn(ui, "Build Radio", accent).clicked() || enter) && valid {
                    let seed = match state.radio_seed_kind {
                        RadioSeedKind::Artist => RadioSeed::Artist {
                            name: state.radio_seed_artist.trim().to_owned(),
                        },
                        RadioSeedKind::Track => RadioSeed::Track {
                            name: state.radio_seed_track.trim().to_owned(),
                            artist: state.radio_seed_artist.trim().to_owned(),
                        },
                    };
                    start_radio(state, seed, false, reqs);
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
                if widgets::chip(
                    ui,
                    if state.radio_dials_open {
                        "Hide Vibe & Flow"
                    } else {
                        "Vibe & DJ Flow"
                    },
                    state.radio_dials_open || state.radio_flow != FlowMode::Default,
                    accent,
                )
                .clicked()
                {
                    state.radio_dials_open = !state.radio_dials_open;
                }
            });

            if state.radio_dials_open {
                ui.add_space(8.0);
                widgets::row_wrapped_centered(ui, 30.0, |ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    ui.label(fonts::rich_regular("Flow:", 12.5, theme::text_dim()));
                    for mode in FlowMode::ALL {
                        if widgets::chip(ui, mode.label(), state.radio_flow == mode, accent)
                            .clicked()
                        {
                            state.radio_flow = mode;
                        }
                    }
                });
                ui.add_space(6.0);
                widgets::row_wrapped_centered(ui, 30.0, |ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    ui.label(fonts::rich_regular("Energy:", 12.5, theme::text_dim()));
                    for (lbl, val) in [
                        ("Any", None),
                        ("Chill", Some(0.28_f32)),
                        ("Balanced", Some(0.55)),
                        ("High", Some(0.84)),
                    ] {
                        if widgets::chip(ui, lbl, state.radio_energy_preset == val, accent)
                            .clicked()
                        {
                            state.radio_energy_preset = val;
                        }
                    }
                    ui.add_space(8.0);
                    ui.label(fonts::rich_regular("Mood:", 12.5, theme::text_dim()));
                    for (lbl, val) in [
                        ("Any", None),
                        ("Moody", Some(0.25_f32)),
                        ("Neutral", Some(0.55)),
                        ("Upbeat", Some(0.85)),
                    ] {
                        if widgets::chip(ui, lbl, state.radio_valence_preset == val, accent)
                            .clicked()
                        {
                            state.radio_valence_preset = val;
                        }
                    }
                    ui.add_space(8.0);
                    ui.label(fonts::rich_regular("Target BPM:", 12.5, theme::text_dim()));
                    widgets::text_input(ui, &mut state.radio_bpm_input, 72.0, "e.g. 124");
                });
            }

            if let Some(mix) = state.radio_mix.clone() {
                ui.add_space(12.0);
                let tracks: Vec<TrackRef> =
                    mix.tracks.iter().map(TrackRef::from_api_track).collect();
                let uris: Vec<String> = tracks.iter().map(|t| t.uri.clone()).collect();

                widgets::row_wrapped_centered(ui, 34.0, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    ui.label(fonts::rich_semibold(
                        mix.seed.label(),
                        14.5,
                        theme::text(),
                    ));
                    theme::status_pill(ui, mix.source.label(), accent);
                    if mix.flow_mode != FlowMode::Default {
                        theme::status_pill(ui, mix.flow_mode.label(), accent);
                    }
                    if !mix.audio_badges.is_empty() {
                        let sample_badges: Vec<String> = mix
                            .tracks
                            .iter()
                            .filter_map(|t| mix.audio_badges.get(&t.id)?.format_pill())
                            .take(3)
                            .collect();
                        if !sample_badges.is_empty() {
                            ui.label(fonts::rich_regular(
                                sample_badges.join(" · "),
                                11.5,
                                theme::text_faint(),
                            ));
                        }
                    }
                    if mix.quota_limited {
                        theme::status_pill(
                            ui,
                            "Quota Limited",
                            Color32::from_rgb(240, 185, 65),
                        );
                    }
                    if !uris.is_empty() {
                        if widgets::primary_btn(ui, "Play Mix", accent).clicked() {
                            reqs.push(UiRequest::PlayTrackList {
                                uris: uris.clone(),
                                start_index: 0,
                            });
                        }
                        if state.app.auth.connected
                            && widgets::secondary_btn(ui, "Save as Spotify Playlist").clicked()
                        {
                            reqs.push(UiRequest::SaveRadioAsPlaylist {
                                name: format!("spitefy Radio: {}", mix.seed.label()),
                                description: Some(format!(
                                    "Generated in spitefy Radio Studio ({})",
                                    mix.source.label()
                                )),
                                uris: uris.clone(),
                            });
                        }
                    }
                });

                if !mix.similar_artists.is_empty() {
                    ui.add_space(8.0);
                    widgets::row_wrapped_centered(ui, chip_h, |ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        ui.label(fonts::rich_regular("Similar:", 12.5, theme::text_dim()));
                        for s in mix.similar_artists.iter().take(10) {
                            if widgets::chip(ui, &s.name, false, accent).clicked() {
                                start_radio(
                                    state,
                                    RadioSeed::Artist {
                                        name: s.name.clone(),
                                    },
                                    false,
                                    reqs,
                                );
                            }
                        }
                    });
                }

                ui.add_space(10.0);
                if tracks.is_empty() {
                    ui.label(fonts::rich_regular(
                        "No playable Spotify tracks resolved for this seed yet.",
                        13.0,
                        theme::text_dim(),
                    ));
                } else {
                    draw_track_list(ui, state, covers, accent, "radio", tracks, uris, reqs);
                }
            }
        });
}

fn draw_created_for_you(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::section_heading(
        ui,
        "Created For You",
        Some("ListenBrainz weekly personal playlists"),
    );
    ui.add_space(10.0);

    if state.app.settings.listenbrainz_username.trim().is_empty()
        && state.discover.created_for_playlists.is_empty()
    {
        Frame::NONE
            .fill(theme::glass(0.04))
            .stroke(Stroke::new(1.0, theme::glass(0.08)))
            .corner_radius(CornerRadius::same(theme::panel_radius()))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                widgets::row_wrapped_centered(ui, 34.0, |ui| {
                    ui.spacing_mut().item_spacing = vec2(10.0, 6.0);
                    ui.label(fonts::rich_regular(
                        "Set your ListenBrainz username in Settings to import weekly Created For You playlists.",
                        13.0,
                        theme::text_dim(),
                    ));
                    if widgets::secondary_btn(ui, "Configure in Settings").clicked() {
                        state.settings_tab = SettingsCategory::Discovery;
                        state.navigate(Route::Settings);
                    }
                });
            });
        return;
    }

    if state.discover.created_for_playlists.is_empty() {
        crate::views::home::empty_panel(
            ui,
            "No ListenBrainz Created For You playlists found for this username yet.",
        );
        return;
    }

    let playlists = state.discover.created_for_playlists.clone();
    widgets::row_wrapped_centered(ui, 32.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for pl in &playlists {
            let selected = state
                .lb_selected_playlist
                .as_ref()
                .is_some_and(|s| s.identifier == pl.identifier);
            if widgets::chip(ui, &widgets::ellipsis(&pl.title, 34), selected, accent).clicked() {
                state.lb_selected_playlist = Some(pl.clone());
                state.lb_playlist_loading = true;
                reqs.push(UiRequest::LoadListenBrainzPlaylist(pl.clone()));
            }
        }
    });

    if state.lb_playlist_loading {
        ui.add_space(10.0);
        widgets::row_centered(ui, 24.0, |ui| {
            let r = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover()).0;
            widgets::paint_loader(ui, r.center(), 7.0, accent);
            ui.label(fonts::rich_regular(
                "Resolving ListenBrainz playlist tracks…",
                12.5,
                theme::text_dim(),
            ));
        });
    } else if let Some(resolved) = state.lb_playlist_resolved.clone() {
        ui.add_space(12.0);
        let tracks: Vec<TrackRef> = resolved
            .tracks
            .iter()
            .map(TrackRef::from_api_track)
            .collect();
        let uris: Vec<String> = tracks.iter().map(|t| t.uri.clone()).collect();
        Frame::NONE
            .fill(theme::glass(0.04))
            .stroke(Stroke::new(1.0, theme::glass(0.08)))
            .corner_radius(CornerRadius::same(theme::panel_radius()))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                widgets::row_wrapped_centered(ui, 34.0, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    let heading = state
                        .lb_selected_playlist
                        .as_ref()
                        .map(|p| p.title.as_str())
                        .unwrap_or("Resolved Playlist");
                    ui.label(fonts::rich_semibold(heading, 14.5, theme::text()));
                    theme::status_pill(
                        ui,
                        &format!("{} / {} matched", tracks.len(), resolved.raw_tracks.len()),
                        accent,
                    );
                    if resolved.quota_limited {
                        theme::status_pill(
                            ui,
                            "Quota Limited",
                            Color32::from_rgb(240, 185, 65),
                        );
                    }
                    if !uris.is_empty() && widgets::primary_btn(ui, "Play Playlist", accent).clicked()
                    {
                        reqs.push(UiRequest::PlayTrackList {
                            uris: uris.clone(),
                            start_index: 0,
                        });
                    }
                });
                ui.add_space(8.0);
                if tracks.is_empty() {
                    ui.label(fonts::rich_regular(
                        "No playable Spotify matches resolved for this playlist yet.",
                        13.0,
                        theme::text_dim(),
                    ));
                } else {
                    draw_track_list(ui, state, covers, accent, "lb_pl", tracks, uris, reqs);
                }
            });
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_track_list(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    salt: &str,
    tracks: Vec<TrackRef>,
    uris: Vec<String>,
    reqs: &mut Vec<UiRequest>,
) {
    let row_w = ui.available_width();
    let cur_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;

    for (idx, tr) in tracks.into_iter().enumerate() {
        let is_cur = tr.uri == cur_uri;
        let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
        let row = widgets::track_row(
            ui,
            covers,
            (salt, idx, &tr.uri),
            row_w,
            Some(idx),
            &tr.cover_url,
            &tr.name,
            &tr.artist_line(),
            (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
            tr.duration_ms,
            is_cur,
            is_playing,
            is_saved,
            accent,
            true,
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
                    uris: uris.clone(),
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
