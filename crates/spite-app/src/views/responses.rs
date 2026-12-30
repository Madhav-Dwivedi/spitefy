use std::sync::Arc;

use spite_api::SearchType;
use spite_core::{AppEvent, PlaybackTarget};
use spite_soloist::SoloistState;

use super::SpiteApp;
use crate::bridge::{UiRequest, UiResponse};
use crate::state::{Route, SetupStep};

impl SpiteApp {
    pub(super) fn drain_responses(&mut self, reqs: &mut Vec<UiRequest>) {
        while let Some(resp) = self.bridge.try_recv() {
            if let Some(resp) = self.handle_state_response(resp, reqs)
                && let Some(resp) = self.handle_discovery_response(resp, reqs)
                && let Some(resp) = self.handle_library_response(resp)
            {
                self.handle_mutation_response(resp, reqs);
            }
        }
    }

    fn handle_state_response(
        &mut self,
        resp: UiResponse,
        reqs: &mut Vec<UiRequest>,
    ) -> Option<UiResponse> {
        match resp {
            UiResponse::SetupFinished { offline, result } => {
                super::setup::finish_setup(&mut self.state, reqs, offline, result)
            }
            UiResponse::StateChanged(next) => {
                let was_connected = self.state.app.auth.connected;
                let prev_user_id = self.state.app.auth.user_id.clone();
                let prev_soloist_state = self.state.app.soloist.state;
                let was_jam = self.state.app.jam.is_active();
                let prev_remote_id = self.state.last_remote_device_id.clone();
                let next_remote_id = match &next.playback.target {
                    PlaybackTarget::RemoteConnect { .. } => next
                        .devices
                        .iter()
                        .find(|d| d.is_active)
                        .and_then(|d| d.id.clone()),
                    _ => None,
                };
                self.state.app = *next;
                if let Some(track) = &self.state.app.playback.current_track {
                    let is_playing =
                        self.state.app.playback.status == spite_core::PlaybackStatus::Playing;
                    let uri_changed =
                        self.state.last_notified_track_uri.as_deref() != Some(track.uri.as_str());
                    if self.state.had_initial_playback
                        && is_playing
                        && uri_changed
                        && self.state.app.settings.track_change_notifications
                        && !track.name.trim().is_empty()
                    {
                        let body = format!("{} — {}", track.name, track.artist_line());
                        crate::win_tray::show_balloon("Now Playing", &body);
                    }
                    if is_playing || !self.state.had_initial_playback {
                        self.state.last_notified_track_uri = Some(track.uri.clone());
                    }
                }
                self.state.had_initial_playback = true;
                if (!was_jam && self.state.app.jam.is_active())
                    || (next_remote_id.is_some() && next_remote_id != prev_remote_id)
                {
                    self.state.jam_banner_dismissed = false;
                }
                if next_remote_id.is_some() {
                    self.state.last_remote_device_id = next_remote_id;
                }
                if (was_connected && !self.state.app.auth.connected)
                    || (prev_user_id.is_some()
                        && self.state.app.auth.user_id.is_some()
                        && prev_user_id != self.state.app.auth.user_id)
                {
                    self.state.forget_account();
                }
                if !was_connected && self.state.app.auth.connected {
                    self.state.set_toast("Signed in to Spotify.");
                    self.state.loading_home = true;
                    self.state.loading_library = true;
                    self.state.made_for_you_loading = true;
                    reqs.push(UiRequest::LoadHome(self.state.top_tracks_range));
                    reqs.push(UiRequest::LoadMadeForYou {
                        force_refresh: false,
                    });
                    reqs.push(UiRequest::LoadLibrary);
                    reqs.push(UiRequest::LoadPlaylistFolders);
                    reqs.push(UiRequest::RefreshDevices);
                    if self.state.route == Route::Setup
                        && self.state.setup_step == SetupStep::Spotify
                    {
                        self.state.setup_step = SetupStep::default_for(&self.state.app);
                    }
                }
                if self.state.route == Route::Setup
                    && self.state.setup_step == SetupStep::Soloist
                    && matches!(
                        self.state.app.soloist.state,
                        SoloistState::NeedsPairing | SoloistState::Ready
                    )
                    && !matches!(
                        prev_soloist_state,
                        SoloistState::NeedsPairing | SoloistState::Ready
                    )
                {
                    self.state.setup_step = SetupStep::Finish;
                }
            }
            UiResponse::Event(ev) => match *ev {
                AppEvent::TrackChanged(_)
                | AppEvent::PlaybackUpdated(_)
                | AppEvent::AuthUpdated(_)
                | AppEvent::SoloistUpdated(_) => {}
                AppEvent::Toast(msg) => self.state.set_toast(msg),
                AppEvent::Error(err) => self.state.set_error(err),
            },
            UiResponse::AuthUrlOpened => {
                self.state
                    .set_toast("Opened Spotify authorization page in your browser.");
            }
            UiResponse::DevicesLoaded(devs) => {
                self.state.app.devices = devs;
            }
            UiResponse::LyricsLoaded { track_key, result } => {
                self.state.loading_lyrics.remove(&track_key);
                if self.state.lyrics_cache.len() > 64 {
                    self.state.lyrics_cache.clear();
                }
                self.state.lyrics_cache.insert(track_key, result);
            }
            UiResponse::LocalFilesLoaded(tracks) => {
                self.state.local_tracks = Arc::new(tracks);
                self.state.local_loaded = true;
                self.state.local_scan_loading = false;
            }
            UiResponse::LastFmAuthStarted => {
                self.state.lastfm_auth_pending = true;
            }
            UiResponse::LastFmAuthCancelled => {
                self.state.lastfm_auth_pending = false;
            }
            UiResponse::LastFmAuthCompleted => {
                self.state.lastfm_auth_pending = false;
            }
            other => return Some(other),
        }
        None
    }

