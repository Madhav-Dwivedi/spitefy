use egui::Context;
use spite_core::{JamRole, PlaybackStatus, PlaybackTarget};

use super::SpiteApp;
use super::mini_player;
use crate::bridge::UiRequest;
use crate::preset;
use crate::state::{DrawerTab, Route};

pub(super) struct QaDriver {
    pub(super) cmd_path: Option<std::path::PathBuf>,
    ack_path: Option<std::path::PathBuf>,
    last_seq: u64,
    pending_ack: Option<u64>,
    settle_frames: u8,
    theme_override: Option<String>,
    appearance_override: Option<String>,
    bar_mode_override: Option<String>,
    jam_mode_override: Option<String>,
    seed_demo_active: bool,
    pub(super) scroll_y: Option<f32>,
}

impl QaDriver {
    pub(super) fn from_env() -> Self {
        Self {
            cmd_path: std::env::var_os("SPITE_QA_CMD_FILE").map(std::path::PathBuf::from),
            ack_path: std::env::var_os("SPITE_QA_ACK_FILE").map(std::path::PathBuf::from),
            last_seq: 0,
            pending_ack: None,
            settle_frames: 0,
            theme_override: None,
            appearance_override: None,
            bar_mode_override: None,
            jam_mode_override: None,
            seed_demo_active: false,
            scroll_y: None,
        }
    }
}

