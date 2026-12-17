use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use egui::{Color32, CornerRadius, Image, Pos2, RichText, Sense, Stroke, Ui, Vec2};
use spite_engine::personal_api::Status as PersonalApiStatus;
use spite_engine::soloist::SoloistStatus;
use spite_engine::types::{
    AlbumDetail, Artist, ArtistDetail, PlaybackState, Playlist, PlaylistDetail, RootlistNode,
    SearchResult, Track,
};
use spite_lyrics::Lyrics;
use spite_visuals::art::ProcessedArt;
use spite_visuals::preset::ThemePreset;
use spite_visuals::theme::ThemeTokens;

use crate::images::CoverCache;
use crate::settings::RendererMode;

use super::fonts;
use super::icons::{self, Icon};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibraryTab {
    #[default]
    Playlists,
    LikedSongs,
    Artists,
    LocalFiles,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrackSort {
    #[default]
    Default,
    Title,
    Artist,
    Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Home,
    Library(LibraryTab),
    LikedSongs,
    LocalFiles,
    Playlist(String),
    Album(String),
    Artist(String),
    Search(String),
    Settings,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NowPlayingTab {
    #[default]
    Lyrics,
    ArtOnly,
    Queue,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RightDrawerTab {
    #[default]
    Queue,
    Lyrics,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub message: String,
    pub is_error: bool,
    pub until: Instant,
}

#[derive(Clone, Debug)]
pub enum UiAction {
    Navigate(Route),
    Back,
    Forward,
    Search(String),
    FocusSearch,
    Login,
    CancelLogin,
    Logout,
    TogglePlayPause,
    Next,
    Previous,
    Seek(u32),
    SetVolume(u8),
    ToggleMute,
    SetShuffle(bool),
    CycleRepeat,
    PlayPlaylistQueue {
        tracks: Vec<Track>,
        index: usize,
        context: String,
        shuffle: bool,
    },
    PlayQueue {
        tracks: Vec<Track>,
        index: usize,
        context: String,
    },
    PlayPlaylistById {
        id: String,
        shuffle: bool,
    },
    PlayExistingQueueRow {
        expected_revision: u64,
        index: usize,
    },
    PlayNext(Track),
    AddToQueue(Track),
    RemoveQueueItem {
        expected_revision: u64,
        index: usize,
    },
    ClearUpcoming,
    ToggleSkipInPlaylist {
        playlist_id: String,
        track_uri: String,
    },
    ResumeSavedQueue(usize),
    RemoveSavedQueue(usize),
    ToggleDevicesPopover,
    RefreshConnectDevices,
    TransferPlayback {
        device_id: String,
        device_name: String,
    },
    ToggleMiniPlayer,
    LoadMoreLikedSongs,
    RefreshLibrary,
    RefreshHome,
    RetryCurrentRoute,
    ToggleSaved {
        uri: String,
        saved: bool,
    },
    ConfigurePersonalApi(String),
    AuthorizePersonalApi {
        client_id_draft: String,
        enable_devices: bool,
    },
    CancelPersonalApiAuth,
    DisconnectPersonalApi,
    SaveSoloistApiKey(String),
    ClearSoloistApiKey,
    InstallOrUpdateSoloist,
    RestartSoloist,
    ResetSoloistSession,
    DismissError,
    SetSoloistCacheMb(u64),
    ClearAudioCache,
    AddLocalFolder,
    AddDefaultMusicFolder,
    RemoveLocalFolder(PathBuf),
    RescanLocalFiles,
    RelinkLocalTrack(String),
    SetBackdrop(spite_visuals::backdrop::BackdropMode),
    SetRenderer(RendererMode),
    SetDarkMode(bool),
    SetTheme(String),
    SetDynamicAccent(bool),
    SetShowVisualizer(bool),
    SetWasapiLoopback(bool),
    MinimizeWindow,
    SetCloseToTray(bool),
    SetMinimizeToTray(bool),
    SetGlobalHotkeys(bool),
    SetDiscordRpcEnabled(bool),
    SaveDiscordClientId(String),
    SetListenBrainzEnabled(bool),
    SaveListenBrainzToken(String),
    ClearListenBrainzToken,
    SetLastFmEnabled(bool),
    StartLastFmAuth {
        api_key: String,
        api_secret: String,
    },
    CompleteLastFmAuth,
    DisconnectLastFm,
    ToggleDspPopover,
    RefreshOutputDevices,
    SetOutputDevice {
        id: String,
        name: String,
    },
    UpdateDsp(spite_engine::dsp::DspSettings),
    SelectEqPreset(String),
    SaveCustomEqPreset(String),
    DeleteCustomEqPreset(String),
    ToggleSidebar,
    ToggleQueueDrawer,
    SetRightDrawerTab(RightDrawerTab),
    OpenNowPlaying,
    CloseNowPlaying,
    SetNowPlayingTab(NowPlayingTab),
    AdjustLyricsOffset {
        track_key: String,
        new_offset_ms: i32,
    },
    Notify {
        message: String,
        is_error: bool,
    },
}

pub struct AppData {
    pub playback: PlaybackState,
    pub position_ms: u32,
    pub position_updated_at: Option<Instant>,
    pub duration_ms: u32,
    pub volume: u8,
    pub muted_restore_volume: Option<u8>,

    pub soloist: SoloistStatus,
    pub soloist_key_draft: String,
    pub dismissed_error: Option<String>,

    pub personal_api: PersonalApiStatus,
    pub client_id_draft: String,
    pub connect_devices_scope: bool,
    pub saved_uris: HashMap<String, bool>,
    pub pending_save_checks: HashSet<String>,

    pub playlist_tree: Vec<RootlistNode>,
    pub playlist_tree_loading: bool,
    pub playlist_tree_error: Option<String>,
    pub playlist_meta: HashMap<String, Playlist>,
    pub expanded_folders: HashSet<String>,

    pub playlists: HashMap<String, Result<PlaylistDetail, String>>,
    pub loading_playlists: HashSet<String>,

    pub liked_tracks: Vec<Track>,
    pub liked_next_cursor: Option<String>,
    pub liked_loading: bool,
    pub liked_error: Option<String>,

    pub local_tracks: Vec<Track>,
    pub local_scanning: bool,

    pub followed_artists: Vec<Artist>,
    pub followed_artists_loading: bool,
    pub followed_artists_error: Option<String>,

    pub home_recommendations: Vec<Track>,
    pub home_recs_loading: bool,
    pub home_recs_seed: String,

    pub recent_tracks: Vec<Track>,
    pub recent_loading: bool,

    pub pending_play_playlist: Option<(String, bool)>,
    pub has_authenticated_once: bool,
    pub list_filter: String,
    pub list_sort: TrackSort,

    pub albums: HashMap<String, Result<AlbumDetail, String>>,
    pub loading_albums: HashSet<String>,

    pub artists: HashMap<String, Result<ArtistDetail, String>>,
    pub loading_artists: HashSet<String>,

    pub search_query: String,
    pub search_results: HashMap<String, Result<SearchResult, String>>,
    pub loading_searches: HashSet<String>,
    pub focus_search: bool,

    pub lyrics_cache: HashMap<String, Result<Option<Lyrics>, String>>,
    pub loading_lyrics: HashSet<String>,

    pub presets: Vec<ThemePreset>,
    pub active_art: Option<(String, ProcessedArt)>,

    pub discord_client_id_draft: String,
    pub discord_status: String,
    pub lb_token_draft: String,
    pub lastfm_key_draft: String,
    pub lastfm_secret_draft: String,
    pub scrobble_status: crate::scrobble::ScrobbleStatus,
    pub output_devices: Vec<spite_engine::audio_devices::AudioOutputDevice>,
    pub dsp_popover_open: bool,
    pub custom_preset_name_draft: String,

    pub saved_queues: Vec<crate::persistence::SavedQueueEntry>,
    pub skipped_tracks: crate::persistence::SkippedTracksMap,
    pub connect_devices: Vec<spite_engine::personal_api::Device>,
    pub connect_devices_loading: bool,
    pub connect_devices_error: Option<String>,
    pub devices_popover_open: bool,
    pub mini_player_mode: bool,

    pub now_playing_open: bool,
    pub now_playing_progress: f32,
    pub now_playing_tab: NowPlayingTab,
    pub theme_picker_open: bool,
    pub right_drawer_tab: RightDrawerTab,
    pub spin_angle: f32,
    pub last_frame_at: Option<Instant>,

    pub route: Route,
    pub history_back: Vec<Route>,
    pub history_forward: Vec<Route>,

    pub opened_auth_url: String,
    pub drag_seek_ms: Option<u32>,
    pub toasts: Vec<Toast>,
}

impl Default for AppData {
    fn default() -> Self {
        Self {
            playback: PlaybackState::default(),
            position_ms: 0,
            position_updated_at: None,
            duration_ms: 0,
            volume: 50,
            muted_restore_volume: None,
            soloist: SoloistStatus::default(),
            soloist_key_draft: String::new(),
            dismissed_error: None,
            personal_api: PersonalApiStatus::default(),
            client_id_draft: String::new(),
            connect_devices_scope: true,
            saved_uris: HashMap::new(),
            pending_save_checks: HashSet::new(),
            playlist_tree: Vec::new(),
            playlist_tree_loading: false,
            playlist_tree_error: None,
            playlist_meta: HashMap::new(),
            expanded_folders: HashSet::new(),
            playlists: HashMap::new(),
            loading_playlists: HashSet::new(),
            liked_tracks: Vec::new(),
            liked_next_cursor: None,
            liked_loading: false,
            liked_error: None,
            local_tracks: Vec::new(),
            local_scanning: false,
            followed_artists: Vec::new(),
            followed_artists_loading: false,
            followed_artists_error: None,
            home_recommendations: Vec::new(),
            home_recs_loading: false,
            home_recs_seed: String::new(),
            recent_tracks: Vec::new(),
            recent_loading: false,
            pending_play_playlist: None,
            has_authenticated_once: false,
            list_filter: String::new(),
            list_sort: TrackSort::Default,
            albums: HashMap::new(),
            loading_albums: HashSet::new(),
            artists: HashMap::new(),
            loading_artists: HashSet::new(),
            search_query: String::new(),
            search_results: HashMap::new(),
            loading_searches: HashSet::new(),
            focus_search: false,
            lyrics_cache: HashMap::new(),
            loading_lyrics: HashSet::new(),
            presets: Vec::new(),
            active_art: None,
            discord_client_id_draft: String::new(),
            discord_status: "Disabled".to_owned(),
            lb_token_draft: String::new(),
            lastfm_key_draft: String::new(),
            lastfm_secret_draft: String::new(),
            scrobble_status: crate::scrobble::ScrobbleStatus::default(),
            output_devices: Vec::new(),
            dsp_popover_open: false,
            custom_preset_name_draft: String::new(),
            saved_queues: Vec::new(),
            skipped_tracks: HashMap::new(),
            connect_devices: Vec::new(),
            connect_devices_loading: false,
            connect_devices_error: None,
            devices_popover_open: false,
            mini_player_mode: false,
            now_playing_open: false,
            now_playing_progress: 0.0,
            now_playing_tab: NowPlayingTab::Lyrics,
            theme_picker_open: false,
            right_drawer_tab: RightDrawerTab::Queue,
            spin_angle: 0.0,
            last_frame_at: None,
            route: Route::Home,
            history_back: Vec::new(),
            history_forward: Vec::new(),
            opened_auth_url: String::new(),
            drag_seek_ms: None,
            toasts: Vec::new(),
        }
    }
}

impl AppData {
    pub fn current_track(&self) -> Option<&Track> {
        self.playback
            .current_index
            .and_then(|idx| self.playback.queue.get(idx))
    }

    pub fn active_lyric_line_text(&self) -> Option<String> {
        let track = self.current_track()?;
        let lyrics = self.lyrics_cache.get(&track.uri)?.as_ref().ok()?.as_ref()?;
        let idx = lyrics.active_line_at(self.display_position_ms())?;
        let text = lyrics.lines.get(idx)?.text.trim();
        if text.is_empty() {
            None
        } else {
            Some(text.to_owned())
        }
    }

    pub fn context_display_title(&self, context: &str) -> (String, String) {
        if let Some(pid) = context.strip_prefix("playlist:") {
            if let Some(Ok(detail)) = self.playlists.get(pid) {
                return (
                    detail.playlist.name.clone(),
                    playlist_cover_url(&detail.playlist).to_owned(),
                );
            }
            if let Some(pl) = self.playlist_meta.get(pid) {
                return (pl.name.clone(), playlist_cover_url(pl).to_owned());
            }
        } else if let Some(aid) = context.strip_prefix("album:") {
            if let Some(Ok(detail)) = self.albums.get(aid) {
                return (detail.album.name.clone(), detail.album.cover_url.clone());
            }
        } else if let Some(arid) = context.strip_prefix("artist:") {
            if let Some(Ok(detail)) = self.artists.get(arid) {
                return (detail.artist.name.clone(), detail.artist.cover_url.clone());
            }
        } else if context == "liked" {
            let cover = self
                .current_track()
                .map(|t| t.cover_url.clone())
                .unwrap_or_default();
            return ("Liked Songs".to_owned(), cover);
        } else if context == "local" {
            let cover = self
                .current_track()
                .map(|t| t.cover_url.clone())
                .unwrap_or_default();
            return ("Local Files".to_owned(), cover);
        } else if context == "home:quick_picks" {
            let cover = self
                .current_track()
                .map(|t| t.cover_url.clone())
                .unwrap_or_default();
            return ("Quick Picks".to_owned(), cover);
        } else if context == "home:recent" {
            let cover = self
                .current_track()
                .map(|t| t.cover_url.clone())
                .unwrap_or_default();
            return ("Listen Again".to_owned(), cover);
        } else if context == "home:recommendations" {
            let cover = self
                .current_track()
                .map(|t| t.cover_url.clone())
                .unwrap_or_default();
            return ("Recommended".to_owned(), cover);
        }

        if let Some(track) = self.current_track() {
            let title = if !track.album_name.is_empty() {
                track.album_name.clone()
            } else {
                track.name.clone()
            };
            (title, track.cover_url.clone())
        } else {
            ("Saved Queue".to_owned(), String::new())
        }
    }

    pub fn display_position_ms(&self) -> u32 {
        if let Some(drag) = self.drag_seek_ms {
            return drag;
        }
        let base = self.position_ms;
        if !self.playback.playing || self.playback.buffering {
            return base;
        }
        let Some(at) = self.position_updated_at else {
            return base;
        };
        let elapsed_ms =
            (at.elapsed().as_secs_f32() * 1000.0 * self.playback.audible_playback_speed.max(0.1))
                as u32;
        let max_dur = self.display_duration_ms();
        if max_dur > 0 {
            base.saturating_add(elapsed_ms).min(max_dur)
        } else {
            base.saturating_add(elapsed_ms)
        }
    }

    pub fn display_duration_ms(&self) -> u32 {
        if self.duration_ms > 0 {
            self.duration_ms
        } else {
            self.current_track().map_or(0, |t| t.duration_ms)
        }
    }

    pub fn push_toast(&mut self, message: impl Into<String>, is_error: bool) {
        self.toasts.push(Toast {
            message: message.into(),
            is_error,
            until: Instant::now() + std::time::Duration::from_secs(4),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn update_playlist_covers(&mut self, updated: Vec<Playlist>) {
        if updated.is_empty() {
            return;
        }
        let mut by_id: HashMap<String, Playlist> = HashMap::new();
        for pl in updated {
            if pl.id.is_empty() {
                continue;
            }
            self.playlist_meta.insert(pl.id.clone(), pl.clone());
            by_id.insert(pl.id.clone(), pl);
        }
        apply_covers_to_tree(&mut self.playlist_tree, &by_id);
    }

    pub fn flattened_playlists(&self) -> Vec<Playlist> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        collect_non_empty_playlists(&self.playlist_tree, &self.playlist_meta, &mut seen, &mut out);
        out
    }
}

pub fn playlist_cover_url(pl: &Playlist) -> &str {
    if !pl.cover_url.is_empty() {
        pl.cover_url.as_str()
    } else {
        pl.cover_urls.first().map_or("", String::as_str)
    }
}

fn apply_covers_to_tree(nodes: &mut [RootlistNode], by_id: &HashMap<String, Playlist>) {
    for node in nodes {
        match node {
            RootlistNode::Playlist { playlist } => {
                if let Some(updated) = by_id.get(&playlist.id) {
                    playlist.fill_artwork(updated);
                    if playlist.tracks_total == 0 && updated.tracks_total > 0 {
                        playlist.tracks_total = updated.tracks_total;
                    }
                    if playlist.description.is_empty() && !updated.description.is_empty() {
                        playlist.description.clone_from(&updated.description);
                    }
                    if !updated.owner.is_empty() {
                        playlist.owner.clone_from(&updated.owner);
                    }
                }
            }
            RootlistNode::Folder { children, .. } => apply_covers_to_tree(children, by_id),
        }
    }
}

fn collect_non_empty_playlists(
    nodes: &[RootlistNode],
    meta: &HashMap<String, Playlist>,
    seen: &mut HashSet<String>,
    out: &mut Vec<Playlist>,
) {
    for node in nodes {
        match node {
            RootlistNode::Playlist { playlist } => {
                if playlist.id.is_empty() || playlist.name.trim().is_empty() {
                    continue;
                }
                if seen.insert(playlist.id.clone()) {
                    let mut merged = playlist.clone();
                    if let Some(hydrated) = meta.get(&playlist.id) {
                        merged.fill_artwork(hydrated);
                        if merged.tracks_total == 0 {
                            merged.tracks_total = hydrated.tracks_total;
                        }
                        if merged.owner.is_empty() {
                            merged.owner.clone_from(&hydrated.owner);
                        }
                    }
                    out.push(merged);
                }
            }
            RootlistNode::Folder { children, .. } => {
                collect_non_empty_playlists(children, meta, seen, out);
            }
        }
    }
}

pub fn format_ms(ms: u32) -> String {
    let total_secs = ms / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    if mins >= 60 {
        let hours = mins / 60;
        let rem_mins = mins % 60;
        format!("{hours}:{rem_mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

pub fn cover_box(
    ui: &mut Ui,
    covers: &mut CoverCache,
    url: &str,
    size: Vec2,
    rounding: f32,
    tokens: &ThemeTokens,
) -> egui::Response {
    let rounding_u8 = rounding.clamp(0.0, 255.0) as u8;
    if let Some(tex) = covers.get(url) {
        let resp = ui.add(
            Image::new(tex)
                .fit_to_exact_size(size)
                .corner_radius(CornerRadius::same(rounding_u8)),
        );
        ui.painter().rect_stroke(
            resp.rect,
            CornerRadius::same(rounding_u8),
            Stroke::new(1.0, tokens.border),
            egui::StrokeKind::Inside,
        );
        resp
    } else {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
        if ui.is_rect_visible(rect) {
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(rounding_u8),
                tokens.surface,
            );
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(rounding_u8),
                Stroke::new(1.0, tokens.border),
                egui::StrokeKind::Inside,
            );
            icons::paint_icon(
                ui.painter(),
                rect.center(),
                (size.y * 0.42).clamp(14.0, 44.0),
                Icon::MusicNote,
                tokens.text_faint,
            );
        }
        resp
    }
}

pub fn link_label(ui: &mut Ui, text: &str, color: Color32, size: f32) -> egui::Response {
    let resp = ui.add(
        egui::Label::new(RichText::new(text).font(fonts::regular(size)).color(color))
            .sense(Sense::click())
            .truncate(),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let rect = resp.rect;
        ui.painter().line_segment(
            [Pos2::new(rect.left(), rect.bottom()), Pos2::new(rect.right(), rect.bottom())],
            Stroke::new(1.0, color),
        );
    }
    resp
}

pub fn card_frame(tokens: &ThemeTokens) -> egui::Frame {
    egui::Frame::NONE
        .fill(tokens.card_bg)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(20))
}
