mod discovery;
mod library;
mod playback;
mod protocol;
mod settings;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use spite_core::{AppEngine, AppState};
use spite_store::AppPaths;
use tokio::runtime::{Handle, Runtime};
use tokio::sync::{
    Mutex as TokioMutex,
    mpsc::{self as tokio_mpsc, UnboundedSender},
};

pub use protocol::{UiRequest, UiResponse};

pub struct Bridge {
    rt: Runtime,
    engine: Arc<AppEngine>,
    #[allow(dead_code)]
    data_dir: PathBuf,
    themes_dir: PathBuf,
    req_tx: UnboundedSender<UiRequest>,
    res_rx: Receiver<UiResponse>,
}

impl Bridge {
    pub fn new(ctx: egui::Context) -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("spite-runtime")
            .build()
            .map_err(|e| format!("failed to build async runtime: {e}"))?;

        let paths = AppPaths::discover().map_err(|e| format!("failed to resolve paths: {e}"))?;
        let data_dir = paths.data_dir.clone();
        let themes_dir = paths.themes_dir.clone();
        let engine = {
            let _guard = rt.enter();
            AppEngine::boot(paths, None).map_err(|e| format!("failed to boot engine: {e}"))?
        };

        let restored = rt.block_on(engine.restore());
        if restored.settings.soloist_enabled && restored.soloist.has_api_key {
            let eng = Arc::clone(&engine);
            rt.spawn(async move {
                let _ = eng.start_soloist().await;
            });
        }

        let (req_tx, mut req_rx) = tokio_mpsc::unbounded_channel::<UiRequest>();
        let (res_tx, res_rx) = mpsc::channel::<UiResponse>();