    fn handle_discovery_response(
        &mut self,
        resp: UiResponse,
        reqs: &mut Vec<UiRequest>,
    ) -> Option<UiResponse> {
        match resp {
            UiResponse::HomeLoaded {
                top_range,
                mut dash,
            } => {
                if top_range != self.state.top_tracks_range
                    && !self.state.home.top_tracks.is_empty()
                {
                    dash.top_tracks = self.state.home.top_tracks.clone();
                }
                if dash.made_for_you.is_empty() && !self.state.home.made_for_you.is_empty() {
                    dash.made_for_you = self.state.home.made_for_you.clone();
                }
                self.state.home = dash;
                self.state.home_loaded = true;
                self.state.loading_home = false;
            }
            UiResponse::TopTracksLoaded { range, tracks } => {
                if range == self.state.top_tracks_range {
                    self.state.home.top_tracks = tracks;
                }
            }
            UiResponse::HomeMixLoaded(mix) => {
                self.state.home.home_mix = mix;
                self.state.home_mix_loading = false;
            }
            UiResponse::MadeForYouLoaded(mixes) => {
                if let Route::Mix(ref active_id) = self.state.route
                    && let Some(found) = mixes.iter().find(|m| &m.id == active_id)
                {
                    self.state.active_mix = Some(found.clone());
                }
                self.state.home.made_for_you = mixes.clone();
                self.state.discover.made_for_you = mixes;
                self.state.made_for_you_loading = false;
            }
            UiResponse::DiscoverLoaded(feed) => {
                if self.state.app.settings.release_radar_notifications
                    && !self.state.release_radar_notified
                    && !feed.release_radar.is_empty()
                {
                    self.state.release_radar_notified = true;
                    let first = &feed.release_radar[0];
                    crate::win_tray::show_balloon(
                        "New Release Radar Drops",
                        &format!(
                            "{} new release(s) ready — including {} by {}",
                            feed.release_radar.len(),
                            first.name,
                            first.artists.join(", ")
                        ),
                    );
                }
                self.state.discover = feed;
                self.state.discover_loaded = true;
                self.state.loading_discover = false;
            }
            UiResponse::RadioMixLoaded { generation, mix } => {
                if generation == self.state.radio_generation {
                    self.state.loading_radio = false;
                    let uris: Vec<String> = mix.tracks.iter().map(|t| t.uri.clone()).collect();
                    self.state.radio_mix = Some(mix);
                    if self.state.radio_auto_play_gen == Some(generation) {
                        self.state.radio_auto_play_gen = None;
                        if !uris.is_empty() {
                            reqs.push(UiRequest::PlayTrackList {
                                uris,
                                start_index: 0,
                            });
                        }
                    }
                }
            }
            UiResponse::ListenBrainzPlaylistLoaded {
                identifier,
                resolved,
            } => {
                if self
                    .state
                    .lb_selected_playlist
                    .as_ref()
                    .is_some_and(|p| p.identifier == identifier)
                {
                    self.state.lb_playlist_resolved = Some(resolved);
                    self.state.lb_playlist_loading = false;
                }
            }
            UiResponse::GenreMixLoaded { slug, mix } => {
                if self.state.pending_genre_mix_slug.as_deref() == Some(slug.as_str()) {
                    self.state.pending_genre_mix_slug = None;
                    self.state.made_for_you_loading = false;
                    let id = mix.id.clone();
                    self.state.active_mix = Some(mix);
                    self.state.navigate(Route::Mix(id));
                }
            }
            UiResponse::BlocklistLoaded(entries) => {
                self.state.blocklist_entries = entries;
                self.state.blocklist_loaded = true;
            }
            other => return Some(other),
        }
        None
    }

