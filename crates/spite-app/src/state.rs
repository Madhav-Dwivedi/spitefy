use std::collections::HashSet;

use spite_api::{Album, ConnectQueue, Playlist, TimeRange};
use spite_core::{
    AppState, ArtistDetail, DiscoverFeed, HomeDashboard, LibraryOverview, SearchBundle,
};
use spite_discovery::ArtistRadioResult;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Setup,
    Home,
    Discover,
    Search,
    Library,
    Playlist(String),
    Album(String),
    Artist(String),
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryTab {
    Playlists,
    SavedTracks,
    SavedAlbums,
    FollowedArtists,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawerTab {
    Queue,
    Devices,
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
    pub radio_seed_input: String,
    pub artist_radio: Option<ArtistRadioResult>,

    pub title_search_input: String,
    pub search_input: String,
    pub search: SearchBundle,

    pub library: LibraryOverview,
    pub library_loaded: bool,
    pub library_tab: LibraryTab,

    pub playlist_detail: Option<Playlist>,
    pub album_detail: Option<Album>,
    pub album_saved: bool,
    pub artist_detail: Option<ArtistDetail>,

    pub connect_queue: Option<ConnectQueue>,
    pub saved_track_ids: HashSet<String>,

    pub drawer_open: bool,
    pub drawer_tab: DrawerTab,

    pub setup_client_id_input: String,
    pub soloist_key_input: String,
    pub lb_user_input: String,
    pub cache_limit_input: String,

    pub create_playlist_open: bool,
    pub new_playlist_name: String,
    pub new_playlist_desc: String,
    pub new_playlist_public: bool,

    pub edit_playlist_open: bool,
    pub edit_playlist_name: String,
    pub edit_playlist_desc: String,
    pub edit_playlist_public: bool,

    pub add_to_playlist_uri: Option<String>,
    pub focus_search_box: bool,

    pub loading_home: bool,
    pub loading_discover: bool,
    pub loading_radio: bool,
    pub loading_search: bool,
    pub loading_library: bool,
    pub loading_detail: bool,
    pub loading_queue: bool,

    pub banner: Option<(bool, String)>,
}

impl UiState {
    pub fn new(initial_app: AppState, dotenv_client_id: Option<String>) -> Self {
        let initial_route = if initial_app.settings.setup_completed || initial_app.auth.connected {
            Route::Home
        } else {
            Route::Setup
        };
        let client_id_prefill = if !initial_app.settings.spotify_client_id.is_empty() {
            initial_app.settings.spotify_client_id.clone()
        } else {
            dotenv_client_id.unwrap_or_default()
        };
        let lb_user_input = initial_app.settings.listenbrainz_username.clone();
        let cache_limit_input = initial_app.settings.soloist_cache_limit_mb.to_string();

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
            radio_seed_input: String::new(),
            artist_radio: None,
            title_search_input: String::new(),
            search_input: String::new(),
            search: SearchBundle::default(),
            library: LibraryOverview {
                playlists: Vec::new(),
                saved_albums: Vec::new(),
                saved_tracks: Vec::new(),
                followed_artists: Vec::new(),
            },
            library_loaded: false,
            library_tab: LibraryTab::Playlists,
            playlist_detail: None,
            album_detail: None,
            album_saved: false,
            artist_detail: None,
            connect_queue: None,
            saved_track_ids: HashSet::new(),
            drawer_open: false,
            drawer_tab: DrawerTab::Queue,
            setup_client_id_input: client_id_prefill,
            soloist_key_input: String::new(),
            lb_user_input,
            cache_limit_input,
            create_playlist_open: false,
            new_playlist_name: String::new(),
            new_playlist_desc: String::new(),
            new_playlist_public: false,
            edit_playlist_open: false,
            edit_playlist_name: String::new(),
            edit_playlist_desc: String::new(),
            edit_playlist_public: false,
            add_to_playlist_uri: None,
            focus_search_box: false,
            loading_home: false,
            loading_discover: false,
            loading_radio: false,
            loading_search: false,
            loading_library: false,
            loading_detail: false,
            loading_queue: false,
            banner: None,
        }
    }

    pub fn navigate(&mut self, next: Route) {
        if self.route == next {
            return;
        }
        let prev = std::mem::replace(&mut self.route, next);
        self.back_stack.push(prev);
        if self.back_stack.len() > 50 {
            self.back_stack.remove(0);
        }
        self.forward_stack.clear();
    }

    pub fn go_back(&mut self) -> bool {
        if let Some(prev) = self.back_stack.pop() {
            let cur = std::mem::replace(&mut self.route, prev);
            self.forward_stack.push(cur);
            true
        } else {
            false
        }
    }

    pub fn go_forward(&mut self) -> bool {
        if let Some(next) = self.forward_stack.pop() {
            let cur = std::mem::replace(&mut self.route, next);
            self.back_stack.push(cur);
            true
        } else {
            false
        }
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.banner = Some((false, msg.into()));
    }

    pub fn set_error(&mut self, msg: impl Into<String>) {
        self.banner = Some((true, msg.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::format_ms;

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

        // Navigating to a new route clears forward history.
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
}