        // Watch reactive state snapshots
        {
            let mut state_rx = engine.subscribe_state();
            let res_tx = res_tx.clone();
            let ctx = ctx.clone();
            rt.spawn(async move {
                while state_rx.changed().await.is_ok() {
                    let next = state_rx.borrow().clone();
                    if res_tx.send(UiResponse::StateChanged(Box::new(next))).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }

        // Watch reactive AppEvents
        {
            let mut ev_rx = engine.subscribe_events();
            let res_tx = res_tx.clone();
            let ctx = ctx.clone();
            rt.spawn(async move {
                while let Ok(ev) = ev_rx.recv().await {
                    if res_tx.send(UiResponse::Event(Box::new(ev))).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }

        // Hydrate cached local tracks immediately and watch for filesystem changes
        {
            let engine = Arc::clone(&engine);
            let res_tx = res_tx.clone();
            let ctx = ctx.clone();
            rt.spawn(async move {
                let cached = engine.load_cached_local_files();
                if !cached.is_empty() {
                    let _ = res_tx.send(UiResponse::LocalFilesLoaded(cached));
                    ctx.request_repaint();
                }
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(3));
                loop {
                    interval.tick().await;
                    if engine.take_local_folders_dirty()
                        && let Ok(tracks) = engine.scan_local_files(None).await
                    {
                        if res_tx.send(UiResponse::LocalFilesLoaded(tracks)).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                }
            });
        }

        // Dispatch UI requests asynchronously (with strict FIFO serialization for playlist mutations)
        {
            let engine = Arc::clone(&engine);
            let handle = rt.handle().clone();
            let res_tx = res_tx.clone();
            let ctx = ctx.clone();
            let mutation_lock = Arc::new(TokioMutex::new(()));
            let playlist_mut_lock = Arc::new(TokioMutex::new(()));
            let (pl_tx, mut pl_rx) = tokio_mpsc::unbounded_channel::<UiRequest>();
            {
                let eng = Arc::clone(&engine);
                let tx = res_tx.clone();
                let ui_ctx = ctx.clone();
                let pmlock = Arc::clone(&playlist_mut_lock);
                rt.spawn(async move {
                    while let Some(req) = pl_rx.recv().await {
                        handle_request(&eng, &pmlock, req, &tx).await;
                        ui_ctx.request_repaint();
                    }
                });
            }
            rt.spawn(async move {
                while let Some(req) = req_rx.recv().await {
                    if is_serialized_playlist_mutation(&req) {
                        let _ = pl_tx.send(req);
                        continue;
                    }
                    let eng = Arc::clone(&engine);
                    let tx = res_tx.clone();
                    let ui_ctx = ctx.clone();
                    let mlock = Arc::clone(&mutation_lock);
                    handle.spawn(async move {
                        handle_request(&eng, &mlock, req, &tx).await;
                        ui_ctx.request_repaint();
                    });
                }
            });
        }

        Ok(Self {
            rt,
            engine,
            data_dir,
            themes_dir,
            req_tx,
            res_rx,
        })
    }

    #[allow(dead_code)]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn themes_dir(&self) -> &Path {
        &self.themes_dir
    }

    pub fn runtime_handle(&self) -> Handle {
        self.rt.handle().clone()
    }

    pub fn initial_state(&self) -> AppState {
        self.engine.state()
    }

    pub fn send(&self, req: UiRequest) {
        let _ = self.req_tx.send(req);
    }

    pub fn try_recv(&self) -> Option<UiResponse> {
        self.res_rx.try_recv().ok()
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.rt.block_on(self.engine.shutdown());
    }
}

pub(crate) fn is_serialized_playlist_mutation(req: &UiRequest) -> bool {
    matches!(
        req,
        UiRequest::CreatePlaylist { .. }
            | UiRequest::UpdatePlaylistDetails { .. }
            | UiRequest::AddToPlaylist { .. }
            | UiRequest::RemoveFromPlaylist { .. }
            | UiRequest::ReorderPlaylistItems { .. }
    )
}

enum RequestDomain {
    Settings,
    Playback,
    Discovery,
    Library,
}

fn classify_request(req: &UiRequest) -> RequestDomain {
    match req {
        UiRequest::ConfigureClientId(_)
        | UiRequest::StartAuth(_)
        | UiRequest::CancelAuth
        | UiRequest::DisconnectAuth
        | UiRequest::CompleteSetup
        | UiRequest::SaveSoloistKey(_)
        | UiRequest::ClearSoloistKey
        | UiRequest::SetSoloistEnabled(_)
        | UiRequest::RestartSoloist
        | UiRequest::ResetSoloistSession
        | UiRequest::ActivateSoloist
        | UiRequest::InstallOrUpdateSoloist
        | UiRequest::SaveCacheLimit(_)
        | UiRequest::SaveListenBrainzUser(_)
        | UiRequest::SaveLastFmApiKey(_)
        | UiRequest::SetAutoplayEnabled(_)
        | UiRequest::SetAutoplaySuppressed(_)
        | UiRequest::SetDiscoveryPopularity(_)
        | UiRequest::SetTheme(_)
        | UiRequest::SetFloatingPlayerBar(_)
        | UiRequest::SetDynamicAccent(_)
        | UiRequest::SetSidebarCollapsed(_)
        | UiRequest::SetAppearanceMode(_)
        | UiRequest::SetReactToCover(_)
        | UiRequest::SetAccentSource(_)
        | UiRequest::SetWindowBackdrop(_)
        | UiRequest::SetRenderer(_)
        | UiRequest::SetPlayerBarMode(_)
        | UiRequest::SetSidebarWidth(_)
        | UiRequest::SetPinnedPlaylists(_)
        | UiRequest::SetCenteredSearch(_)
        | UiRequest::SetClassicTitlebar(_)
        | UiRequest::SetBgSpeed(_)
        | UiRequest::SetBgBrightness(_)
        | UiRequest::SetCloseToTray(_)
        | UiRequest::SetSmtcEnabled(_)
        | UiRequest::SetDiscordRpc { .. }
        | UiRequest::SetListenBrainzScrobble(_)
        | UiRequest::SaveListenBrainzToken(_)
        | UiRequest::ClearListenBrainzToken
        | UiRequest::SetLastFmScrobble(_)
        | UiRequest::SaveLastFmCredentials { .. }
        | UiRequest::StartLastFmAuth
        | UiRequest::CancelLastFmAuth
        | UiRequest::CompleteLastFmAuth
        | UiRequest::DisconnectLastFm
        | UiRequest::CheckForUpdates { .. }
        | UiRequest::DownloadAndApplyUpdate(_)
        | UiRequest::DismissUpdateTag(_)
        | UiRequest::SetAutoCheckUpdates(_)
        | UiRequest::SetKeybindings(_)
        | UiRequest::SetGlobalHotkeys(_)
        | UiRequest::SetReleaseRadarNotifications(_)
        | UiRequest::SetAudioOutputDevice(_)
        | UiRequest::LoadLocalAudioDevices => RequestDomain::Settings,

        UiRequest::Play
        | UiRequest::PlayUri(_)
        | UiRequest::PlayUriForce(_)
        | UiRequest::PlayContext { .. }
        | UiRequest::PlayContextWithFallback { .. }
        | UiRequest::PlayTrackList { .. }
        | UiRequest::Pause
        | UiRequest::Next
        | UiRequest::Prev
        | UiRequest::Seek(_)
        | UiRequest::SetVolume(_)
        | UiRequest::SetShuffle(_)
        | UiRequest::SetRepeat(_)
        | UiRequest::AddToQueue(_)
        | UiRequest::PlayNext(_)
        | UiRequest::PlaySearchTrack(_)
        | UiRequest::QueueReorder { .. }
        | UiRequest::QueueRemove(_)
        | UiRequest::QueueClearUpNext
        | UiRequest::SaveQueueAsPlaylist(_)
        | UiRequest::SetJamCompanion(_)
        | UiRequest::SetJamSafeQueue(_)
        | UiRequest::DeactivateSoloist
        | UiRequest::OpenJamInviteUrl(_)
        | UiRequest::TransferDevice { .. }
        | UiRequest::RefreshDevices
        | UiRequest::RefreshConnectState
        | UiRequest::ScanLocalFiles
        | UiRequest::AddLocalMusicDir(_)
        | UiRequest::RemoveLocalMusicDir(_)
        | UiRequest::PlayLocalTracks { .. }
        | UiRequest::SetLocalEq(_) => RequestDomain::Playback,

        UiRequest::RefreshHomeMix
        | UiRequest::LoadMadeForYou { .. }
        | UiRequest::LoadGenreMix { .. }
        | UiRequest::LoadDiscover { .. }
        | UiRequest::BuildRadio { .. }
        | UiRequest::SaveRadioAsPlaylist { .. }
        | UiRequest::LoadListenBrainzPlaylist(_)
        | UiRequest::LoadBlocklist
        | UiRequest::BlockTrack { .. }
        | UiRequest::BlockArtist(_)
        | UiRequest::UnblockEntry { .. }
        | UiRequest::ClearBlocklist
        | UiRequest::OpenExternalUrl(_)
        | UiRequest::FetchLyrics(_)
        | UiRequest::SaveLyricsOffset { .. } => RequestDomain::Discovery,

        UiRequest::LoadHome(_)
        | UiRequest::LoadTopTracks(_)
        | UiRequest::Search(_)
        | UiRequest::SearchMore { .. }
        | UiRequest::LoadLibrary
        | UiRequest::LoadPlaylist(_)
        | UiRequest::LoadPlaylistMore { .. }
        | UiRequest::LoadSavedTracksMore { .. }
        | UiRequest::LoadSavedAlbumsMore { .. }
        | UiRequest::LoadPlaylistsMore { .. }
        | UiRequest::LoadFollowedArtistsMore { .. }
        | UiRequest::LoadAlbum(_)
        | UiRequest::LoadArtist(_)
        | UiRequest::LoadQueue
        | UiRequest::LoadHistory
        | UiRequest::LoadPlaylistFolders
        | UiRequest::CreatePlaylistFolder(_)
        | UiRequest::RenamePlaylistFolder { .. }
        | UiRequest::SetPlaylistFolderCollapsed { .. }
        | UiRequest::DeletePlaylistFolder(_)
        | UiRequest::MovePlaylistToFolder { .. }
        | UiRequest::ExportPlaylistFolders
        | UiRequest::ImportPlaylistFolders(_)
        | UiRequest::CreatePlaylist { .. }
        | UiRequest::UpdatePlaylistDetails { .. }
        | UiRequest::AddToPlaylist { .. }
        | UiRequest::RemoveFromPlaylist { .. }
        | UiRequest::ReorderPlaylistItems { .. }
        | UiRequest::ToggleSaveTrack(_)
        | UiRequest::ToggleSaveAlbum(_)
        | UiRequest::ToggleFollowArtist(_)
        | UiRequest::ToggleFollowPlaylist(_)
        | UiRequest::LoadListeningStats(_)
        | UiRequest::LoadSmartPlaylists
        | UiRequest::SaveSmartPlaylist(_)
        | UiRequest::DeleteSmartPlaylist(_)
        | UiRequest::EvaluateSmartPlaylist { .. }
        | UiRequest::ExportPlaylistFile { .. } => RequestDomain::Library,
    }
}

async fn handle_request(
    engine: &Arc<AppEngine>,
    mutation_lock: &TokioMutex<()>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) {
    let unhandled = match classify_request(&req) {
        RequestDomain::Settings => settings::handle(engine, mutation_lock, req, tx).await,
        RequestDomain::Playback => playback::handle(engine, req, tx).await,
        RequestDomain::Discovery => discovery::handle(engine, req, tx).await,
        RequestDomain::Library => library::handle(engine, mutation_lock, req, tx).await,
    };
    if unhandled.is_some() {
        log::warn!("UiRequest routed to mismatched bridge handler");
        debug_assert!(false, "UiRequest domain mismatch");
    }
}

pub fn open_browser(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    let res = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let res = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let res = std::process::Command::new("xdg-open").arg(url).spawn();

    res.map(|_| ())
        .map_err(|e| format!("Could not launch system browser: {e}"))
}

pub fn read_dotenv_client_id() -> Option<String> {
    if let Ok(val) = std::env::var("SPOTIFY_CLIENT_ID")
        && !val.trim().is_empty()
    {
        return Some(val.trim().to_owned());
    }
    if let Ok(raw) = std::fs::read_to_string(".env") {
        return parse_dotenv_var(&raw, "SPOTIFY_CLIENT_ID");
    }
    None
}

pub fn parse_dotenv_var(contents: &str, key: &str) -> Option<String> {
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let Some((lhs, rhs)) = line.split_once('=') else {
            continue;
        };
        if lhs.trim() != key {
            continue;
        }
        let val = rhs.trim();
        let unquoted = if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            &val[1..val.len() - 1]
        } else {
            val
        };
        let trimmed = unquoted.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::discovery::is_allowed_spotify_web_url;
    use super::{UiRequest, is_serialized_playlist_mutation, parse_dotenv_var};

    #[test]
    fn parses_dotenv_client_id_cleanly() {
        let raw = "# secret\nSPOTIFY_CLIENT_ID = \"0123456789abcdef0123456789abcdef\"\n";
        assert_eq!(
            parse_dotenv_var(raw, "SPOTIFY_CLIENT_ID").as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert_eq!(
            parse_dotenv_var("export SPOTIFY_CLIENT_ID='abcdef'", "SPOTIFY_CLIENT_ID").as_deref(),
            Some("abcdef")
        );
        assert_eq!(parse_dotenv_var("SPOTIFY_CLIENT_ID=\"   \"", "SPOTIFY_CLIENT_ID"), None);
        assert_eq!(parse_dotenv_var("OTHER=123", "SPOTIFY_CLIENT_ID"), None);
    }

    #[test]
    fn serialized_playlist_mutation_matches_only_the_five_playlist_writes() {
        assert!(is_serialized_playlist_mutation(&UiRequest::CreatePlaylist {
            name: "Mix".into(),
            description: None,
            public: false,
        }));
        assert!(is_serialized_playlist_mutation(
            &UiRequest::UpdatePlaylistDetails {
                id: "pl".into(),
                name: Some("New".into()),
                description: None,
                public: None,
            }
        ));
        assert!(is_serialized_playlist_mutation(&UiRequest::AddToPlaylist {
            playlist_id: "pl".into(),
            track_uri: "spotify:track:1".into(),
        }));
        assert!(is_serialized_playlist_mutation(
            &UiRequest::RemoveFromPlaylist {
                playlist_id: "pl".into(),
                track_uri: "spotify:track:1".into(),
                snapshot_id: None,
            }
        ));
        assert!(is_serialized_playlist_mutation(
            &UiRequest::ReorderPlaylistItems {
                playlist_id: "pl".into(),
                range_start: 0,
                insert_before: 2,
                range_length: 1,
                snapshot_id: None,
            }
        ));
        assert!(!is_serialized_playlist_mutation(&UiRequest::Play));
        assert!(!is_serialized_playlist_mutation(&UiRequest::ToggleSaveTrack(
            "t1".into()
        )));
    }

    #[test]
    fn allowed_spotify_web_url_restricts_external_launches() {
        assert!(is_allowed_spotify_web_url(
            "https://open.spotify.com/track/123"
        ));
        assert!(!is_allowed_spotify_web_url(
            "http://open.spotify.com/track/123"
        ));
        assert!(!is_allowed_spotify_web_url("https://example.com/phish"));
        assert!(!is_allowed_spotify_web_url("javascript:alert(1)"));
    }
}