    fn handle_library_response(&mut self, resp: UiResponse) -> Option<UiResponse> {
        match resp {
            UiResponse::PlaylistFoldersLoaded(folders) => {
                self.state.playlist_folders = folders;
                self.state.folders_loaded = true;
            }
            UiResponse::PlaylistFoldersExported(json) => {
                self.state.import_folders_json = json;
            }
            UiResponse::SearchLoaded { query, bundle } => {
                if !self.state.active_search_query.is_empty()
                    && query == self.state.active_search_query
                {
                    self.state.search = bundle;
                    self.state.loading_search = false;
                }
            }
            UiResponse::SearchMoreLoaded {
                query,
                kind,
                bundle,
            } => {
                if query == self.state.search.query {
                    self.state.loading_more = false;
                    match kind {
                        SearchType::Track => {
                            for tr in bundle.tracks {
                                if !self.state.search.tracks.iter().any(|t| t.uri == tr.uri) {
                                    self.state.search.tracks.push(tr);
                                }
                            }
                            self.state.search.tracks_total = bundle.tracks_total;
                            self.state.search.tracks_next_offset = bundle.tracks_next_offset;
                        }
                        SearchType::Album => {
                            for alb in bundle.albums {
                                if !self.state.search.albums.iter().any(|a| a.id == alb.id) {
                                    self.state.search.albums.push(alb);
                                }
                            }
                            self.state.search.albums_total = bundle.albums_total;
                            self.state.search.albums_next_offset = bundle.albums_next_offset;
                        }
                        SearchType::Artist => {
                            for art in bundle.artists {
                                if !self.state.search.artists.iter().any(|a| a.id == art.id) {
                                    self.state.search.artists.push(art);
                                }
                            }
                            self.state.search.artists_total = bundle.artists_total;
                            self.state.search.artists_next_offset = bundle.artists_next_offset;
                        }
                        SearchType::Playlist => {
                            for pl in bundle.playlists {
                                if !self.state.search.playlists.iter().any(|p| p.id == pl.id) {
                                    self.state.search.playlists.push(pl);
                                }
                            }
                            self.state.search.playlists_total = bundle.playlists_total;
                            self.state.search.playlists_next_offset = bundle.playlists_next_offset;
                        }
                    }
                }
            }
            UiResponse::PlaylistsRefreshed(playlists) => {
                self.state.library.playlists_total = playlists.len() as u32;
                self.state.library.playlists = playlists;
            }
            UiResponse::LibraryLoaded(mut lib) => {
                for tr in &lib.saved_tracks {
                    if !tr.id.is_empty() {
                        self.state.saved_track_ids.insert(tr.id.clone());
                    }
                }
                self.state.saved_tracks = Arc::new(std::mem::take(&mut lib.saved_tracks));
                self.state.library = lib;
                self.state.library_loaded = true;
                self.state.loading_library = false;
            }
            UiResponse::PlaylistLoaded {
                detail_gen,
                playlist,
                following,
            } => {
                // Drop stale responses superseded by a newer navigation/request.
                if detail_gen != self.bridge.current_detail_gen()
                    || !matches!(&self.state.route, Route::Playlist(id) if *id == playlist.id)
                {
                    return None;
                }
                self.state.playlist_detail = Some(Arc::new(*playlist));
                self.state.playlist_following = Some(following);
                self.state.loading_detail = false;
                self.state.loading_more = false;
            }
            UiResponse::PlaylistMoreLoaded { id, page } => {
                if let Some(pl) = self.state.playlist_detail.as_mut()
                    && pl.id == id
                {
                    self.state.loading_more = false;
                    if let Some(existing) = Arc::make_mut(pl).items.as_mut()
                        && existing.items.len() == page.offset as usize
                    {
                        existing.items.extend(page.items);
                        existing.total = page.total;
                        existing.next = page.next;
                        existing.offset = page.offset;
                        existing.limit = page.limit;
                    }
                }
            }
            UiResponse::SavedTracksMoreLoaded { offset, page } => {
                self.state.loading_more = false;
                if offset == 0 {
                    self.state.saved_tracks = Arc::default();
                } else if offset as usize != self.state.saved_tracks.len() {
                    return None;
                }
                let tracks = Arc::make_mut(&mut self.state.saved_tracks);
                for tr in page.items {
                    if !tr.id.is_empty() {
                        self.state.saved_track_ids.insert(tr.id.clone());
                    }
                    if !tracks.iter().any(|t| t.uri == tr.uri) {
                        tracks.push(tr);
                    }
                }
                self.state.library.saved_tracks_total = page.total;
            }
            UiResponse::SavedAlbumsMoreLoaded(page) => {
                self.state.loading_more = false;
                for alb in page.items {
                    if !self
                        .state
                        .library
                        .saved_albums
                        .iter()
                        .any(|a| a.id == alb.id)
                    {
                        self.state.library.saved_albums.push(alb);
                    }
                }
                self.state.library.saved_albums_total = page.total;
            }
            UiResponse::PlaylistsMoreLoaded(page) => {
                self.state.loading_more = false;
                for pl in page.items {
                    if !self.state.library.playlists.iter().any(|p| p.id == pl.id) {
                        self.state.library.playlists.push(pl);
                    }
                }
                self.state.library.playlists_total = page.total;
            }
            UiResponse::FollowedArtistsMoreLoaded { items, next_after } => {
                self.state.loading_more = false;
                for art in items {
                    if !self
                        .state
                        .library
                        .followed_artists
                        .iter()
                        .any(|a| a.id == art.id)
                    {
                        self.state.library.followed_artists.push(art);
                    }
                }
                self.state.library.artists_next_after = next_after;
            }
            UiResponse::AlbumLoaded {
                detail_gen,
                album,
                saved,
            } => {
                if detail_gen != self.bridge.current_detail_gen()
                    || !matches!(&self.state.route, Route::Album(id) if *id == album.id)
                {
                    return None;
                }
                self.state.album_detail = Some(Arc::new(*album));
                self.state.album_saved = saved;
                self.state.loading_detail = false;
            }
            UiResponse::ArtistLoaded { detail_gen, detail } => {
                if detail_gen != self.bridge.current_detail_gen()
                    || !matches!(&self.state.route, Route::Artist(id) if *id == detail.artist.id)
                {
                    return None;
                }
                self.state.artist_detail = Some(Arc::new(*detail));
                self.state.loading_detail = false;
            }
            UiResponse::QueueLoaded(q) => {
                self.state.connect_queue = Some(*q);
                self.state.loading_queue = false;
            }
            UiResponse::HistoryLoaded(entries) => {
                self.state.listening_history = entries;
                self.state.history_loaded = true;
                self.state.loading_history = false;
            }
            other => return Some(other),
        }
        None
    }

