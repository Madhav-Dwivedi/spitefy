use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use spite_api::{
    ApiError, Paging, Playlist, PlaylistTrackItem, SearchType, TimeRange, Track as ApiTrack,
};
use spite_store::{PlaylistFolder, Store};

use super::{AppEngine, AppError, LibraryOverview, PagedList};
use crate::model::{
    AlbumSummary, ArtistDetail, ArtistSummary, HistoryEntry, HomeDashboard, PlaylistSummary,
    SearchBundle, TrackRef,
};

impl AppEngine {
    pub async fn search(&self, query: &str, limit_per_type: u32) -> Result<SearchBundle, AppError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(SearchBundle::default());
        }
        let res = self
            .api
            .search(
                trimmed,
                &[
                    SearchType::Track,
                    SearchType::Album,
                    SearchType::Artist,
                    SearchType::Playlist,
                ],
                limit_per_type,
                0,
            )
            .await?;
        let tracks_total = res.tracks.as_ref().map_or(0, |p| p.total);
        let albums_total = res.albums.as_ref().map_or(0, |p| p.total);
        let artists_total = res.artists.as_ref().map_or(0, |p| p.total);
        let playlists_total = res.playlists.as_ref().map_or(0, |p| p.total);
        let tracks_next_offset = res
            .tracks
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let albums_next_offset = res
            .albums
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let artists_next_offset = res
            .artists
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let playlists_next_offset = res
            .playlists
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));

        Ok(SearchBundle {
            query: trimmed.to_owned(),
            tracks: res
                .tracks
                .map(|p| p.items.iter().map(TrackRef::from_api_track).collect())
                .unwrap_or_default(),
            albums: res
                .albums
                .map(|p| p.items.iter().map(AlbumSummary::from).collect())
                .unwrap_or_default(),
            artists: res
                .artists
                .map(|p| {
                    p.items
                        .into_iter()
                        .map(|a| ArtistSummary {
                            id: a.id,
                            uri: a.uri,
                            name: a.name,
                            image_url: a.images.first().map(|i| i.url.clone()).unwrap_or_default(),
                            genres: a.genres,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            playlists: res
                .playlists
                .map(|p| {
                    p.items
                        .into_iter()
                        .flatten()
                        .map(|pl| PlaylistSummary::from(&pl))
                        .collect()
                })
                .unwrap_or_default(),
            tracks_total,
            albums_total,
            artists_total,
            playlists_total,
            tracks_next_offset,
            albums_next_offset,
            artists_next_offset,
            playlists_next_offset,
        })
    }

    pub async fn search_page(
        &self,
        query: &str,
        kind: SearchType,
        limit: u32,
        offset: u32,
    ) -> Result<SearchBundle, AppError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(SearchBundle::default());
        }
        let res = self.api.search(trimmed, &[kind], limit, offset).await?;
        let tracks_total = res.tracks.as_ref().map_or(0, |p| p.total);
        let albums_total = res.albums.as_ref().map_or(0, |p| p.total);
        let artists_total = res.artists.as_ref().map_or(0, |p| p.total);
        let playlists_total = res.playlists.as_ref().map_or(0, |p| p.total);
        let tracks_next_offset = res
            .tracks
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let albums_next_offset = res
            .albums
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let artists_next_offset = res
            .artists
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let playlists_next_offset = res
            .playlists
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));

        Ok(SearchBundle {
            query: trimmed.to_owned(),
            tracks: res
                .tracks
                .map(|p| p.items.iter().map(TrackRef::from_api_track).collect())
                .unwrap_or_default(),
            albums: res
                .albums
                .map(|p| p.items.iter().map(AlbumSummary::from).collect())
                .unwrap_or_default(),
            artists: res
                .artists
                .map(|p| {
                    p.items
                        .into_iter()
                        .map(|a| ArtistSummary {
                            id: a.id,
                            uri: a.uri,
                            name: a.name,
                            image_url: a.images.first().map(|i| i.url.clone()).unwrap_or_default(),
                            genres: a.genres,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            playlists: res
                .playlists
                .map(|p| {
                    p.items
                        .into_iter()
                        .flatten()
                        .map(|pl| PlaylistSummary::from(&pl))
                        .collect()
                })
                .unwrap_or_default(),
            tracks_total,
            albums_total,
            artists_total,
            playlists_total,
            tracks_next_offset,
            albums_next_offset,
            artists_next_offset,
            playlists_next_offset,
        })
    }

    pub async fn load_home(&self, top_range: TimeRange) -> Result<HomeDashboard, AppError> {
        let (recent_res, top_tracks_res, top_artists_res, playlists_res, albums_res) = tokio::join!(
            self.api.recently_played(32),
            self.api.top_tracks(top_range, 24, 0),
            self.api.top_artists(top_range, 12, 0),
            self.api.my_playlists(16, 0),
            self.api.saved_albums(16, 0),
        );

        let recently_played_api = propagate_critical_api_err(recent_res)?;
        let recent_playlist_ids =
            collect_recent_playlist_ids(recently_played_api.as_ref(), &self.store);

        let raw_recent: Vec<TrackRef> = match recently_played_api {
            Some(cursor) => {
                let api_recent: Vec<ApiTrack> =
                    cursor.items.iter().map(|item| item.track.clone()).collect();
                if let Ok(json) = serde_json::to_string(&api_recent) {
                    let _ = self
                        .store
                        .set_api_cache("spotify:recently_played:30", None, &json, 900);
                }
                cursor
                    .items
                    .iter()
                    .map(|item| TrackRef::from_api_track(&item.track))
                    .collect()
            }
            None => self
                .store
                .recent_history(24)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|row| serde_json::from_str::<TrackRef>(&row.track_json).ok())
                .collect(),
        };
        let mut seen_uris = HashSet::with_capacity(raw_recent.len());
        let mut recently_played = Vec::with_capacity(24);
        for tr in raw_recent {
            if !tr.uri.is_empty() && !seen_uris.insert(tr.uri.clone()) {
                continue;
            }
            recently_played.push(tr);
            if recently_played.len() >= 24 {
                break;
            }
        }

        let top_tracks_page = propagate_critical_api_err(top_tracks_res)?;
        if top_range == TimeRange::ShortTerm
            && let Some(ref p) = top_tracks_page
            && let Ok(json) = serde_json::to_string(&p.items)
        {
            let _ = self
                .store
                .set_api_cache("spotify:top_tracks:short_term", None, &json, 6 * 3600);
        }
        let top_tracks = top_tracks_page
            .map(|p| p.items.iter().map(TrackRef::from_api_track).collect())
            .unwrap_or_default();

        let top_artists_page = propagate_critical_api_err(top_artists_res)?;
        if let Some(ref p) = top_artists_page
            && let Ok(json) = serde_json::to_string(&p.items)
        {
            let _ = self
                .store
                .set_api_cache("spotify:top_artists:short_term", None, &json, 6 * 3600);
        }
        let top_artists: Vec<ArtistSummary> = top_artists_page
            .map(|p| {
                p.items
                    .into_iter()
                    .map(|a| ArtistSummary {
                        id: a.id,
                        uri: a.uri,
                        name: a.name,
                        image_url: a.images.first().map(|i| i.url.clone()).unwrap_or_default(),
                        genres: a.genres,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let my_playlists: Vec<PlaylistSummary> = propagate_critical_api_err(playlists_res)?
            .map(|p| p.items.iter().map(PlaylistSummary::from).collect())
            .unwrap_or_default();
        let quick_playlists = self
            .resolve_recent_playlists(recent_playlist_ids, &my_playlists, 10)
            .await;
        let saved_albums = propagate_critical_api_err(albums_res)?
            .map(|p| {
                p.items
                    .iter()
                    .map(|saved| AlbumSummary {
                        id: saved.album.id.clone(),
                        uri: saved.album.uri.clone(),
                        name: saved.album.name.clone(),
                        artists: saved.album.artists.iter().map(|a| a.name.clone()).collect(),
                        release_date: saved.album.release_date.clone(),
                        cover_url: saved
                            .album
                            .images
                            .first()
                            .map(|i| i.url.clone())
                            .unwrap_or_default(),
                        total_tracks: saved.album.total_tracks,
                    })
                    .collect()
            })
            .unwrap_or_default();

        let seed_hint = top_artists.first().map(|a| a.name.clone()).or_else(|| {
            recently_played
                .first()
                .and_then(|t| t.artists.first().cloned())
        });
        let (home_mix_res, made_for_you_res) = tokio::join!(
            self.load_home_discovery_mix_internal(false, seed_hint.as_deref()),
            self.load_made_for_you_mixes(false),
        );
        let home_mix = home_mix_res.ok().flatten();
        let made_for_you = made_for_you_res.unwrap_or_default();

        Ok(HomeDashboard {
            recently_played,
            top_tracks,
            top_artists,
            quick_playlists,
            saved_albums,
            home_mix,
            made_for_you,
        })
    }

    pub async fn load_library(&self) -> Result<LibraryOverview, AppError> {
        let (playlists, albums, tracks, artists) = tokio::try_join!(
            self.api.my_playlists(30, 0),
            self.api.saved_albums(30, 0),
            self.api.saved_tracks(30, 0),
            self.api.followed_artists(None, 30),
        )?;
        let playlists_total = playlists.total;
        let saved_albums_total = albums.total;
        let saved_tracks_total = tracks.total;
        let artists_next_after = artists
            .cursors
            .as_ref()
            .and_then(|c| c.after.clone())
            .filter(|s| !s.is_empty());

        Ok(LibraryOverview {
            playlists: playlists.items.iter().map(PlaylistSummary::from).collect(),
            saved_albums: albums
                .items
                .iter()
                .map(|s| AlbumSummary {
                    id: s.album.id.clone(),
                    uri: s.album.uri.clone(),
                    name: s.album.name.clone(),
                    artists: s.album.artists.iter().map(|a| a.name.clone()).collect(),
                    release_date: s.album.release_date.clone(),
                    cover_url: s
                        .album
                        .images
                        .first()
                        .map(|i| i.url.clone())
                        .unwrap_or_default(),
                    total_tracks: s.album.total_tracks,
                })
                .collect(),
            saved_tracks: tracks
                .items
                .iter()
                .map(|s| TrackRef::from_api_track(&s.track))
                .collect(),
            followed_artists: artists
                .items
                .into_iter()
                .map(|a| ArtistSummary {
                    id: a.id,
                    uri: a.uri,
                    name: a.name,
                    image_url: a.images.first().map(|i| i.url.clone()).unwrap_or_default(),
                    genres: a.genres,
                })
                .collect(),
            playlists_total,
            saved_albums_total,
            saved_tracks_total,
            artists_next_after,
        })
    }

    pub async fn load_playlist_page(
        &self,
        playlist_id: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<PlaylistTrackItem>, AppError> {
        Ok(self.api.playlist_items(playlist_id, limit, offset).await?)
    }

    pub async fn load_saved_tracks_page(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<PagedList<TrackRef>, AppError> {
        let p = self.api.saved_tracks(limit, offset).await?;
        let next_offset = paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some());
        Ok(PagedList {
            items: p
                .items
                .iter()
                .map(|s| TrackRef::from_api_track(&s.track))
                .collect(),
            total: p.total,
            next_offset,
        })
    }

    pub async fn load_saved_albums_page(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<PagedList<AlbumSummary>, AppError> {
        let p = self.api.saved_albums(limit, offset).await?;
        let next_offset = paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some());
        Ok(PagedList {
            items: p
                .items
                .iter()
                .map(|s| AlbumSummary {
                    id: s.album.id.clone(),
                    uri: s.album.uri.clone(),
                    name: s.album.name.clone(),
                    artists: s.album.artists.iter().map(|a| a.name.clone()).collect(),
                    release_date: s.album.release_date.clone(),
                    cover_url: s
                        .album
                        .images
                        .first()
                        .map(|i| i.url.clone())
                        .unwrap_or_default(),
                    total_tracks: s.album.total_tracks,
                })
                .collect(),
            total: p.total,
            next_offset,
        })
    }

    pub async fn load_playlists_page(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<PagedList<PlaylistSummary>, AppError> {
        let p = self.api.my_playlists(limit, offset).await?;
        let next_offset = paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some());
        Ok(PagedList {
            items: p.items.iter().map(PlaylistSummary::from).collect(),
            total: p.total,
            next_offset,
        })
    }

    pub async fn load_followed_artists_page(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<(Vec<ArtistSummary>, Option<String>), AppError> {
        let cursor = self.api.followed_artists(after, limit).await?;
        let next_after = cursor
            .cursors
            .as_ref()
            .and_then(|c| c.after.clone())
            .filter(|s| !s.is_empty());
        let items = cursor
            .items
            .into_iter()
            .map(|a| ArtistSummary {
                id: a.id,
                uri: a.uri,
                name: a.name,
                image_url: a.images.first().map(|i| i.url.clone()).unwrap_or_default(),
                genres: a.genres,
            })
            .collect();
        Ok((items, next_after))
    }

    pub async fn load_listening_history(&self, limit: usize) -> Result<Vec<HistoryEntry>, AppError> {
        let rows = self.store.recent_history(limit)?;
        let entries: Vec<HistoryEntry> = rows
            .into_iter()
            .filter_map(|row| {
                serde_json::from_str::<TrackRef>(&row.track_json)
                    .ok()
                    .map(|track| HistoryEntry {
                        track,
                        context_uri: row.context_uri,
                        played_at: row.played_at,
                    })
            })
            .collect();
        Ok(entries)
    }

    pub async fn check_following_playlist(&self, playlist_id: &str) -> Result<bool, AppError> {
        Ok(self.api.check_following_playlist(playlist_id).await?)
    }

    pub async fn toggle_follow_playlist(&self, playlist_id: &str) -> Result<bool, AppError> {
        let following = self.api.check_following_playlist(playlist_id).await?;
        if following {
            self.api.unfollow_playlist(playlist_id).await?;
            Ok(false)
        } else {
            self.api.follow_playlist(playlist_id).await?;
            Ok(true)
        }
    }

    // -----------------------------------------------------------------------
    // Playlist Folders (SQLite v4)
    // -----------------------------------------------------------------------

    pub fn list_playlist_folders(&self) -> Result<Vec<PlaylistFolder>, AppError> {
        Ok(self.store.list_playlist_folders()?)
    }

    pub fn create_playlist_folder(&self, name: &str) -> Result<PlaylistFolder, AppError> {
        Ok(self.store.create_playlist_folder(name)?)
    }

    pub fn rename_playlist_folder(&self, folder_id: &str, name: &str) -> Result<bool, AppError> {
        Ok(self.store.rename_playlist_folder(folder_id, name)?)
    }

    pub fn set_playlist_folder_collapsed(
        &self,
        folder_id: &str,
        collapsed: bool,
    ) -> Result<bool, AppError> {
        Ok(self
            .store
            .set_playlist_folder_collapsed(folder_id, collapsed)?)
    }

    pub fn delete_playlist_folder(&self, folder_id: &str) -> Result<bool, AppError> {
        Ok(self.store.delete_playlist_folder(folder_id)?)
    }

    pub fn move_playlist_to_folder(
        &self,
        playlist_id: &str,
        folder_id: Option<&str>,
    ) -> Result<(), AppError> {
        self.store.move_playlist_to_folder(playlist_id, folder_id)?;
        Ok(())
    }

    pub fn export_playlist_folders_json(&self) -> Result<String, AppError> {
        Ok(self.store.export_playlist_folders_json()?)
    }

    pub fn import_playlist_folders_json(&self, raw: &str) -> Result<usize, AppError> {
        Ok(self.store.import_playlist_folders_json(raw)?)
    }

    pub async fn load_playlist(&self, playlist_id: &str) -> Result<Playlist, AppError> {
        let playlist = self.api.playlist(playlist_id).await?;
        let track_jsons: Vec<String> = playlist
            .item_list()
            .iter()
            .filter_map(|item| item.track())
            .filter_map(|t| serde_json::to_string(&TrackRef::from_api_track(t)).ok())
            .collect();
        if let Ok(meta) = serde_json::to_string(&playlist.name) {
            let _ = self.store.replace_playlist_snapshot(
                &playlist.id,
                &playlist.snapshot_id,
                &meta,
                &track_jsons,
            );
            self.playback.refresh_context_lookahead_from_store();
        }
        Ok(playlist)
    }

    pub async fn create_playlist(
        &self,
        name: &str,
        description: Option<&str>,
        public: bool,
    ) -> Result<PlaylistSummary, AppError> {
        let created = self.api.create_playlist(name, description, public).await?;
        let track_count = created.total_items();
        Ok(PlaylistSummary {
            id: created.id,
            uri: created.uri,
            name: created.name,
            description: created.description.unwrap_or_default(),
            owner_name: created.owner.display_name.unwrap_or(created.owner.id),
            snapshot_id: created.snapshot_id,
            track_count,
            cover_url: created
                .images
                .as_ref()
                .and_then(|v| v.first())
                .map(|i| i.url.clone())
                .unwrap_or_default(),
            public: created.public.unwrap_or(false),
        })
    }

    pub async fn load_queue(&self) -> Result<spite_api::ConnectQueue, AppError> {
        Ok(self.api.queue().await?)
    }

    pub async fn load_top_tracks(
        &self,
        range: TimeRange,
        limit: u32,
    ) -> Result<Vec<TrackRef>, AppError> {
        let paging = self.api.top_tracks(range, limit, 0).await?;
        Ok(paging
            .items
            .iter()
            .map(TrackRef::from_api_track)
            .collect())
    }

    pub async fn load_album(&self, album_id: &str) -> Result<spite_api::Album, AppError> {
        let album = self.api.album(album_id).await?;
        if let Some(ref tracks) = album.tracks {
            let refs: Vec<TrackRef> = tracks
                .items
                .iter()
                .map(|t| TrackRef::from_simple_track(t, &album))
                .collect();
            if let Ok(json) = serde_json::to_string(&refs) {
                let _ = self.store.set_api_cache(
                    &format!("album_tracks:{album_id}"),
                    None,
                    &json,
                    24 * 3600,
                );
                self.playback.refresh_context_lookahead_from_store();
            }
        }
        Ok(album)
    }

    pub async fn check_saved_album(&self, album_id: &str) -> Result<bool, AppError> {
        Ok(self
            .api
            .check_saved_albums(&[album_id])
            .await?
            .into_iter()
            .next()
            .unwrap_or(false))
    }

    pub async fn load_artist_detail(&self, artist_id: &str) -> Result<ArtistDetail, AppError> {
        let artist_ids = [artist_id];
        let (artist_res, albums_res, follow_res) = tokio::join!(
            self.api.artist(artist_id),
            self.api.artist_albums(artist_id, "album,single", 10, 0),
            self.api.check_following_artists(&artist_ids),
        );
        let artist = artist_res?;
        let albums = propagate_critical_api_err(albums_res)?
            .map(|p| p.items.iter().map(AlbumSummary::from).collect())
            .unwrap_or_default();
        let following = propagate_critical_api_err(follow_res)?
            .and_then(|v| v.into_iter().next())
            .unwrap_or(false);
        let lastfm_key = self.settings.lock().lastfm_api_key.clone();
        let (top_tracks_raw, similar_raw) = tokio::join!(
            self.discovery.artist_top_tracks(&artist.name, 10),
            self.discovery
                .similar_artists(&artist.id, &artist.name, &lastfm_key, 8),
        );
        let top_tracks = top_tracks_raw
            .unwrap_or_default()
            .iter()
            .map(TrackRef::from_api_track)
            .collect();
        let similar_artists = similar_raw
            .into_iter()
            .map(|a| ArtistSummary {
                id: a.id,
                uri: a.uri,
                name: a.name,
                image_url: a.images.first().map(|i| i.url.clone()).unwrap_or_default(),
                genres: a.genres,
            })
            .collect();
        Ok(ArtistDetail {
            artist: ArtistSummary {
                id: artist.id,
                uri: artist.uri,
                name: artist.name,
                image_url: artist
                    .images
                    .first()
                    .map(|i| i.url.clone())
                    .unwrap_or_default(),
                genres: artist.genres,
            },
            following,
            top_tracks,
            albums,
            similar_artists,
        })
    }

    pub async fn load_genre_mix(
        &self,
        slug: &str,
        force_refresh: bool,
    ) -> Result<crate::model::PersonalMix, AppError> {
        let lastfm_key = self.settings.lock().lastfm_api_key.clone();
        let mix = self
            .discovery
            .load_genre_mix(slug, &lastfm_key, force_refresh)
            .await?;
        Ok(crate::model::PersonalMix::from(&mix))
    }

    /// Plays a single track chosen from Search and, when Autoplay is enabled,
    /// seamlessly queues a handful of similar radio tracks behind it.
    pub async fn play_search_track(&self, track: TrackRef) -> Result<(), AppError> {
        self.playback.play_uri(&track.uri).await?;
        if self.settings.lock().autoplay_enabled
            && track.uri.starts_with("spotify:track:")
            && !self.state().jam.is_active()
        {
            let engine = self.discovery.clone();
            let playback = self.playback.clone();
            let lastfm_key = self.settings.lock().lastfm_api_key.clone();
            let seed_name = track.name.clone();
            let seed_artist = track.artists.first().cloned().unwrap_or_default();
            let seed_uri = track.uri.clone();
            tokio::spawn(async move {
                let opts = spite_discovery::RadioOptions {
                    seed: spite_discovery::RadioSeed::Track {
                        name: seed_name,
                        artist: seed_artist,
                    },
                    popularity: spite_discovery::DiscoveryPopularity::Balanced,
                    limit: 10,
                    exclude_uris: vec![seed_uri.clone()],
                    lastfm_api_key: (!lastfm_key.trim().is_empty()).then_some(lastfm_key),
                    max_spotify_searches: 8,
                    allow_network_resolve: true,
                    include_seed_track: false,
                };
                if let Ok(radio) = engine.build_radio(opts).await {
                    for t in radio.tracks.into_iter().filter(|t| t.uri != seed_uri).take(5) {
                        playback.queue_virtual_append(TrackRef::from_api_track(&t));
                    }
                }
            });
        }
        Ok(())
    }

    pub async fn toggle_follow_artist(&self, artist_id: &str) -> Result<bool, AppError> {
        let following = self
            .api
            .check_following_artists(&[artist_id])
            .await?
            .into_iter()
            .next()
            .unwrap_or(false);
        if following {
            self.api.unfollow_artists(&[artist_id]).await?;
            Ok(false)
        } else {
            self.api.follow_artists(&[artist_id]).await?;
            Ok(true)
        }
    }

    pub async fn toggle_save_album(&self, album_id: &str) -> Result<bool, AppError> {
        let saved = self.check_saved_album(album_id).await?;
        if saved {
            self.api.remove_albums(&[album_id]).await?;
            Ok(false)
        } else {
            self.api.save_albums(&[album_id]).await?;
            Ok(true)
        }
    }

    pub async fn update_playlist_details(
        &self,
        playlist_id: &str,
        name: Option<&str>,
        description: Option<&str>,
        public: Option<bool>,
    ) -> Result<(), AppError> {
        self.api
            .update_playlist_details(playlist_id, name, description, public)
            .await?;
        Ok(())
    }

    pub async fn check_saved_tracks(&self, ids: &[&str]) -> Result<Vec<bool>, AppError> {
        Ok(self.api.check_saved_tracks(ids).await?)
    }

    pub async fn add_to_playlist(
        &self,
        playlist_id: &str,
        track_uris: &[&str],
    ) -> Result<String, AppError> {
        let resp = self
            .api
            .add_playlist_items(playlist_id, track_uris, None)
            .await?;
        Ok(resp.snapshot_id)
    }

    pub async fn remove_from_playlist(
        &self,
        playlist_id: &str,
        track_uris: &[&str],
        snapshot_id: Option<&str>,
    ) -> Result<String, AppError> {
        let resp = self
            .api
            .remove_playlist_items(playlist_id, track_uris, snapshot_id)
            .await?;
        Ok(resp.snapshot_id)
    }

    pub async fn reorder_playlist_items(
        &self,
        playlist_id: &str,
        range_start: u32,
        insert_before: u32,
        range_length: u32,
        snapshot_id: Option<&str>,
    ) -> Result<String, AppError> {
        let resp = self
            .api
            .reorder_playlist_items(
                playlist_id,
                range_start,
                insert_before,
                range_length,
                snapshot_id,
            )
            .await?;
        Ok(resp.snapshot_id)
    }

    pub async fn toggle_save_track(&self, track_id: &str) -> Result<bool, AppError> {
        let saved = self
            .api
            .check_saved_tracks(&[track_id])
            .await?
            .into_iter()
            .next()
            .unwrap_or(false);
        if saved {
            self.api.remove_tracks(&[track_id]).await?;
            Ok(false)
        } else {
            self.api.save_tracks(&[track_id]).await?;
            Ok(true)
        }
    }

    async fn resolve_recent_playlists(
        &self,
        recent_ids: Vec<String>,
        my_playlists: &[PlaylistSummary],
        cap: usize,
    ) -> Vec<PlaylistSummary> {
        let by_id: HashMap<&str, &PlaylistSummary> = my_playlists
            .iter()
            .map(|p| (p.id.as_str(), p))
            .collect();
        let mut out = Vec::with_capacity(cap);
        let mut seen = HashSet::with_capacity(cap);
        let mut remote_fetches = 0_u8;

        for pid in recent_ids {
            if !seen.insert(pid.clone()) {
                continue;
            }
            if let Some(local) = by_id.get(pid.as_str()) {
                out.push((*local).clone());
            } else if remote_fetches < 4 {
                remote_fetches += 1;
                if let Ok(pl) = self.api.playlist(&pid).await {
                    let summary = PlaylistSummary {
                        id: pl.id,
                        uri: pl.uri,
                        name: pl.name,
                        description: pl.description.unwrap_or_default(),
                        owner_name: pl.owner.display_name.unwrap_or(pl.owner.id),
                        snapshot_id: pl.snapshot_id,
                        track_count: pl.items.as_ref().map(|p| p.total).unwrap_or(0),
                        cover_url: pl
                            .images
                            .as_ref()
                            .and_then(|imgs| imgs.first())
                            .map(|i| i.url.clone())
                            .unwrap_or_default(),
                        public: pl.public.unwrap_or(false),
                    };
                    out.push(summary);
                }
            }
            if out.len() >= cap {
                return out;
            }
        }

        for pl in my_playlists {
            if seen.insert(pl.id.clone()) {
                out.push(pl.clone());
                if out.len() >= cap {
                    break;
                }
            }
        }
        out
    }
}

pub(super) fn read_cached_json<T: for<'de> Deserialize<'de>>(store: &Store, key: &str) -> Option<T> {
    let cached = store.get_api_cache(key).ok().flatten()?;
    if !cached.is_fresh {
        return None;
    }
    serde_json::from_str::<T>(&cached.payload_json).ok()
}

pub(super) fn collect_recent_playlist_ids(
    recent_api: Option<&spite_api::CursorPaging<spite_api::PlayHistoryItem>>,
    store: &Store,
) -> Vec<String> {
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let mut push_ctx = |uri: &str| {
        if let Some(id) = uri.strip_prefix("spotify:playlist:")
            && !id.trim().is_empty()
            && seen.insert(id.to_owned())
        {
            ids.push(id.to_owned());
        }
    };
    if let Some(cursor) = recent_api {
        for item in &cursor.items {
            if let Some(ctx) = item.context.as_ref() {
                push_ctx(&ctx.uri);
            }
        }
    }
    if let Ok(local_rows) = store.recent_history(40) {
        for row in local_rows {
            if let Some(uri) = row.context_uri.as_deref() {
                push_ctx(uri);
            }
        }
    }
    ids
}

pub(super) fn propagate_critical_api_err<T>(res: Result<T, ApiError>) -> Result<Option<T>, AppError> {
    match res {
        Ok(v) => Ok(Some(v)),
        Err(
            err @ (ApiError::QuotaExceeded { .. }
            | ApiError::Forbidden { .. }
            | ApiError::NotAuthenticated),
        ) => Err(AppError::Api(err)),
        Err(_) => Ok(None),
    }
}

pub(super) fn paging_next_offset(
    offset: u32,
    items_len: usize,
    total: u32,
    has_next: bool,
) -> Option<u32> {
    if items_len == 0 {
        return None;
    }
    let next = offset.saturating_add(items_len as u32);
    if has_next || next < total {
        Some(next)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spite_api::{CursorPaging, PlayHistoryContext, PlayHistoryItem, Track};

    #[test]
    fn paging_next_offset_handles_empty_partial_and_final_pages() {
        assert_eq!(paging_next_offset(0, 0, 50, true), None);
        assert_eq!(paging_next_offset(0, 20, 50, false), Some(20));
        assert_eq!(paging_next_offset(20, 30, 50, false), None);
        assert_eq!(paging_next_offset(20, 30, 50, true), Some(50));
        assert_eq!(paging_next_offset(40, 10, 45, false), None);
    }

    #[test]
    fn collect_recent_playlist_ids_dedupes_filters_and_preserves_order() {
        let dir = std::env::temp_dir().join(format!("spite_core_recent_pl_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = spite_store::AppPaths::in_dir(dir.clone());
        paths.ensure_dirs().unwrap();
        let store = Store::open(&paths.db_path).unwrap();
        store
            .record_play("spotify:track:local1", "{}", Some("spotify:playlist:pl_local"))
            .unwrap();
        store
            .record_play("spotify:track:local2", "{}", Some("spotify:playlist:pl_1"))
            .unwrap();
        store
            .record_play("spotify:track:local3", "{}", Some("spotify:album:alb_ignored"))
            .unwrap();

        let item = |ctx_uri: Option<&str>| PlayHistoryItem {
            track: Track::default(),
            played_at: String::new(),
            context: ctx_uri.map(|u| PlayHistoryContext {
                kind: "playlist".into(),
                uri: u.into(),
            }),
        };
        let cursor = CursorPaging {
            items: vec![
                item(Some("spotify:playlist:pl_1")),
                item(Some("spotify:album:alb_1")),
                item(Some("spotify:playlist:pl_2")),
                item(Some("spotify:playlist:pl_1")),
                item(Some("spotify:playlist:   ")),
                item(None),
            ],
            limit: 20,
            total: None,
            cursors: None,
            next: None,
        };

        let ids = collect_recent_playlist_ids(Some(&cursor), &store);
        assert_eq!(ids, vec!["pl_1", "pl_2", "pl_local"]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