impl SpiteApp {
    pub(super) fn poll_qa(&mut self, ctx: &Context, reqs: &mut Vec<UiRequest>) {
        let Some(cmd_path) = self.qa.cmd_path.as_ref() else {
            return;
        };
        let Ok(raw) = std::fs::read_to_string(cmd_path) else {
            return;
        };
        let trimmed = raw.trim();
        let Some((seq_str, cmds)) = trimmed.split_once('|') else {
            return;
        };
        let Ok(seq) = seq_str.trim().parse::<u64>() else {
            return;
        };
        if seq == 0 || seq == self.qa.last_seq {
            return;
        }
        self.qa.last_seq = seq;

        for token in cmds.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            match token {
                "close" => {
                    self.force_quit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                "seed_demo" => {
                    self.qa.seed_demo_active = true;
                }
                "qa:auth_pending" => {
                    self.state.app.auth.connected = false;
                    self.state.app.auth.authorization_pending = true;
                    self.state.app.auth.authorization_url = Some(
                        "https://accounts.spotify.com/authorize?client_id=0123456789abcdef0123456789abcdef&qa=1"
                            .to_owned(),
                    );
                    self.state.app.auth.error = None;
                }
                "qa:auth_error" => {
                    self.state.app.auth.authorization_pending = false;
                    self.state.app.auth.authorization_url = None;
                    self.state.app.auth.error =
                        Some("Spotify sign-in timed out after 5 minutes.".to_owned());
                }
                "qa:auth_clear" => {
                    self.state.app.auth.authorization_pending = false;
                    self.state.app.auth.authorization_url = None;
                    self.state.app.auth.error = None;
                }
                "qa:lastfm_pending" => {
                    self.state.lastfm_auth_pending = true;
                    self.state.app.scrobble.lastfm_auth_pending = true;
                    self.state.app.scrobble.lastfm_auth_url =
                        Some("https://www.last.fm/api/auth/?qa=1".to_owned());
                }
                "qa:soloist_error" => {
                    self.state.app.soloist.state = spite_soloist::SoloistState::Error;
                    self.state.app.soloist.error = "Simulated Soloist startup failure.".to_owned();
                }
                "qa:soloist_pairing" => {
                    self.state.app.soloist.state = spite_soloist::SoloistState::NeedsPairing;
                    self.state.app.soloist.error.clear();
                }
                "qa:lyrics_error" => {
                    let key = self
                        .state
                        .app
                        .playback
                        .current_track
                        .as_ref()
                        .map(|t| t.uri.clone())
                        .unwrap_or_else(|| "spotify:track:qa1".to_owned());
                    self.state.loading_lyrics.remove(&key);
                    self.state
                        .lyrics_cache
                        .insert(key, Err("Simulated LRCLib timeout".to_owned()));
                }
                _ if token.starts_with("route:") => {
                    let arg = &token["route:".len()..];
                    self.qa.scroll_y = None;
                    self.state.create_playlist_open = false;
                    self.state.add_to_playlist_uri = None;
                    self.state.settings_overlay_open = false;
                    self.state.command_palette_open = false;
                    self.state.context_menu = None;
                    match arg {
                        "home" => self.state.navigate(Route::Home),
                        "discover" => self.state.navigate(Route::Discover),
                        "library" => self.state.navigate(Route::Library),
                        "stats" => self.state.navigate(Route::Stats),
                        "theme_studio" => self.state.navigate(Route::ThemeStudio),
                        "shortcuts" => {
                            self.state.settings_tab = crate::state::SettingsCategory::Shortcuts;
                            self.state.navigate(Route::Settings);
                        }
                        "search" => self.state.navigate(Route::Search),
                        "settings" => self.state.navigate(Route::Settings),
                        "setup" => self.state.navigate(Route::Setup),
                        "first_playlist" => {
                            if let Some(pl) = self.state.library.playlists.first().cloned() {
                                self.state.loading_detail = true;
                                self.state.navigate(Route::Playlist(pl.id));
                            }
                        }
                        "album" => {
                            if self.state.album_detail.is_none() {
                                self.qa_seed_demo();
                            }
                            let id = self
                                .state
                                .album_detail
                                .as_ref()
                                .map(|a| a.id.clone())
                                .unwrap_or_else(|| "qa-alb-1".to_owned());
                            self.state.loading_detail = false;
                            self.state.navigate(Route::Album(id));
                        }
                        "mix" => {
                            if self.state.home.made_for_you.is_empty() {
                                self.qa_seed_demo();
                            }
                            if let Some(mix) = self.state.home.made_for_you.first().cloned() {
                                let id = mix.id.clone();
                                self.state.active_mix = Some(mix);
                                self.state.navigate(Route::Mix(id));
                            }
                        }
                        _ => {}
                    }
                    self.sync_route_load(reqs);
                }
                "sidebar:collapsed" => {
                    self.state.sidebar_collapsed = true;
                    self.state.app.settings.sidebar_collapsed = true;
                    self.state.sidebar_drag_width = None;
                }
                "sidebar:expanded" => {
                    self.state.sidebar_collapsed = false;
                    self.state.app.settings.sidebar_collapsed = false;
                    self.state.sidebar_drag_width = None;
                }
                _ if token.starts_with("centered_search:") => {
                    let on = &token["centered_search:".len()..] == "on";
                    self.state.app.settings.centered_search = on;
                }
                _ if token.starts_with("search_text:") => {
                    let q = token["search_text:".len()..].to_owned();
                    self.state.search_input = q.clone();
                    self.state.title_search_input = q;
                }
                _ if token.starts_with("edit_playlist:") => {
                    let on = &token["edit_playlist:".len()..] == "on";
                    if on {
                        if let Some(ref pl) = self.state.playlist_detail {
                            self.state.edit_playlist_name = pl.name.clone();
                            self.state.edit_playlist_desc =
                                pl.description.clone().unwrap_or_default();
                            self.state.edit_playlist_public = pl.public.unwrap_or(false);
                        } else if let Some(pl) = self.state.library.playlists.first() {
                            self.state.edit_playlist_name = pl.name.clone();
                            self.state.edit_playlist_desc = pl.description.clone();
                            self.state.edit_playlist_public = pl.public;
                        }
                    }
                    self.state.edit_playlist_open = on;
                }
                _ if token.starts_with("library_tab:") => {
                    use crate::state::LibraryTab;
                    self.state.library_tab = match &token["library_tab:".len()..] {
                        "playlists" => LibraryTab::Playlists,
                        "liked" => LibraryTab::SavedTracks,
                        "albums" => LibraryTab::SavedAlbums,
                        "artists" => LibraryTab::FollowedArtists,
                        "local" => LibraryTab::LocalFiles,
                        _ => self.state.library_tab,
                    };
                }
                _ if token.starts_with("settings_tab:") => {
                    use crate::state::SettingsCategory;
                    self.state.settings_tab = match &token["settings_tab:".len()..] {
                        "appearance" => SettingsCategory::Appearance,
                        "playback" => SettingsCategory::Playback,
                        "window" => SettingsCategory::Window,
                        "spotify" => SettingsCategory::Spotify,
                        "discovery" => SettingsCategory::Discovery,
                        "integrations" => SettingsCategory::Integrations,
                        "data" => SettingsCategory::Data,
                        _ => self.state.settings_tab,
                    };
                }
                _ if token.starts_with("modal:") => {
                    let arg = &token["modal:".len()..];
                    self.state.create_playlist_open = false;
                    self.state.add_to_playlist_uri = None;
                    self.state.settings_overlay_open = false;
                    self.state.command_palette_open = false;
                    self.state.context_menu = None;
                    match arg {
                        "create_playlist" => self.state.create_playlist_open = true,
                        "add_to_playlist" => {
                            if self.state.library.playlists.is_empty() {
                                self.qa_seed_demo();
                            }
                            self.state.add_to_playlist_uri =
                                Some("spotify:track:qa_demo_track".to_owned());
                        }
                        "quick_settings" => {
                            self.state.settings_tab = crate::state::SettingsCategory::Appearance;
                            self.state.settings_overlay_open = true;
                        }
                        "command_palette" => {
                            self.state.command_palette_query.clear();
                            self.state.command_palette_selected = 0;
                            self.state.command_palette_open = true;
                        }
                        _ => {}
                    }
                }
                _ if token.starts_with("drawer:") => match &token["drawer:".len()..] {
                    "devices" => {
                        self.state.drawer_tab = DrawerTab::Devices;
                        self.state.drawer_open = true;
                    }
                    "lyrics" => {
                        self.state.drawer_tab = DrawerTab::Lyrics;
                        self.state.drawer_open = true;
                    }
                    "queue" => {
                        self.state.drawer_tab = DrawerTab::Queue;
                        self.state.drawer_open = true;
                    }
                    "history" => {
                        self.state.drawer_tab = DrawerTab::History;
                        self.state.drawer_open = true;
                        if self.state.listening_history.is_empty() {
                            self.qa_seed_demo();
                        }
                    }
                    "none" => {
                        self.state.drawer_open = false;
                    }
                    _ => {}
                },
                _ if token.starts_with("now_playing:") => {
                    self.state.now_playing_open = &token["now_playing:".len()..] == "on";
                    if self.state.now_playing_open {
                        self.state.np_opened_at = self.state.last_frame;
                    }
                }
                _ if token.starts_with("now_playing_tab:") => {
                    use crate::state::NowPlayingTab;
                    self.state.now_playing_tab = match &token["now_playing_tab:".len()..] {
                        "lyrics" => NowPlayingTab::Lyrics,
                        "art" => NowPlayingTab::Art,
                        "queue" => NowPlayingTab::Queue,
                        _ => self.state.now_playing_tab,
                    };
                }
                _ if token.starts_with("mini:") => {
                    let target = &token["mini:".len()..] == "on";
                    if self.state.mini_player != target {
                        mini_player::toggle(ctx, &mut self.state);
                    }
                }
                _ if token.starts_with("theme:") => {
                    let id = token["theme:".len()..].to_owned();
                    self.qa.theme_override = Some(id);
                }
                _ if token.starts_with("appearance:") => {
                    let mode = token["appearance:".len()..].to_owned();
                    self.qa.appearance_override = Some(mode);
                }
                _ if token.starts_with("bar_mode:") => {
                    let mode = token["bar_mode:".len()..].to_owned();
                    self.qa.bar_mode_override = Some(mode);
                }
                _ if token.starts_with("jam:") => {
                    let mode = token["jam:".len()..].to_owned();
                    self.qa.jam_mode_override = Some(mode);
                }
                _ if token.starts_with("scroll:") => {
                    let y = token["scroll:".len()..].parse::<f32>().ok();
                    self.qa.scroll_y = y;
                }
                _ => {}
            }
        }

        self.qa.pending_ack = Some(seq);
        self.qa.settle_frames = 3;
        ctx.request_repaint();
    }

