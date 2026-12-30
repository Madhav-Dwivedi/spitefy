use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use egui::{Color32, Pos2, Vec2};
use spite_api::{Album, ConnectQueue, Playlist, TimeRange};
use spite_core::{
    AlbumSummary, AppState, ArtistDetail, ArtistSummary, DiscoverFeed, DuplicateHit, HistoryEntry,
    HomeDashboard, LibraryOverview, ListeningStats, Lyrics, PersonalMix, PlaylistSummary,
    SearchBundle, SmartPlaylistSpec, StatsRange, StorageUsageSummary, TrackRef,
};
use spite_discovery::{
    CreatedForPlaylist, DiscoveryPopularity, FlowMode, RadioMixResult, ResolvedLbPlaylist,
};
use spite_store::{BlocklistEntry, PlaylistFolder};

use crate::views::track_table::{GroupBy, TrackGroups, TrackTable};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupStep {
    Spotify,
    Soloist,
    Finish,
}

impl SetupStep {
    pub fn default_for(app: &AppState) -> Self {
        if !app.auth.connected {
            Self::Spotify
        } else if matches!(
            app.soloist.state,
            spite_soloist::SoloistState::NeedsPairing | spite_soloist::SoloistState::Ready
        ) {
            Self::Finish
        } else {
            Self::Soloist
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackSelectionState {
    pub selected: std::collections::BTreeSet<usize>,
    pub anchor: Option<usize>,
}

#[allow(dead_code)]
impl TrackSelectionState {
    pub fn clear(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    pub fn len(&self) -> usize {
        self.selected.len()
    }

    pub fn contains(&self, idx: usize) -> bool {
        self.selected.contains(&idx)
    }

    pub fn select_all(&mut self, count: usize) {
        self.selected.clear();
        for i in 0..count {
            self.selected.insert(i);
        }
        self.anchor = if count > 0 { Some(0) } else { None };
    }

    pub fn handle_click(&mut self, idx: usize, ctrl: bool, shift: bool) {
        if shift {
            let start = self.anchor.unwrap_or(idx);
            let (lo, hi) = if start <= idx {
                (start, idx)
            } else {
                (idx, start)
            };
            if !ctrl {
                self.selected.clear();
            }
            for i in lo..=hi {
                self.selected.insert(i);
            }
            if self.anchor.is_none() {
                self.anchor = Some(idx);
            }
        } else if ctrl {
            if !self.selected.remove(&idx) {
                self.selected.insert(idx);
            }
            self.anchor = Some(idx);
        } else {
            self.selected.clear();
            self.selected.insert(idx);
            self.anchor = Some(idx);
        }
    }
}

#[derive(Clone, Debug)]
pub enum ContextMenuTarget {
    Track {
        track: TrackRef,
        /// Playlist ID and position in it when opened from an owned playlist.
        playlist_ctx: Option<(String, usize)>,
    },
    Playlist(PlaylistSummary),
    Album(AlbumSummary),
    Artist(ArtistSummary),
}

#[derive(Clone, Debug)]
pub struct ContextMenuState {
    pub pos: Pos2,
    pub target: ContextMenuTarget,
    pub opened_frame: u64,
}

#[derive(Clone, Debug)]
pub struct PlaylistDrag {
    pub playlist_id: String,
    pub from_idx: usize,
    pub snapshot_id: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TrackDrag {
    pub tracks: Vec<TrackRef>,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Setup,
    Home,
    Discover,
    Search,
    Library,
    Stats,
    ThemeStudio,
    Playlist(String),
    Album(String),
    Artist(String),
    Mix(String),
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryTab {
    Playlists,
    SavedTracks,
    SavedAlbums,
    FollowedArtists,
    LocalFiles,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawerTab {
    Queue,
    Lyrics,
    Devices,
    History,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackSort {
    Default,
    Title,
    Artist,
    Album,
    Duration,
}

impl TrackSort {
    pub const ALL: [Self; 5] = [
        Self::Default,
        Self::Title,
        Self::Artist,
        Self::Album,
        Self::Duration,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Title => "Title",
            Self::Artist => "Artist",
            Self::Album => "Album",
            Self::Duration => "Duration",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SleepTimer {
    pub end_time_secs: Option<f64>,
    pub after_current_track: bool,
    pub last_track_uri: Option<String>,
    pub last_generation: u64,
}

impl SleepTimer {
    pub fn crossed_boundary(&self, uri: &Option<String>, generation: u64) -> bool {
        uri.is_some() && (self.last_track_uri != *uri || self.last_generation != generation)
    }

    pub fn is_active(&self) -> bool {
        self.end_time_secs.is_some() || self.after_current_track
    }

    pub fn clear(&mut self) {
        self.end_time_secs = None;
        self.after_current_track = false;
        self.last_track_uri = None;
    }

    pub fn remaining_label(&self, now_secs: f64) -> Option<String> {
        if self.after_current_track {
            return Some("End of track".to_owned());
        }
        let end = self.end_time_secs?;
        let rem = (end - now_secs).max(0.0).ceil() as u64;
        let mins = rem / 60;
        let secs = rem % 60;
        if mins >= 60 {
            Some(format!("{}h {:02}m", mins / 60, mins % 60))
        } else {
            Some(format!("{mins}:{secs:02}"))
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RadioSeedKind {
    #[default]
    Artist,
    Track,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NowPlayingTab {
    Lyrics,
    Art,
    Queue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsCategory {
    Appearance,
    Playback,
    Window,
    Shortcuts,
    Spotify,
    Discovery,
    Integrations,
    Data,
}

impl SettingsCategory {
    pub const ALL: [Self; 8] = [
        Self::Appearance,
        Self::Playback,
        Self::Window,
        Self::Shortcuts,
        Self::Spotify,
        Self::Discovery,
        Self::Integrations,
        Self::Data,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Playback => "Playback & Audio",
            Self::Window => "Window & Chrome",
            Self::Shortcuts => "Shortcuts & Hotkeys",
            Self::Spotify => "Spotify & Soloist",
            Self::Discovery => "Discovery & Autoplay",
            Self::Integrations => "Integrations & Scrobbling",
            Self::Data => "Storage & Diagnostics",
        }
    }
}

pub struct UiState {
    pub route: Route,
    pub back_stack: Vec<Route>,
    pub forward_stack: Vec<Route>,
    pub app: AppState,

    pub home: HomeDashboard,
    pub home_loaded: bool,
    pub top_tracks_range: TimeRange,

    pub discover: DiscoverFeed,
    pub discover_loaded: bool,
    pub fresh_days: u16,
    pub radio_seed_kind: RadioSeedKind,
    pub radio_seed_artist: String,
    pub radio_seed_track: String,
    pub radio_popularity: DiscoveryPopularity,
    pub radio_flow: FlowMode,
    pub radio_energy_preset: Option<f32>,
    pub radio_valence_preset: Option<f32>,
    pub radio_bpm_input: String,
    pub radio_dials_open: bool,
    pub radio_mix: Option<RadioMixResult>,
    pub radio_generation: u64,
    pub radio_auto_play_gen: Option<u64>,
    pub home_mix_loading: bool,
    pub active_mix: Option<PersonalMix>,
    pub pending_genre_mix_slug: Option<String>,
    pub made_for_you_loading: bool,
    pub lb_selected_playlist: Option<CreatedForPlaylist>,
    pub lb_playlist_resolved: Option<ResolvedLbPlaylist>,
    pub lb_playlist_loading: bool,
    pub lastfm_key_input: String,
    pub blocklist_entries: Vec<BlocklistEntry>,
    pub blocklist_loaded: bool,

    pub title_search_input: String,
    pub search_input: String,
    pub active_search_query: String,
    pub search_debounce_at: Option<f64>,
    pub search_scope: u8, // 0=All, 1=Local, 2=Songs, 3=Artists, 4=Albums, 5=Playlists
    pub search: SearchBundle,

    pub library: LibraryOverview,
    pub library_loaded: bool,
    pub library_tab: LibraryTab,
    pub liked_sort: TrackSort,
    pub local_tracks: Arc<Vec<TrackRef>>,
    /// Liked Songs loaded so far.
    pub saved_tracks: Arc<Vec<TrackRef>>,
    /// The track table on screen, see `views::track_table`.
    pub track_table: Option<Arc<TrackTable>>,
    pub local_groups: Option<(Arc<TrackTable>, GroupBy, Arc<TrackGroups>)>,
    pub local_search: Option<Arc<TrackTable>>,
    pub local_loaded: bool,
    pub local_scan_loading: bool,
    pub local_sort: TrackSort,
    pub local_dir_input: String,
    pub local_sub_tab: u8,
    pub local_group_filter: Option<String>,
    pub eq_popover_open: bool,
    pub shortcut_capture_target: Option<(bool, String)>,
    pub local_audio_devices: Vec<String>,
    pub local_audio_devices_loaded: bool,
    pub storage_usage: Option<StorageUsageSummary>,
    pub storage_usage_loaded: bool,
    pub proxy_mode_input: String,
    pub proxy_url_input: String,
    pub had_initial_playback: bool,
    pub last_notified_track_uri: Option<String>,
    pub release_radar_notified: bool,
    pub theme_studio: crate::views::theme_studio::ThemeStudioDraft,

    pub pending_playlist_edits: HashSet<String>,
    pub playlist_detail: Option<Arc<Playlist>>,
    pub playlist_following: Option<bool>,
    pub playlist_sort: TrackSort,
    pub album_detail: Option<Arc<Album>>,
    pub album_saved: bool,
    pub artist_detail: Option<Arc<ArtistDetail>>,

    pub connect_queue: Option<ConnectQueue>,
    pub last_queue_track_uri: Option<String>,
    pub listening_history: Vec<HistoryEntry>,
    pub history_loaded: bool,
    pub loading_history: bool,
    pub loading_more: bool,
    pub saved_track_ids: HashSet<String>,

    pub playlist_folders: Vec<PlaylistFolder>,
    pub folders_loaded: bool,
    pub create_folder_open: bool,
    pub new_folder_name: String,
    pub rename_folder_id: Option<String>,
    pub rename_folder_name: String,
    pub import_folders_open: bool,
    pub import_folders_json: String,
    pub sidebar_drag_playlist_id: Option<String>,
    pub sidebar_drag_width: Option<f32>,
    pub track_selection: TrackSelectionState,

    pub drawer_open: bool,
    pub drawer_tab: DrawerTab,
    pub now_playing_open: bool,
    pub now_playing_tab: NowPlayingTab,
    pub np_opened_at: f64,
    pub sidebar_collapsed: bool,
    pub sidebar_width: f32,
    pub settings_tab: SettingsCategory,

    pub lyrics_cache: HashMap<String, Result<Option<Lyrics>, String>>,
    pub loading_lyrics: HashSet<String>,
    pub last_backdrop_cover: String,
    pub cover_accent: Option<Color32>,
    pub art_brightness: f32,
    pub art_changed_secs: f64,
    pub volume_muted_restore: Option<u8>,

    pub bg_time: f64,
    pub layer_time: f64,
    pub last_frame: f64,
    pub page_changed_secs: f64,
    pub page_scrolled: f32,
    pub reset_page_scroll: bool,
    #[allow(dead_code)]
    pub page_insets: [f32; 2],

    pub setup_step: SetupStep,
    pub setup_saving: bool,
    pub setup_client_id_input: String,
    pub soloist_key_input: String,
    pub lb_user_input: String,
    pub lb_token_input: String,
    pub discord_client_id_input: String,
    pub lastfm_api_key_input: String,
    pub lastfm_api_secret_input: String,
    pub lastfm_auth_pending: bool,
    pub cache_limit_input: String,
    pub jam_invite_input: String,
    pub jam_banner_dismissed: bool,
    pub last_remote_device_id: Option<String>,
    pub update_state: spite_core::UpdateState,
    pub update_notes_expanded: bool,
    pub update_checked_startup: bool,

    pub create_playlist_open: bool,
    pub new_playlist_name: String,
    pub new_playlist_desc: String,
    pub new_playlist_public: bool,

    pub edit_playlist_open: bool,
    pub edit_playlist_name: String,
    pub edit_playlist_desc: String,
    pub edit_playlist_public: bool,

    pub add_to_playlist_uri: Option<String>,
    pub duplicate_add_confirm: Option<(String, String)>,
    pub focus_search_box: bool,
    pub sleep_timer: SleepTimer,
    pub sleep_end_of_track_synced: bool,
    pub sleep_menu_open: bool,
    pub last_nav_action_secs: f64,

    pub mini_player: bool,
    pub mini_always_on_top: bool,
    pub mini_player_mode: u8, // 0=Card, 1=MicroBar, 2=LyricsStrip
    pub saved_window_size: Option<Vec2>,
    pub saved_window_maximized: bool,

    pub command_palette_open: bool,
    pub command_palette_query: String,
    pub command_palette_selected: usize,
    pub command_palette_focus: bool,

    pub page_filter_open: bool,
    pub page_filter_query: String,
    pub page_filter_focus: bool,

    pub settings_overlay_open: bool,
    pub context_menu: Option<ContextMenuState>,
    pub playlist_drag: Option<PlaylistDrag>,
    pub track_drag: Option<TrackDrag>,

    pub loading_home: bool,
    pub loading_discover: bool,
    pub loading_radio: bool,
    pub loading_search: bool,
    pub loading_library: bool,
    pub loading_detail: bool,
    pub loading_queue: bool,

    // Listening stats & Smart playlists / Duplicate cleaner
    pub stats_range: StatsRange,
    pub listening_stats: Option<ListeningStats>,
    pub loading_stats: bool,
    pub history_import_path: String,
    pub history_import_open: bool,
    pub smart_playlists: Vec<SmartPlaylistSpec>,
    pub smart_playlists_loaded: bool,
    pub active_smart_playlist_id: Option<String>,
    pub active_smart_tracks: Vec<TrackRef>,
    pub smart_playlist_modal_open: bool,
    pub smart_playlist_draft: SmartPlaylistSpec,
    pub smart_playlist_limit_input: String,
    pub duplicate_modal_open: bool,
    pub duplicate_playlist_id: String,
    /// Position in the playlist of each entry in `duplicate_tracks_ref`.
    pub duplicate_positions: Vec<usize>,
    pub duplicate_playlist_owned: bool,
    pub duplicate_tracks_ref: Vec<TrackRef>,
    pub duplicate_hits: Vec<DuplicateHit>,
    pub duplicate_selected: std::collections::BTreeSet<usize>,

    pub toast: Option<(bool, String, f64)>,
}

impl UiState {
    pub fn remove_liked_track(&mut self, id: &str) {
        self.saved_track_ids.remove(id);
        Arc::make_mut(&mut self.saved_tracks).retain(|t| t.id != id);
        self.library.saved_tracks_total = self.library.saved_tracks_total.saturating_sub(1);
    }

    pub fn refresh_stats_after_import(&mut self) -> StatsRange {
        self.loading_stats = true;
        self.stats_range
    }

    pub fn new(initial_app: AppState, dotenv_client_id: Option<String>) -> Self {
        // Offline first-run users should reopen their library instead of a sign-in prompt.
        let offline = initial_app.settings.setup_completed
            && !initial_app.auth.connected
            && initial_app.settings.spotify_client_id.is_empty();
        let initial_route = if !initial_app.settings.setup_completed {
            Route::Setup
        } else if offline {
            Route::Library
        } else {
            Route::Home
        };
        let setup_step = SetupStep::default_for(&initial_app);
        let client_id_prefill = if !initial_app.settings.spotify_client_id.is_empty() {
            initial_app.settings.spotify_client_id.clone()
        } else if !initial_app.auth.client_id.is_empty() {
            initial_app.auth.client_id.clone()
        } else {
            dotenv_client_id.unwrap_or_default()
        };
        let lb_user_input = initial_app.settings.listenbrainz_username.clone();
        let discord_client_id_input = initial_app.settings.discord_client_id.clone();
        let lastfm_api_key_input = initial_app.settings.lastfm_api_key.clone();
        let radio_popularity =
            DiscoveryPopularity::from_key(&initial_app.settings.discovery_popularity);
        let cache_limit_input = initial_app.settings.soloist_cache_limit_mb.to_string();
        let proxy_mode_input = initial_app.settings.proxy_mode.clone();
        let proxy_url_input = initial_app.settings.proxy_url.clone();
        let last_notified_track_uri = initial_app
            .playback
            .current_track
            .as_ref()
            .map(|t| t.uri.clone());
        let sidebar_collapsed = initial_app.settings.sidebar_collapsed;
        let sidebar_width = initial_app.settings.sidebar_width.clamp(180.0, 360.0);

        Self {
            route: initial_route,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            app: initial_app,
            home: HomeDashboard::default(),
            home_loaded: false,
            top_tracks_range: TimeRange::ShortTerm,
            discover: DiscoverFeed::default(),
            discover_loaded: false,
            fresh_days: 14,
            radio_seed_kind: RadioSeedKind::Artist,
            radio_seed_artist: String::new(),
            radio_seed_track: String::new(),
            radio_popularity,
            radio_flow: FlowMode::Default,
            radio_energy_preset: None,
            radio_valence_preset: None,
            radio_bpm_input: String::new(),
            radio_dials_open: false,
            radio_mix: None,
            radio_generation: 0,
            radio_auto_play_gen: None,
            home_mix_loading: false,
            active_mix: None,
            pending_genre_mix_slug: None,
            made_for_you_loading: false,
            lb_selected_playlist: None,
            lb_playlist_resolved: None,
            lb_playlist_loading: false,
            lastfm_key_input: String::new(),
            blocklist_entries: Vec::new(),
            blocklist_loaded: false,
            title_search_input: String::new(),
            search_input: String::new(),
            active_search_query: String::new(),
            search_debounce_at: None,
            search_scope: 0,
            search: SearchBundle::default(),
            library: LibraryOverview::default(),
            library_loaded: false,
            library_tab: if offline {
                LibraryTab::LocalFiles
            } else {
                LibraryTab::Playlists
            },
            liked_sort: TrackSort::Default,
            local_tracks: Arc::default(),
            saved_tracks: Arc::default(),
            track_table: None,
            local_groups: None,
            local_search: None,
            local_loaded: false,
            local_scan_loading: false,
            local_sort: TrackSort::Default,
            local_dir_input: String::new(),
            local_sub_tab: 0,
            local_group_filter: None,
            eq_popover_open: false,
            shortcut_capture_target: None,
            local_audio_devices: Vec::new(),
            local_audio_devices_loaded: false,
            storage_usage: None,
            storage_usage_loaded: false,
            proxy_mode_input,
            proxy_url_input,
            had_initial_playback: false,
            last_notified_track_uri,
            release_radar_notified: false,
            theme_studio: crate::views::theme_studio::ThemeStudioDraft::default(),
            pending_playlist_edits: HashSet::new(),
            playlist_detail: None,
            playlist_following: None,
            playlist_sort: TrackSort::Default,
            album_detail: None,
            album_saved: false,
            artist_detail: None,
            connect_queue: None,
            last_queue_track_uri: None,
            listening_history: Vec::new(),
            history_loaded: false,
            loading_history: false,
            loading_more: false,
            saved_track_ids: HashSet::new(),
            playlist_folders: Vec::new(),
            folders_loaded: false,
            create_folder_open: false,
            new_folder_name: String::new(),
            rename_folder_id: None,
            rename_folder_name: String::new(),
            import_folders_open: false,
            import_folders_json: String::new(),
            sidebar_drag_playlist_id: None,
            sidebar_drag_width: None,
            track_selection: TrackSelectionState::default(),
            drawer_open: false,
            drawer_tab: DrawerTab::Queue,
            now_playing_open: false,
            now_playing_tab: NowPlayingTab::Lyrics,
            np_opened_at: 0.0,
            sidebar_collapsed,
            sidebar_width,
            settings_tab: SettingsCategory::Appearance,
            lyrics_cache: HashMap::new(),
            loading_lyrics: HashSet::new(),
            last_backdrop_cover: String::new(),
            cover_accent: None,
            art_brightness: 0.3,
            art_changed_secs: -10.0,
            volume_muted_restore: None,
            bg_time: 0.0,
            layer_time: 0.0,
            last_frame: 0.0,
            page_changed_secs: 0.0,
            page_scrolled: 0.0,
            reset_page_scroll: true,
            page_insets: [72.0, 96.0],
            setup_step,
            setup_saving: false,
            setup_client_id_input: client_id_prefill,
            soloist_key_input: String::new(),
            lb_user_input,
            lb_token_input: String::new(),
            discord_client_id_input,
            lastfm_api_key_input,
            lastfm_api_secret_input: String::new(),
            lastfm_auth_pending: false,
            cache_limit_input,
            jam_invite_input: String::new(),
            jam_banner_dismissed: false,
            last_remote_device_id: None,
            update_state: spite_core::UpdateState::Idle,
            update_notes_expanded: false,
            update_checked_startup: false,
            create_playlist_open: false,
            new_playlist_name: String::new(),
            new_playlist_desc: String::new(),
            new_playlist_public: false,
            edit_playlist_open: false,
            edit_playlist_name: String::new(),
            edit_playlist_desc: String::new(),
            edit_playlist_public: false,
            add_to_playlist_uri: None,
            duplicate_add_confirm: None,
            focus_search_box: false,
            sleep_timer: SleepTimer::default(),
            sleep_end_of_track_synced: false,
            sleep_menu_open: false,
            last_nav_action_secs: -10.0,
            mini_player: false,
            mini_always_on_top: true,
            mini_player_mode: 0,
            saved_window_size: None,
            saved_window_maximized: false,
            command_palette_open: false,
            command_palette_query: String::new(),
            command_palette_selected: 0,
            command_palette_focus: false,
            page_filter_open: false,
            page_filter_query: String::new(),
            page_filter_focus: false,
            settings_overlay_open: false,
            context_menu: None,
            playlist_drag: None,
            track_drag: None,
            loading_home: false,
            loading_discover: false,
            loading_radio: false,
            loading_search: false,
            loading_library: false,
            loading_detail: false,
            loading_queue: false,
            stats_range: StatsRange::Days30,
            listening_stats: None,
            loading_stats: false,
            history_import_path: String::new(),
            history_import_open: false,
            smart_playlists: Vec::new(),
            smart_playlists_loaded: false,
            active_smart_playlist_id: None,
            active_smart_tracks: Vec::new(),
            smart_playlist_modal_open: false,
            smart_playlist_draft: SmartPlaylistSpec::default(),
            smart_playlist_limit_input: String::new(),
            duplicate_modal_open: false,
            duplicate_playlist_id: String::new(),
            duplicate_positions: Vec::new(),
            duplicate_playlist_owned: false,
            duplicate_tracks_ref: Vec::new(),
            duplicate_hits: Vec::new(),
            duplicate_selected: std::collections::BTreeSet::new(),
            toast: None,
        }
    }

    pub fn navigate(&mut self, next: Route) {
        if self.route == next {
            return;
        }
        if next == Route::Setup {
            self.setup_step = SetupStep::default_for(&self.app);
        }
        if self.route == Route::Setup {
            self.soloist_key_input.clear();
        }
        let prev = std::mem::replace(&mut self.route, next);
        self.back_stack.push(prev);
        if self.back_stack.len() > 50 {
            self.back_stack.remove(0);
        }
        self.forward_stack.clear();
        self.page_changed_secs = self.last_frame;
        self.page_scrolled = 0.0;
        self.reset_page_transient();
    }

    pub fn go_back(&mut self) -> bool {
        if let Some(prev) = self.back_stack.pop() {
            let cur = std::mem::replace(&mut self.route, prev);
            self.forward_stack.push(cur);
            self.page_changed_secs = self.last_frame;
            self.page_scrolled = 0.0;
            self.reset_page_transient();
            true
        } else {
            false
        }
    }

    pub fn go_forward(&mut self) -> bool {
        if let Some(next) = self.forward_stack.pop() {
            let cur = std::mem::replace(&mut self.route, next);
            self.back_stack.push(cur);
            self.page_changed_secs = self.last_frame;
            self.page_scrolled = 0.0;
            self.reset_page_transient();
            true
        } else {
            false
        }
    }

    fn reset_page_transient(&mut self) {
        self.reset_page_scroll = true;
        self.page_filter_open = false;
        self.page_filter_query.clear();
        self.page_filter_focus = false;
        self.edit_playlist_open = false;
        self.context_menu = None;
        self.playlist_drag = None;
        self.track_drag = None;
        self.sidebar_drag_playlist_id = None;
        self.track_selection.clear();
        self.duplicate_add_confirm = None;
        self.shortcut_capture_target = None;
    }

    pub fn open_context_menu(&mut self, ctx: &egui::Context, pos: Pos2, target: ContextMenuTarget) {
        self.context_menu = Some(ContextMenuState {
            pos,
            target,
            opened_frame: ctx.cumulative_frame_nr(),
        });
    }

    /// Drops everything loaded from the Spotify account that was signed out.
    pub fn forget_account(&mut self) {
        self.library = LibraryOverview::default();
        self.library_loaded = false;
        self.saved_tracks = Arc::default();
        self.saved_track_ids.clear();
        self.home = HomeDashboard::default();
        self.home_loaded = false;
        self.discover = DiscoverFeed::default();
        self.discover_loaded = false;
        self.search = SearchBundle::default();
        self.pending_playlist_edits.clear();
        self.playlist_detail = None;
        self.playlist_following = None;
        self.album_detail = None;
        self.artist_detail = None;
        self.connect_queue = None;
        self.active_mix = None;
        self.pending_genre_mix_slug = None;
        self.track_table = None;
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((false, msg.into(), self.last_frame));
    }

    pub fn set_error(&mut self, msg: impl Into<String>) {
        self.toast = Some((true, msg.into(), self.last_frame));
    }

    pub fn is_pinned(&self, playlist_id: &str) -> bool {
        self.app
            .settings
            .pinned_playlists
            .iter()
            .any(|id| id == playlist_id)
    }

    pub fn is_jam_safe_queue(&self) -> bool {
        self.app.jam.companion_enabled && self.app.jam.safe_queue_mode
    }

    /// Returns `(projected_position_ms, duration_ms, is_playing)`.
    pub fn playback_progress(&self) -> (u32, u32, bool) {
        let snap = &self.app.playback;
        let is_playing = snap.status == spite_core::PlaybackStatus::Playing;
        let duration_ms = snap
            .current_track
            .as_ref()
            .map(|t| t.duration_ms)
            .unwrap_or(0);
        let pos_ms = if is_playing && snap.position.timestamp_ms > 0 {
            snap.position.projected_clamped(true, duration_ms)
        } else {
            snap.position
                .position_ms
                .min(duration_ms.max(snap.position.position_ms))
        };
        (pos_ms, duration_ms, is_playing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::format_ms;

    #[test]
    fn unlike_shifts_next_page_and_import_refreshes_selected_range() {
        let mut state = UiState::new(AppState::default(), None);
        state.library.saved_tracks_total = 60;
        state.saved_tracks = Arc::new(
            (0..30)
                .map(|i| TrackRef {
                    id: i.to_string(),
                    ..Default::default()
                })
                .collect(),
        );
        state.saved_track_ids.insert("4".into());
        state.remove_liked_track("4");
        assert_eq!(state.saved_tracks.len(), 29);
        assert_eq!(state.saved_tracks[4].id, "5");
        assert_eq!(state.library.saved_tracks_total, 59);
        assert!(!state.saved_track_ids.contains("4"));
        assert_eq!(state.refresh_stats_after_import(), StatsRange::Days30);
        assert!(state.loading_stats);
        state.stats_range = StatsRange::AllTime;
        assert_eq!(state.refresh_stats_after_import(), StatsRange::AllTime);
    }

    #[test]
    fn sleep_timer_detects_a_repeated_track() {
        let timer = SleepTimer {
            last_track_uri: Some("same".into()),
            last_generation: 7,
            ..Default::default()
        };
        assert!(!timer.crossed_boundary(&timer.last_track_uri, 7));
        assert!(timer.crossed_boundary(&timer.last_track_uri, 8));
    }

    #[test]
    fn track_selection_supports_ctrl_shift_and_clear() {
        let mut sel = TrackSelectionState::default();
        sel.handle_click(2, false, false);
        assert_eq!(sel.len(), 1);
        assert!(sel.contains(2));

        sel.handle_click(5, false, true);
        assert_eq!(sel.len(), 4);
        assert!(sel.contains(2) && sel.contains(3) && sel.contains(4) && sel.contains(5));

        sel.handle_click(3, true, false);
        assert!(!sel.contains(3));
        assert_eq!(sel.len(), 3);

        sel.select_all(6);
        assert_eq!(sel.len(), 6);
        sel.clear();
        assert!(sel.is_empty());
    }

    #[test]
    fn route_history_back_and_forward_work() {
        let mut st = UiState::new(AppState::default(), None);
        assert_eq!(st.route, Route::Setup);
        st.navigate(Route::Home);
        st.navigate(Route::Discover);
        st.navigate(Route::Library);

        assert_eq!(st.route, Route::Library);
        assert!(st.go_back());
        assert_eq!(st.route, Route::Discover);
        assert!(st.go_back());
        assert_eq!(st.route, Route::Home);
        assert!(st.go_forward());
        assert_eq!(st.route, Route::Discover);

        st.navigate(Route::Settings);
        assert!(!st.go_forward());
        assert_eq!(st.route, Route::Settings);
    }

    #[test]
    fn formats_track_durations() {
        assert_eq!(format_ms(0), "0:00");
        assert_eq!(format_ms(185_000), "3:05");
        assert_eq!(format_ms(3_725_000), "1:02:05");
    }

    #[test]
    fn reset_page_transient_clears_sidebar_and_playlist_drags() {
        let mut st = UiState::new(AppState::default(), None);
        st.sidebar_drag_playlist_id = Some("pl-1".into());
        st.page_filter_open = true;
        st.page_filter_query = "filter".into();
        st.navigate(Route::Home);
        assert!(st.sidebar_drag_playlist_id.is_none());
        assert!(!st.page_filter_open);
        assert!(st.page_filter_query.is_empty());
    }

    #[test]
    fn setup_step_defaults_to_relevant_stage() {
        let mut app = AppState::default();
        assert_eq!(SetupStep::default_for(&app), SetupStep::Spotify);

        app.auth.connected = true;
        assert_eq!(SetupStep::default_for(&app), SetupStep::Soloist);

        app.soloist.state = spite_soloist::SoloistState::NeedsPairing;
        assert_eq!(SetupStep::default_for(&app), SetupStep::Finish);

        app.soloist.state = spite_soloist::SoloistState::Ready;
        assert_eq!(SetupStep::default_for(&app), SetupStep::Finish);
    }

    #[test]
    fn initial_route_requires_completed_setup_before_opening_home() {
        let mut app = AppState::default();
        app.auth.connected = true;
        let st = UiState::new(app.clone(), None);
        assert_eq!(st.route, Route::Setup);
        assert_eq!(st.setup_step, SetupStep::Soloist);

        app.settings.setup_completed = true;
        let st_done = UiState::new(app, None);
        assert_eq!(st_done.route, Route::Home);
    }
}