    fn handle_mutation_response(&mut self, resp: UiResponse, reqs: &mut Vec<UiRequest>) {
        match resp {
            UiResponse::SavedTrackIdsChecked { ids, saved } => {
                for (id, is_saved) in ids.into_iter().zip(saved) {
                    if is_saved {
                        self.state.saved_track_ids.insert(id);
                    } else {
                        self.state.saved_track_ids.remove(&id);
                    }
                }
            }
            UiResponse::PlaylistEditFinished {
                playlist_id,
                result,
            } => {
                self.state.finish_playlist_edit(&playlist_id);
                match result {
                    Ok(msg) => {
                        self.state.set_toast(msg);
                        reqs.push(UiRequest::RefreshPlaylists);
                    }
                    Err(err) => self.state.set_error(err),
                }
                if matches!(&self.state.route, Route::Playlist(id) if id == &playlist_id) {
                    self.state.loading_detail = true;
                    reqs.push(UiRequest::LoadPlaylist(playlist_id));
                }
            }
            UiResponse::PlaylistMutated { playlist_id, msg } => {
                self.state.set_toast(msg);
                reqs.push(UiRequest::RefreshPlaylists);
                let open = self
                    .state
                    .playlist_detail
                    .as_mut()
                    .filter(|p| p.id == playlist_id);
                if open.is_some()
                    || matches!(&self.state.route, Route::Playlist(id) if *id == playlist_id)
                {
                    reqs.push(UiRequest::LoadPlaylist(playlist_id));
                }
            }
            UiResponse::PlaylistFollowToggled { id, following } => {
                if self
                    .state
                    .playlist_detail
                    .as_ref()
                    .is_some_and(|p| p.id == id)
                {
                    self.state.playlist_following = Some(following);
                }
                reqs.push(UiRequest::RefreshPlaylists);
                self.state.set_toast(if following {
                    "Followed playlist."
                } else {
                    "Removed playlist from library."
                });
            }
            UiResponse::TrackSaveToggled { id, saved } => {
                if saved {
                    if self.state.saved_track_ids.insert(id) {
                        self.state.library.saved_tracks_total =
                            self.state.library.saved_tracks_total.saturating_add(1);
                    }
                    // Only refresh page 0 when the user has not paginated past it and no load is active.
                    if self.state.library_loaded
                        && !self.state.loading_more
                        && self.state.saved_tracks.len() <= 30
                    {
                        reqs.push(UiRequest::LoadSavedTracksMore { offset: 0 });
                    }
                    self.state.set_toast("Saved track to Liked Songs.");
                } else {
                    self.state.remove_liked_track(&id);
                    self.state.set_toast("Removed track from Liked Songs.");
                }
            }
            UiResponse::AlbumSaveToggled { id, saved } => {
                if self.state.album_detail.as_ref().is_some_and(|a| a.id == id) {
                    self.state.album_saved = saved;
                }
                if saved {
                    if !self
                        .state
                        .library
                        .saved_albums
                        .iter()
                        .any(|a| a.id == id)
                        && let Some(det) = self
                            .state
                            .album_detail
                            .as_ref()
                            .filter(|a| a.id == id)
                    {
                        let summary = spite_core::AlbumSummary {
                            id: det.id.clone(),
                            uri: det.uri.clone(),
                            name: det.name.clone(),
                            artists: det.artists.iter().map(|a| a.name.clone()).collect(),
                            cover_url: det
                                .images
                                .first()
                                .map(|i| i.url.clone())
                                .unwrap_or_default(),
                            release_date: det.release_date.clone(),
                            total_tracks: det.total_tracks,
                        };
                        self.state.library.saved_albums.insert(0, summary);
                        self.state.library.saved_albums_total =
                            self.state.library.saved_albums_total.saturating_add(1);
                    }
                } else {
                    let prev_len = self.state.library.saved_albums.len();
                    self.state.library.saved_albums.retain(|a| a.id != id);
                    self.state.home.saved_albums.retain(|a| a.id != id);
                    if self.state.library.saved_albums.len() < prev_len {
                        self.state.library.saved_albums_total =
                            self.state.library.saved_albums_total.saturating_sub(1);
                    }
                }
                self.state.set_toast(if saved {
                    "Saved album to library."
                } else {
                    "Removed album from library."
                });
            }
            UiResponse::ArtistFollowToggled { id, following } => {
                if let Some(ref mut det) = self.state.artist_detail
                    && det.artist.id == id
                {
                    Arc::make_mut(det).following = following;
                }
                if following {
                    if !self
                        .state
                        .library
                        .followed_artists
                        .iter()
                        .any(|a| a.id == id)
                        && let Some(det) = self
                            .state
                            .artist_detail
                            .as_ref()
                            .filter(|d| d.artist.id == id)
                    {
                        let det = det.artist.clone();
                        self.state.library.followed_artists.insert(0, det);
                    }
                } else {
                    self.state
                        .library
                        .followed_artists
                        .retain(|a| a.id != id);
                }
                self.state.set_toast(if following {
                    "Followed artist."
                } else {
                    "Unfollowed artist."
                });
            }
            UiResponse::UpdateStateChanged(st) => {
                if let spite_core::UpdateState::ReadyToRestart {
                    ref relaunch_exe, ..
                } = st
                {
                    crate::request_relaunch_on_exit(relaunch_exe.clone());
                }
                self.state.update_state = st;
            }
            UiResponse::HistoryImported => {
                reqs.push(UiRequest::LoadListeningStats(
                    self.state.refresh_stats_after_import(),
                ));
            }
            UiResponse::ListeningStatsLoaded { range, stats } => {
                if range == self.state.stats_range {
                    self.state.listening_stats = Some(*stats);
                    self.state.loading_stats = false;
                }
            }
            UiResponse::SmartPlaylistsLoaded(list) => {
                if let Some(active_id) = self.state.active_smart_playlist_id.as_deref()
                    && let Some(spec) = list.iter().find(|s| s.id == active_id).cloned()
                {
                    reqs.push(UiRequest::EvaluateSmartPlaylist {
                        spec,
                        saved_tracks: Arc::clone(&self.state.saved_tracks),
                        local_tracks: Arc::clone(&self.state.local_tracks),
                    });
                }
                self.state.smart_playlists = list;
                self.state.smart_playlists_loaded = true;
            }
            UiResponse::SmartPlaylistEvaluated { id, tracks } => {
                if self.state.active_smart_playlist_id.as_deref() == Some(id.as_str()) {
                    self.state.active_smart_tracks = tracks;
                }
            }
            UiResponse::LocalAudioDevicesLoaded(devs) => {
                self.state.local_audio_devices = devs;
                self.state.local_audio_devices_loaded = true;
            }
            UiResponse::StorageUsageLoaded(usage) => {
                self.state.storage_usage = Some(usage);
                self.state.storage_usage_loaded = true;
            }
            UiResponse::CoverCacheCleared => {
                self.covers.clear();
            }
            UiResponse::Toast(msg) => self.state.set_toast(msg),
            UiResponse::Error(err) => {
                self.state.loading_home = false;
                self.state.loading_discover = false;
                self.state.loading_radio = false;
                self.state.home_mix_loading = false;
                self.state.made_for_you_loading = false;
                self.state.lb_playlist_loading = false;
                self.state.loading_search = false;
                self.state.loading_library = false;
                self.state.local_scan_loading = false;
                self.state.loading_detail = false;
                self.state.loading_queue = false;
                self.state.loading_history = false;
                self.state.loading_more = false;
                self.state.loading_stats = false;
                self.state.set_error(err);
            }
            _ => {}
        }
    }
}