    pub(super) fn apply_qa_overrides(&mut self) {
        if let Some(ref id) = self.qa.theme_override {
            self.state.app.settings.theme_id = id.clone();
            preset::set_active(id);
        }
        if let Some(ref mode) = self.qa.appearance_override {
            self.state.app.settings.appearance_mode = mode.clone();
        }
        if let Some(ref mode) = self.qa.bar_mode_override {
            self.state.app.settings.player_bar_mode = mode.clone();
        }
        if self.qa.seed_demo_active {
            self.qa_seed_demo();
        }
        if let Some(mode) = self.qa.jam_mode_override.clone() {
            self.apply_qa_jam_mode(&mode);
        }
    }

    fn apply_qa_jam_mode(&mut self, mode: &str) {
        use spite_api::ConnectDisallows;
        use spite_core::{AutoplayStatus, JamSessionState, TrackRef, TrackSource};

        let ensure_qa_devices = |devs: &mut Vec<spite_api::ConnectDevice>| {
            if !devs
                .iter()
                .any(|d| d.id.as_deref() == Some("qa-dev-soloist"))
            {
                *devs = Self::qa_demo_devices();
            }
        };

        let set_active_dev = |devs: &mut Vec<spite_api::ConnectDevice>, target_name: &str| {
            for d in devs {
                d.is_active = d.name.eq_ignore_ascii_case(target_name);
            }
        };

        let make_q_track =
            |id: &str, name: &str, artist: &str, album: &str, dur_ms: u32| TrackRef {
                id: id.into(),
                uri: format!("spotify:track:{id}"),
                name: name.into(),
                artists: vec![artist.into()],
                artist_ids: vec![format!("qa-art-{id}")],
                album_id: format!("qa-alb-{id}"),
                album_name: album.into(),
                cover_url: String::new(),
                duration_ms: dur_ms,
                explicit: false,
                is_unavailable: false,
                source: TrackSource::Spotify,
            };

        match mode {
            "host" => {
                ensure_qa_devices(&mut self.state.app.devices);
                self.state.app.soloist.state = spite_soloist::SoloistState::Ready;
                self.state.app.soloist.installed = true;
                self.state.app.soloist.logged_in = true;
                self.state.app.soloist.is_active = true;
                self.state.app.soloist.device_name = "spitefy".into();
                self.state.app.playback.target = PlaybackTarget::Soloist;
                self.state.app.playback.context_uri = Some("spotify:playlist:qa-pl-1".into());
                set_active_dev(&mut self.state.app.devices, "spitefy");
                self.state.app.autoplay.status = AutoplayStatus::JamPaused;
                let you_tr = make_q_track(
                    "qa-q-man-1",
                    "Chlorine",
                    "Twenty One Pilots",
                    "Trench",
                    324_000,
                );
                let jam_tr = make_q_track(
                    "qa-q-jam-ext",
                    "Breathe Deeper",
                    "Tame Impala",
                    "The Slow Rush",
                    372_000,
                );
                let jam_uri = jam_tr.uri.clone();
                let you_uri = you_tr.uri.clone();
                self.state.app.queue.upcoming = vec![you_tr, jam_tr];
                self.state.app.queue.local_queued_uris = vec![you_uri];
                self.state.app.queue.autoplay_uris.clear();
                self.state.jam_banner_dismissed = false;
                self.state.app.jam = JamSessionState {
                    companion_enabled: true,
                    safe_queue_mode: true,
                    role: JamRole::HostOutput,
                    output_device_name: "spitefy".into(),
                    output_device_kind: "Computer".into(),
                    output_is_soloist: true,
                    is_private_session: false,
                    is_restricted_device: false,
                    smart_shuffle: false,
                    disallows: ConnectDisallows::default(),
                    external_queued_uris: vec![jam_uri],
                    local_queued_count: 1,
                    status_note: None,
                };
            }
            "guest" => {
                ensure_qa_devices(&mut self.state.app.devices);
                self.state.app.soloist.state = spite_soloist::SoloistState::Ready;
                self.state.app.soloist.installed = true;
                self.state.app.soloist.logged_in = true;
                self.state.app.soloist.is_active = false;
                self.state.app.soloist.device_name = "spitefy".into();
                self.state.app.playback.target = PlaybackTarget::RemoteConnect {
                    device_id: "qa-dev-speaker".into(),
                    device_name: "Living Room Speaker".into(),
                };
                self.state.app.playback.context_uri = Some("spotify:playlist:qa-pl-1".into());
                set_active_dev(&mut self.state.app.devices, "Living Room Speaker");
                self.state.app.autoplay.status = AutoplayStatus::JamPaused;
                self.state.jam_banner_dismissed = false;
                self.state.app.jam = JamSessionState {
                    companion_enabled: true,
                    safe_queue_mode: true,
                    role: JamRole::Participant,
                    output_device_name: "Living Room Speaker".into(),
                    output_device_kind: "Speaker".into(),
                    output_is_soloist: false,
                    is_private_session: false,
                    is_restricted_device: false,
                    smart_shuffle: true,
                    disallows: ConnectDisallows {
                        pausing: true,
                        resuming: true,
                        seeking: true,
                        skipping_prev: true,
                        toggling_shuffle: true,
                        ..ConnectDisallows::default()
                    },
                    external_queued_uris: vec!["spotify:track:qa-q-jam-ext".into()],
                    local_queued_count: 2,
                    status_note: Some("Playback locked by Jam host".into()),
                };
            }
            "remote" => {
                ensure_qa_devices(&mut self.state.app.devices);
                self.state.app.soloist.state = spite_soloist::SoloistState::Ready;
                self.state.app.soloist.installed = true;
                self.state.app.soloist.logged_in = true;
                self.state.app.soloist.is_active = false;
                self.state.app.soloist.device_name = "spitefy".into();
                self.state.app.playback.target = PlaybackTarget::RemoteConnect {
                    device_id: "qa-dev-speaker".into(),
                    device_name: "Living Room Speaker".into(),
                };
                set_active_dev(&mut self.state.app.devices, "Living Room Speaker");
                self.state.app.autoplay.status = AutoplayStatus::Idle;
                self.state.jam_banner_dismissed = false;
                self.state.app.jam = JamSessionState::default();
            }
            "off" => {
                ensure_qa_devices(&mut self.state.app.devices);
                self.state.app.soloist.is_active = true;
                self.state.app.playback.target = PlaybackTarget::Soloist;
                set_active_dev(&mut self.state.app.devices, "spitefy");
                self.state.app.autoplay.status = AutoplayStatus::Idle;
                self.state.app.jam = JamSessionState::default();
            }
            _ => {}
        }
    }

    pub(super) fn tick_qa_ack(&mut self, ctx: &Context) {
        let Some(seq) = self.qa.pending_ack else {
            return;
        };
        if self.qa.settle_frames > 0 {
            self.qa.settle_frames -= 1;
            ctx.request_repaint();
            return;
        }
        if let Some(ack_path) = self.qa.ack_path.as_ref() {
            let _ = std::fs::write(ack_path, seq.to_string());
        }
        self.qa.pending_ack = None;
    }

    fn qa_seed_demo(&mut self) {
        use spite_core::{
            AlbumSummary, ArtistSummary, AutoplayState, AutoplayStatus, HomeDiscoveryMix,
            LyricLine, Lyrics, LyricsProvider, PersonalMix, PlaylistSummary, SyncKind, TrackRef,
            TrackSource,
        };
        use spite_discovery::{
            CreatedForPlaylist, DiscoveryPopularity, FreshRelease, MadeForYouKind, RadioMixResult,
            RadioSeed, RadioSource, ResolvedAlbum, SimilarArtist,
        };
        use spite_store::{BlocklistEntry, PlaylistFolder};

        self.state.app.auth.connected = true;
        self.state.home_loaded = true;
        self.state.discover_loaded = true;

        let make_track = |id: &str, name: &str, artist: &str, album: &str, dur_ms: u32| TrackRef {
            id: id.into(),
            uri: format!("spotify:track:{id}"),
            name: name.into(),
            artists: vec![artist.into()],
            artist_ids: vec![format!("qa-art-{}", id)],
            album_id: format!("qa-alb-{}", id),
            album_name: album.into(),
            cover_url: String::new(),
            duration_ms: dur_ms,
            explicit: false,
            is_unavailable: false,
            source: TrackSource::Spotify,
        };

        if self
            .state
            .app
            .playback
            .current_track
            .as_ref()
            .is_none_or(|t| t.name.trim().is_empty())
        {
            let demo_uri = "spotify:track:2EqlS6tkEnglzr7tkKAAYD".to_owned();
            self.state.app.playback.current_track = Some(TrackRef {
                id: "2EqlS6tkEnglzr7tkKAAYD".into(),
                uri: demo_uri.clone(),
                name: "Pet Cheetah".into(),
                artists: vec!["Twenty One Pilots".into()],
                artist_ids: vec!["3YQKmKGau1PzlVlkL1iodx".into()],
                album_id: "621cXqrTSSJi1WqDMSLmbL".into(),
                album_name: "Trench".into(),
                cover_url: String::new(),
                duration_ms: 198_000,
                explicit: false,
                is_unavailable: false,
                source: TrackSource::Spotify,
            });
            self.state.app.playback.position.position_ms = 128_000;
            self.state.app.playback.position.speed = 0.0;
            self.state.app.playback.status = PlaybackStatus::Paused;
            self.state.lyrics_cache.entry(demo_uri).or_insert_with(|| {
                Ok(Some(Lyrics {
                    provider: LyricsProvider::Lrclib,
                    sync_kind: SyncKind::Line,
                    offset_ms: 0,
                    lines: vec![
                        LyricLine {
                            start_ms: 105_000,
                            end_ms: 120_000,
                            text: "I am on an island, no one to confide".into(),
                            words: Vec::new(),
                            agent: None,
                            romanized: None,
                            translation: None,
                        },
                        LyricLine {
                            start_ms: 120_000,
                            end_ms: 135_000,
                            text: "Eight days straight, eight hours each and not one line".into(),
                            words: Vec::new(),
                            agent: None,
                            romanized: None,
                            translation: None,
                        },
                        LyricLine {
                            start_ms: 135_000,
                            end_ms: 152_000,
                            text: "I can feel pressure start to possess my mind".into(),
                            words: Vec::new(),
                            agent: None,
                            romanized: None,
                            translation: None,
                        },
                        LyricLine {
                            start_ms: 152_000,
                            end_ms: 170_000,
                            text: "So I'll take this beat I should delete to exercise".into(),
                            words: Vec::new(),
                            agent: None,
                            romanized: None,
                            translation: None,
                        },
                    ],
                }))
            });
        }
        if self.state.library.playlists.is_empty() {
            self.state.library.playlists = vec![
                PlaylistSummary {
                    id: "qa-pl-1".into(),
                    uri: "spotify:playlist:qa-pl-1".into(),
                    name: "Late Night Drive".into(),
                    description: "Atmospheric synth & alt-rock".into(),
                    owner_name: "You".into(),
                    snapshot_id: "1".into(),
                    track_count: 24,
                    cover_url: String::new(),
                    public: false,
                },
                PlaylistSummary {
                    id: "qa-pl-2".into(),
                    uri: "spotify:playlist:qa-pl-2".into(),
                    name: "Deep Focus".into(),
                    description: "Instrumental flow".into(),
                    owner_name: "You".into(),
                    snapshot_id: "1".into(),
                    track_count: 42,
                    cover_url: String::new(),
                    public: true,
                },
                PlaylistSummary {
                    id: "qa-pl-3".into(),
                    uri: "spotify:playlist:qa-pl-3".into(),
                    name: "Weekend Favorites".into(),
                    description: "".into(),
                    owner_name: "You".into(),
                    snapshot_id: "1".into(),
                    track_count: 18,
                    cover_url: String::new(),
                    public: false,
                },
            ];
            self.state.library_loaded = true;
            self.state.loading_library = false;
        }
        if self.state.listening_history.is_empty()
            && let Some(tr) = self.state.app.playback.current_track.clone()
        {
            self.state.listening_history = vec![spite_core::HistoryEntry {
                track: tr,
                context_uri: Some("spotify:playlist:qa-pl-1".into()),
                played_at: 1_700_000_000,
            }];
            self.state.history_loaded = true;
        }

        if self.state.home.quick_playlists.is_empty() {
            self.state.home.quick_playlists = self.state.library.playlists.clone();
        }
        if self.state.playlist_folders.is_empty() {
            self.state.folders_loaded = true;
            self.state.playlist_folders = vec![PlaylistFolder {
                id: "qa-fld-1".into(),
                name: "Chill & Atmospheric".into(),
                sort_order: 0,
                collapsed: false,
                playlist_ids: vec!["qa-pl-1".into(), "qa-pl-2".into()],
            }];
        }
        if self.state.home.made_for_you.is_empty() {
            let mixes = vec![
                PersonalMix {
                    id: "daylist".into(),
                    kind: MadeForYouKind::Daylist,
                    title: "daylist · alt-pop afternoon".into(),
                    subtitle: "Twenty One Pilots, Tame Impala & M83".into(),
                    description: "Updated for your afternoon listening vibe".into(),
                    accent_hint: "#5c9ce6".into(),
                    cover_urls: vec![],
                    tracks: vec![
                        make_track(
                            "qa-dl-1",
                            "Shy Away",
                            "Twenty One Pilots",
                            "Scaled And Icy",
                            175_000,
                        ),
                        make_track(
                            "qa-dl-2",
                            "Let It Happen",
                            "Tame Impala",
                            "Currents",
                            467_000,
                        ),
                        make_track(
                            "qa-dl-3",
                            "Midnight City",
                            "M83",
                            "Hurry Up, We're Dreaming",
                            243_000,
                        ),
                    ],
                    updated_at: 1_700_000_000,
                },
                PersonalMix {
                    id: "daily-mix-1".into(),
                    kind: MadeForYouKind::DailyMix,
                    title: "Daily Mix 1".into(),
                    subtitle: "Twenty One Pilots, Foster The People, Cage The Elephant".into(),
                    description: "A daily blend built from your top tracks".into(),
                    accent_hint: "#e06c75".into(),
                    cover_urls: vec![],
                    tracks: vec![
                        make_track(
                            "qa-dm-1",
                            "Chlorine",
                            "Twenty One Pilots",
                            "Trench",
                            324_000,
                        ),
                        make_track(
                            "qa-dm-2",
                            "Pumped Up Kicks",
                            "Foster The People",
                            "Torches",
                            239_000,
                        ),
                    ],
                    updated_at: 1_700_000_000,
                },
                PersonalMix {
                    id: "on-repeat".into(),
                    kind: MadeForYouKind::OnRepeat,
                    title: "On Repeat".into(),
                    subtitle: "Songs you can't stop playing right now".into(),
                    description: "Your current heavy rotation".into(),
                    accent_hint: "#61afef".into(),
                    cover_urls: vec![],
                    tracks: vec![
                        make_track(
                            "qa-or-1",
                            "Jumpsuit",
                            "Twenty One Pilots",
                            "Trench",
                            238_000,
                        ),
                        make_track(
                            "qa-or-2",
                            "Borderline",
                            "Tame Impala",
                            "The Slow Rush",
                            237_000,
                        ),
                    ],
                    updated_at: 1_700_000_000,
                },
            ];
            self.state.home.made_for_you = mixes.clone();
            self.state.discover.made_for_you = mixes;
        }
        if self.state.discover.fresh_releases.is_empty() {
            self.state.discover.fresh_releases = vec![
                ResolvedAlbum {
                    release: FreshRelease {
                        release_name: "Clancy".into(),
                        artist_credit_name: "Twenty One Pilots".into(),
                        release_date: "2026-12-12".into(),
                        release_mbid: "qa-rel-1".into(),
                        ..Default::default()
                    },
                    spotify_album: Some(spite_api::SimpleAlbum {
                        id: "qa-alb-1".into(),
                        uri: "spotify:album:qa-alb-1".into(),
                        name: "Trench (Deluxe Release)".into(),
                        release_date: "2026-12-12".into(),
                        total_tracks: 14,
                        ..Default::default()
                    }),
                },
                ResolvedAlbum {
                    release: FreshRelease {
                        release_name: "Deadbeat".into(),
                        artist_credit_name: "Tame Impala".into(),
                        release_date: "2026-12-10".into(),
                        release_mbid: "qa-rel-2".into(),
                        ..Default::default()
                    },
                    spotify_album: Some(spite_api::SimpleAlbum {
                        id: "qa-alb-2".into(),
                        uri: "spotify:album:qa-alb-2".into(),
                        name: "Currents B-Sides".into(),
                        release_date: "2026-12-10".into(),
                        total_tracks: 8,
                        ..Default::default()
                    }),
                },
            ];
        }
        if self.state.album_detail.is_none() {
            let make_st =
                |num: u32, disc: u32, id: &str, name: &str, dur_ms: u32| spite_api::SimpleTrack {
                    id: id.into(),
                    uri: format!("spotify:track:{id}"),
                    name: name.into(),
                    duration_ms: dur_ms,
                    track_number: num,
                    disc_number: disc,
                    explicit: false,
                    is_local: false,
                    artists: vec![spite_api::SimpleArtist {
                        id: "qa-art-1".into(),
                        uri: "spotify:artist:qa-art-1".into(),
                        name: "Twenty One Pilots".into(),
                    }],
                    is_playable: None,
                };
            let album_tracks = vec![
                make_st(1, 1, "qa-t1", "Jumpsuit", 238_000),
                make_st(2, 1, "qa-t2", "Levitate", 145_000),
                make_st(3, 1, "qa-t3", "Morph", 259_000),
                make_st(4, 1, "qa-t4", "My Blood", 229_000),
                make_st(5, 1, "qa-t5", "Chlorine", 324_000),
                make_st(6, 1, "qa-t6", "Smithereens", 177_000),
                make_st(7, 1, "qa-t7", "Neon Gravestones", 240_000),
                make_st(8, 1, "qa-t8", "The Hype", 265_000),
                make_st(9, 1, "qa-t9", "Nico and the Niners", 227_000),
                make_st(10, 1, "qa-t10", "Bandito", 330_000),
            ];
            self.state.album_detail = Some(std::sync::Arc::new(spite_api::Album {
                id: "qa-alb-1".into(),
                uri: "spotify:album:qa-alb-1".into(),
                name: "Trench".into(),
                album_type: "album".into(),
                release_date: "2018-10-05".into(),
                total_tracks: album_tracks.len() as u32,
                images: vec![],
                artists: vec![spite_api::SimpleArtist {
                    id: "qa-art-1".into(),
                    uri: "spotify:artist:qa-art-1".into(),
                    name: "Twenty One Pilots".into(),
                }],
                tracks: Some(spite_api::Paging {
                    items: album_tracks,
                    total: 10,
                    limit: 50,
                    offset: 0,
                    next: None,
                    previous: None,
                }),
                label: Some("Fueled By Ramen".into()),
            }));
            self.state.album_saved = true;
        }
        if self.state.home.recently_played.is_empty() {
            self.state.home.recently_played = vec![
                make_track(
                    "qa-rec-1",
                    "Shy Away",
                    "Twenty One Pilots",
                    "Scaled And Icy",
                    175_000,
                ),
                make_track(
                    "qa-rec-2",
                    "After Hours",
                    "The Weeknd",
                    "After Hours",
                    361_000,
                ),
                make_track(
                    "qa-rec-3",
                    "Instant Crush",
                    "Daft Punk",
                    "Random Access Memories",
                    337_000,
                ),
                make_track(
                    "qa-rec-4",
                    "Midnight City",
                    "M83",
                    "Hurry Up, We're Dreaming",
                    243_000,
                ),
                make_track(
                    "qa-rec-5",
                    "Let It Happen",
                    "Tame Impala",
                    "Currents",
                    467_000,
                ),
                make_track("qa-rec-6", "Veridis Quo", "Daft Punk", "Discovery", 345_000),
            ];
        }
        if self.state.home.top_tracks.is_empty() {
            self.state.home.top_tracks = vec![
                make_track(
                    "qa-top-1",
                    "Jumpsuit",
                    "Twenty One Pilots",
                    "Trench",
                    238_000,
                ),
                make_track(
                    "qa-top-2",
                    "The Less I Know The Better",
                    "Tame Impala",
                    "Currents",
                    216_000,
                ),
                make_track(
                    "qa-top-3",
                    "Digital Love",
                    "Daft Punk",
                    "Discovery",
                    301_000,
                ),
                make_track(
                    "qa-top-4",
                    "Blinding Lights",
                    "The Weeknd",
                    "After Hours",
                    200_000,
                ),
            ];
        }
        if self.state.home.home_mix.is_none() {
            self.state.home.home_mix = Some(HomeDiscoveryMix {
                seed_artist: "Twenty One Pilots".into(),
                source: RadioSource::Hybrid,
                tracks: vec![
                    make_track(
                        "qa-mix-1",
                        "Borderline",
                        "Tame Impala",
                        "The Slow Rush",
                        237_000,
                    ),
                    make_track(
                        "qa-mix-2",
                        "1901",
                        "Phoenix",
                        "Wolfgang Amadeus Phoenix",
                        193_000,
                    ),
                    make_track(
                        "qa-mix-3",
                        "Helena Beat",
                        "Foster The People",
                        "Torches",
                        276_000,
                    ),
                    make_track(
                        "qa-mix-4",
                        "Do I Wanna Know?",
                        "Arctic Monkeys",
                        "AM",
                        272_000,
                    ),
                    make_track(
                        "qa-mix-5",
                        "Wait",
                        "M83",
                        "Hurry Up, We're Dreaming",
                        343_000,
                    ),
                    make_track(
                        "qa-mix-6",
                        "Touch",
                        "Daft Punk",
                        "Random Access Memories",
                        498_000,
                    ),
                    make_track(
                        "qa-mix-7",
                        "Time to Pretend",
                        "MGMT",
                        "Oracular Spectacular",
                        261_000,
                    ),
                    make_track(
                        "qa-mix-8",
                        "Lisztomania",
                        "Phoenix",
                        "Wolfgang Amadeus Phoenix",
                        241_000,
                    ),
                ],
                cached_only: true,
                quota_limited: false,
            });
        }
        if self.state.home.saved_albums.is_empty() {
            self.state.home.saved_albums = vec![
                AlbumSummary {
                    id: "qa-alb-1".into(),
                    uri: "spotify:album:qa-alb-1".into(),
                    name: "Trench".into(),
                    artists: vec!["Twenty One Pilots".into()],
                    release_date: "2018-10-05".into(),
                    cover_url: String::new(),
                    total_tracks: 14,
                },
                AlbumSummary {
                    id: "qa-alb-2".into(),
                    uri: "spotify:album:qa-alb-2".into(),
                    name: "Currents".into(),
                    artists: vec!["Tame Impala".into()],
                    release_date: "2015-07-17".into(),
                    cover_url: String::new(),
                    total_tracks: 13,
                },
            ];
        }
        if self.state.home.top_artists.is_empty() {
            self.state.home.top_artists = vec![
                ArtistSummary {
                    id: "qa-art-1".into(),
                    uri: "spotify:artist:qa-art-1".into(),
                    name: "Twenty One Pilots".into(),
                    image_url: String::new(),
                    genres: vec!["alt rock".into()],
                },
                ArtistSummary {
                    id: "qa-art-2".into(),
                    uri: "spotify:artist:qa-art-2".into(),
                    name: "Tame Impala".into(),
                    image_url: String::new(),
                    genres: vec!["psychedelic pop".into()],
                },
            ];
        }
        let needs_demo_queue = self.state.app.queue.upcoming.len() < 12
            || self
                .state
                .app
                .queue
                .upcoming
                .iter()
                .any(|t| t.name.trim().is_empty())
            || self.state.app.queue.autoplay_uris.is_empty();
        if needs_demo_queue {
            let man1 = make_track(
                "qa-q-man-1",
                "Chlorine",
                "Twenty One Pilots",
                "Trench",
                324_000,
            );
            let man2 = make_track(
                "qa-q-man-2",
                "Shy Away",
                "Twenty One Pilots",
                "Scaled And Icy",
                175_000,
            );
            let mut upcoming = vec![man1, man2];
            for i in 1..=20 {
                upcoming.push(make_track(
                    &format!("qa-q-ctx-{i}"),
                    &format!("Album Track {i}"),
                    "Twenty One Pilots",
                    "Trench",
                    200_000 + i * 3_000,
                ));
            }
            let auto1 = make_track(
                "qa-q-auto-1",
                "The Less I Know The Better",
                "Tame Impala",
                "Currents",
                216_000,
            );
            let auto2 = make_track(
                "qa-q-auto-2",
                "Midnight City",
                "M83",
                "Hurry Up, We're Dreaming",
                243_000,
            );
            let a1_uri = auto1.uri.clone();
            let a2_uri = auto2.uri.clone();
            upcoming.push(auto1);
            upcoming.push(auto2);
            self.state.connect_queue = None;
            self.state.app.queue.upcoming = upcoming;
            self.state.app.queue.context_lookahead_count = 20;
            self.state.app.queue.autoplay_uris = vec![a1_uri, a2_uri];
            self.state.app.settings.autoplay_enabled = true;
            self.state.app.autoplay = AutoplayState {
                enabled: true,
                status: AutoplayStatus::Idle,
                queued_count: 2,
                last_seed: Some("Twenty One Pilots".into()),
                last_error: None,
            };
        }
        if self.state.radio_seed_artist.is_empty() {
            self.state.radio_seed_artist = "Twenty One Pilots".into();
        }
        if self.state.radio_mix.is_none() {
            let make_api_track =
                |id: &str, name: &str, artist: &str, album: &str, dur_ms: u32| spite_api::Track {
                    id: id.into(),
                    uri: format!("spotify:track:{id}"),
                    name: name.into(),
                    duration_ms: dur_ms,
                    artists: vec![spite_api::SimpleArtist {
                        id: format!("qa-art-{id}"),
                        uri: format!("spotify:artist:qa-art-{id}"),
                        name: artist.into(),
                    }],
                    album: spite_api::SimpleAlbum {
                        id: format!("qa-alb-{id}"),
                        uri: format!("spotify:album:qa-alb-{id}"),
                        name: album.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                };
            self.state.radio_mix = Some(RadioMixResult {
                seed: RadioSeed::Artist {
                    name: "Twenty One Pilots".into(),
                },
                popularity: DiscoveryPopularity::Balanced,
                source: RadioSource::Hybrid,
                similar_artists: vec![
                    SimilarArtist {
                        mbid: "mbid-1".into(),
                        name: "Foster The People".into(),
                        total_listen_count: 900_000,
                    },
                    SimilarArtist {
                        mbid: "mbid-2".into(),
                        name: "Cage The Elephant".into(),
                        total_listen_count: 750_000,
                    },
                    SimilarArtist {
                        mbid: "mbid-3".into(),
                        name: "AJR".into(),
                        total_listen_count: 620_000,
                    },
                ],
                tracks: vec![
                    make_api_track(
                        "qa-rad-1",
                        "Pumped Up Kicks",
                        "Foster The People",
                        "Torches",
                        239_000,
                    ),
                    make_api_track(
                        "qa-rad-2",
                        "Ain't No Rest for the Wicked",
                        "Cage The Elephant",
                        "Cage The Elephant",
                        175_000,
                    ),
                    make_api_track(
                        "qa-rad-3",
                        "Cigarette Daydreams",
                        "Cage The Elephant",
                        "Melophobia",
                        208_000,
                    ),
                    make_api_track(
                        "qa-rad-4",
                        "Sit Next to Me",
                        "Foster The People",
                        "Sacred Hearts Club",
                        243_000,
                    ),
                ],
                quota_limited: false,
                ..RadioMixResult::default()
            });
        }
        if self.state.discover.created_for_playlists.is_empty() {
            self.state.discover.created_for_playlists = vec![
                CreatedForPlaylist {
                    identifier: "https://listenbrainz.org/playlist/qa-lb-1".into(),
                    title: "Weekly Exploration for You".into(),
                    annotation: "".into(),
                    creator: "ListenBrainz".into(),
                    date: "2026-12-14".into(),
                },
                CreatedForPlaylist {
                    identifier: "https://listenbrainz.org/playlist/qa-lb-2".into(),
                    title: "Weekly Jams for You".into(),
                    annotation: "".into(),
                    creator: "ListenBrainz".into(),
                    date: "2026-12-14".into(),
                },
            ];
        }
        if self.state.blocklist_entries.is_empty() {
            self.state.blocklist_loaded = true;
            self.state.blocklist_entries = vec![
                BlocklistEntry {
                    kind: "artist".into(),
                    target_key: "imagine dragons".into(),
                    display_name: "Imagine Dragons".into(),
                    created_at: 1_700_000_000,
                },
                BlocklistEntry {
                    kind: "track".into(),
                    target_key: "qa-blocked-track".into(),
                    display_name: "Sample Blocked Track".into(),
                    created_at: 1_700_000_000,
                },
            ];
        }
        if self.state.app.devices.is_empty() {
            self.state.app.devices = Self::qa_demo_devices();
        }
        if !self.state.local_loaded {
            let make_local = |file: &str, title: &str, artist: &str, album: &str, dur_ms: u32| {
                let p = std::path::PathBuf::from(file);
                TrackRef {
                    id: format!("local:file:{file}"),
                    uri: format!("local:file:{file}"),
                    name: title.into(),
                    artists: vec![artist.into()],
                    artist_ids: Vec::new(),
                    album_id: String::new(),
                    album_name: album.into(),
                    cover_url: String::new(),
                    duration_ms: dur_ms,
                    explicit: false,
                    is_unavailable: false,
                    source: TrackSource::Local(p),
                }
            };
            self.state.app.settings.local_music_dirs = vec![
                r"D:\Music\Lossless FLAC".to_owned(),
                r"C:\Users\maddy\Music\Live Sets".to_owned(),
            ];
            self.state.local_tracks = std::sync::Arc::new(vec![
                make_local(
                    r"D:\Music\Lossless FLAC\Bandito (24-bit).flac",
                    "Bandito (24-bit Master)",
                    "Twenty One Pilots",
                    "Trench (FLAC)",
                    330_000,
                ),
                make_local(
                    r"D:\Music\Lossless FLAC\Let It Happen.flac",
                    "Let It Happen (Lossless)",
                    "Tame Impala",
                    "Currents (FLAC)",
                    467_000,
                ),
                make_local(
                    r"C:\Users\maddy\Music\Live Sets\Midnight City (Live).wav",
                    "Midnight City (Red Rocks Live)",
                    "M83",
                    "Live Archive (WAV)",
                    264_000,
                ),
                make_local(
                    r"C:\Users\maddy\Music\Live Sets\Veridis Quo.mp3",
                    "Veridis Quo (320kbps)",
                    "Daft Punk",
                    "Discovery",
                    345_000,
                ),
            ]);
            self.state.local_loaded = true;
            self.state.local_scan_loading = false;
            self.state.app.settings.close_to_tray = true;
            self.state.app.settings.smtc_enabled = true;
            self.state.app.settings.discord_rpc_enabled = true;
            self.state.app.settings.scrobble_listenbrainz = true;
            self.state.app.settings.scrobble_lastfm = true;
            self.state.app.discord = spite_core::DiscordRpcStatus::Connected;
            self.state.app.scrobble = spite_core::ScrobbleStatus {
                listenbrainz_enabled: true,
                listenbrainz_configured: true,
                lastfm_enabled: true,
                lastfm_connected: true,
                lastfm_username: Some("maddy_scrobbles".to_owned()),
                lastfm_has_api_secret: true,
                lastfm_auth_pending: false,
                lastfm_auth_url: None,
                pending_retries: 0,
                total_scrobbled: 42,
                last_scrobbled_track: Some("Twenty One Pilots — Bandito".to_owned()),
                last_error: None,
            };
        }
    }

    fn qa_demo_devices() -> Vec<spite_api::ConnectDevice> {
        vec![
            spite_api::ConnectDevice {
                id: Some("qa-dev-soloist".into()),
                is_active: true,
                is_private_session: false,
                is_restricted: false,
                name: "spitefy".into(),
                kind: "Computer".into(),
                volume_percent: Some(72),
                supports_volume: true,
            },
            spite_api::ConnectDevice {
                id: Some("qa-dev-speaker".into()),
                is_active: false,
                is_private_session: false,
                is_restricted: false,
                name: "Living Room Speaker".into(),
                kind: "Speaker".into(),
                volume_percent: Some(58),
                supports_volume: true,
            },
            spite_api::ConnectDevice {
                id: Some("qa-dev-laptop".into()),
                is_active: false,
                is_private_session: true,
                is_restricted: false,
                name: "Work Laptop".into(),
                kind: "Computer".into(),
                volume_percent: Some(40),
                supports_volume: true,
            },
            spite_api::ConnectDevice {
                id: Some("qa-dev-car".into()),
                is_active: false,
                is_private_session: false,
                is_restricted: true,
                name: "Car Audio".into(),
                kind: "Automobile".into(),
                volume_percent: None,
                supports_volume: false,
            },
        ]
    }
}
