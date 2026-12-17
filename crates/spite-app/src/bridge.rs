use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::Context;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use parking_lot::Mutex;
use spite_engine::audio_devices::{AudioOutputDevice, list_output_devices};
use spite_engine::dsp::DspSettings;
use spite_engine::local_files::{
    LocalLibrary, extract_local_lyrics, scan_folders,
};
use spite_engine::local_player::{LocalPlayer, LocalPlayerEvent};
use spite_engine::loopback::LoopbackTap;
use spite_engine::personal_api::{Device, PersonalApi, Status as PersonalApiStatus};
use spite_engine::soloist::{
    SoloistCommand, SoloistEntity, SoloistEvent, SoloistManager, SoloistStatus,
};
use spite_engine::types::{
    AlbumDetail, Artist, ArtistDetail, HistoryQuery, LikedSongsPage, Playlist, PlaylistDetail,
    PositionHeartbeat, RepeatMode, RootlistNode, SearchResult, Track,
};
use spite_engine::{Session, SessionManager, SessionSnapshot, browse, follow};
use spite_lyrics::{Lyrics, providers::TrackQuery};
use tokio::runtime::{Handle, Runtime};

const SOLOIST_PREQUEUE_LEAD_MS: u32 = 15_000;

#[derive(Clone, Debug)]
pub struct SoloistPlaybackSnapshot {
    pub playing: bool,
    pub buffering: bool,
    pub position_ms: u32,
    pub duration_ms: u32,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: String,
    pub audible_playback_speed: f32,
    pub context: String,
    pub queue: Arc<[Track]>,
    pub current_index: Option<usize>,
    pub upcoming: Arc<[usize]>,
    pub current_uri: String,
    pub error: String,
    pub queue_revision: u64,
}

#[derive(Debug)]
pub enum BridgeMsg {
    SessionState(SessionSnapshot),
    SoloistStatus(SoloistStatus),
    SoloistPlayback(SoloistPlaybackSnapshot),
    Position(PositionHeartbeat),
    Volume(u8),
    PersonalApiStatus(PersonalApiStatus),
    PlaylistTree(Result<Vec<RootlistNode>, String>),
    PlaylistCoversLoaded(Vec<Playlist>),
    PlaylistLoaded {
        id: String,
        result: Result<PlaylistDetail, String>,
    },
    LikedSongsLoaded {
        append: bool,
        result: Result<LikedSongsPage, String>,
    },
    FollowedArtistsLoaded(Result<Vec<Artist>, String>),
    HomeRecommendationsLoaded(Result<Vec<Track>, String>),
    HistoryLoaded(Result<Vec<Track>, String>),
    AlbumLoaded {
        id: String,
        result: Result<AlbumDetail, String>,
    },
    ArtistLoaded {
        id: String,
        result: Result<ArtistDetail, String>,
    },
    SearchLoaded {
        query: String,
        result: Result<SearchResult, String>,
    },
    LyricsLoaded {
        track_key: String,
        result: Result<Option<Lyrics>, String>,
    },
    SavedStatus {
        uris: Vec<String>,
        saved: Vec<bool>,
    },
    SavedChanged {
        uri: String,
        saved: bool,
        result: Result<(), String>,
    },
    Toast {
        message: String,
        is_error: bool,
    },
    DevicesLoaded(Result<Vec<Device>, String>),
    OutputDevicesLoaded(Vec<AudioOutputDevice>),
    LocalLibraryUpdated(Vec<Track>),
    FolderPicked(PathBuf),
    RelinkFilePicked {
        uri: String,
        path: PathBuf,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ActiveBackend {
    #[default]
    Soloist,
    Local,
}

enum DispatchCmd {
    None,
    PlaySoloist {
        uri: String,
        stop_local: bool,
    },
    PlayLocal {
        track: Track,
        path: PathBuf,
        volume: u8,
        pause_soloist: bool,
    },
    UnmatchedLocal {
        title: String,
        stop_local: bool,
    },
    PauseAll,
}

struct SoloistBridgeState {
    active_backend: ActiveBackend,
    context: String,
    queue: Arc<[Track]>,
    current_index: Option<usize>,
    upcoming: Arc<[usize]>,
    history: Vec<usize>,
    shuffle: bool,
    repeat: RepeatMode,
    volume: u8,
    playing: bool,
    buffering: bool,
    position_ms: u32,
    position_at: Option<Instant>,
    duration_ms: u32,
    current_uri: String,
    error: String,
    queue_revision: u64,
    prequeued_for: Option<(String, String)>,
    crossfade_staged_for: Option<(String, String)>,
    local_speed: f32,
    crossfade_secs: f32,
    pending_resume_seek: Option<(String, u32)>,
    recorded_uri: String,
    recorded_playing: bool,
    rng: u64,
}

impl SoloistBridgeState {
    fn new(initial_volume: u8, dsp: &DspSettings) -> Self {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15)
            | 1;
        Self {
            active_backend: ActiveBackend::Soloist,
            context: String::new(),
            queue: Arc::from([]),
            current_index: None,
            upcoming: Arc::from([]),
            history: Vec::new(),
            shuffle: false,
            repeat: RepeatMode::Off,
            volume: initial_volume.min(100),
            playing: false,
            buffering: false,
            position_ms: 0,
            position_at: None,
            duration_ms: 0,
            current_uri: String::new(),
            error: String::new(),
            queue_revision: 1,
            prequeued_for: None,
            crossfade_staged_for: None,
            local_speed: dsp.speed.clamp(0.5, 2.0),
            crossfade_secs: dsp.crossfade_secs.clamp(0.0, 12.0),
            pending_resume_seek: None,
            recorded_uri: String::new(),
            recorded_playing: false,
            rng: seed,
        }
    }

    fn prepare_current_dispatch(&mut self) -> DispatchCmd {
        let prev_backend = self.active_backend;
        let Some(track) = self.current_index.and_then(|i| self.queue.get(i)).cloned() else {
            return DispatchCmd::PauseAll;
        };
        if track.is_local {
            self.active_backend = ActiveBackend::Local;
            if let Some(path_str) = &track.local_path {
                DispatchCmd::PlayLocal {
                    volume: self.volume,
                    path: PathBuf::from(path_str),
                    track,
                    pause_soloist: prev_backend == ActiveBackend::Soloist,
                }
            } else {
                self.playing = false;
                self.buffering = false;
                self.position_at = None;
                self.error = format!("Local file not found for \"{}\"", track.name);
                DispatchCmd::UnmatchedLocal {
                    title: track.name,
                    stop_local: prev_backend == ActiveBackend::Local,
                }
            }
        } else {
            self.active_backend = ActiveBackend::Soloist;
            DispatchCmd::PlaySoloist {
                uri: track.uri,
                stop_local: prev_backend == ActiveBackend::Local,
            }
        }
    }

    fn next_rand(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    fn rebuild_upcoming(&mut self) {
        let Some(cur) = self.current_index else {
            self.upcoming = Arc::from([]);
            return;
        };
        let len = self.queue.len();
        if len == 0 {
            self.upcoming = Arc::from([]);
            return;
        }
        let mut indices: Vec<usize> = ((cur + 1)..len).collect();
        if self.repeat == RepeatMode::Context {
            indices.extend(0..cur);
        }
        if self.shuffle && indices.len() > 1 {
            for i in (1..indices.len()).rev() {
                let j = (self.next_rand() as usize) % (i + 1);
                indices.swap(i, j);
            }
        }
        self.upcoming = Arc::from(indices);
    }

    fn install_queue(
        &mut self,
        queue: Vec<Track>,
        index: usize,
        context: String,
        shuffle: bool,
    ) -> Option<String> {
        self.queue_revision = self.queue_revision.wrapping_add(1);
        self.context = context;
        self.history.clear();
        self.prequeued_for = None;
        self.crossfade_staged_for = None;
        self.pending_resume_seek = None;
        self.shuffle = shuffle;
        if queue.is_empty() {
            self.queue = Arc::from([]);
            self.current_index = None;
            self.upcoming = Arc::from([]);
            self.current_uri.clear();
            self.duration_ms = 0;
            self.position_ms = 0;
            self.position_at = None;
            self.playing = false;
            self.buffering = false;
            return None;
        }
        let clamped = index.min(queue.len() - 1);
        let uri = queue[clamped].uri.clone();
        let dur = queue[clamped].duration_ms;
        self.queue = Arc::from(queue);
        self.current_index = Some(clamped);
        self.current_uri = uri.clone();
        self.duration_ms = dur;
        self.position_ms = 0;
        self.position_at = Some(Instant::now());
        self.playing = true;
        self.buffering = true;
        self.error.clear();
        self.rebuild_upcoming();
        Some(uri)
    }

    fn next_track_index(&self) -> Option<usize> {
        if let Some(&first) = self.upcoming.first() {
            return Some(first);
        }
        if self.repeat == RepeatMode::Context && !self.queue.is_empty() {
            return Some(0);
        }
        None
    }

    fn advance_next(&mut self) -> Option<String> {
        let next_idx = if !self.upcoming.is_empty() {
            let mut rest = self.upcoming.to_vec();
            let first = rest.remove(0);
            self.upcoming = Arc::from(rest);
            first
        } else if self.repeat == RepeatMode::Context && !self.queue.is_empty() {
            if let Some(prev) = self.current_index {
                self.history.push(prev);
                if self.history.len() > 250 {
                    self.history.remove(0);
                }
            }
            self.current_index = Some(0);
            let track = &self.queue[0];
            self.current_uri = track.uri.clone();
            self.duration_ms = track.duration_ms;
            self.position_ms = 0;
            self.position_at = Some(Instant::now());
            self.playing = true;
            self.buffering = true;
            self.prequeued_for = None;
            self.crossfade_staged_for = None;
            self.pending_resume_seek = None;
            self.error.clear();
            self.rebuild_upcoming();
            return Some(self.current_uri.clone());
        } else {
            return None;
        };

        if let Some(prev) = self.current_index {
            self.history.push(prev);
            if self.history.len() > 250 {
                self.history.remove(0);
            }
        }
        self.current_index = Some(next_idx);
        let track = &self.queue[next_idx];
        self.current_uri = track.uri.clone();
        self.duration_ms = track.duration_ms;
        self.position_ms = 0;
        self.position_at = Some(Instant::now());
        self.playing = true;
        self.buffering = true;
        self.prequeued_for = None;
        self.crossfade_staged_for = None;
        self.pending_resume_seek = None;
        self.error.clear();
        Some(self.current_uri.clone())
    }

    fn play_next(&mut self, track: Track) -> Option<DispatchCmd> {
        if self.current_index.is_none() || self.queue.is_empty() {
            if self
                .install_queue(vec![track], 0, String::new(), self.shuffle)
                .is_some()
            {
                return Some(self.prepare_current_dispatch());
            }
            return None;
        }
        let mut q = self.queue.to_vec();
        let new_idx = q.len();
        q.push(track);
        self.queue = Arc::from(q);

        let mut up = Vec::with_capacity(self.upcoming.len() + 1);
        up.push(new_idx);
        up.extend_from_slice(&self.upcoming);
        self.upcoming = Arc::from(up);

        self.queue_revision = self.queue_revision.wrapping_add(1);
        self.prequeued_for = None;
        self.crossfade_staged_for = None;
        None
    }

    fn append_to_queue(&mut self, track: Track) -> Option<DispatchCmd> {
        if self.current_index.is_none() || self.queue.is_empty() {
            if self
                .install_queue(vec![track], 0, String::new(), self.shuffle)
                .is_some()
            {
                return Some(self.prepare_current_dispatch());
            }
            return None;
        }
        let mut q = self.queue.to_vec();
        let new_idx = q.len();
        q.push(track);
        self.queue = Arc::from(q);

        let mut up = self.upcoming.to_vec();
        up.push(new_idx);
        self.upcoming = Arc::from(up);

        self.queue_revision = self.queue_revision.wrapping_add(1);
        self.prequeued_for = None;
        self.crossfade_staged_for = None;
        None
    }

    fn remove_upcoming(&mut self, expected_revision: u64, queue_idx: usize) -> bool {
        if self.queue_revision != expected_revision || self.current_index == Some(queue_idx) {
            return false;
        }
        let mut up = self.upcoming.to_vec();
        let Some(pos) = up.iter().position(|&idx| idx == queue_idx) else {
            return false;
        };
        up.remove(pos);
        self.upcoming = Arc::from(up);
        self.queue_revision = self.queue_revision.wrapping_add(1);
        self.prequeued_for = None;
        self.crossfade_staged_for = None;
        true
    }

    fn clear_upcoming(&mut self) {
        self.upcoming = Arc::from([]);
        self.queue_revision = self.queue_revision.wrapping_add(1);
        self.prequeued_for = None;
        self.crossfade_staged_for = None;
    }

    fn step_previous(&mut self) -> Option<(String, bool)> {
        let cur = self.current_index?;
        if self.projected_position_ms() > 3_000 {
            self.position_ms = 0;
            self.position_at = Some(Instant::now());
            return Some((self.current_uri.clone(), true));
        }
        let prev_idx = self
            .history
            .pop()
            .or_else(|| cur.checked_sub(1))?;
        self.current_index = Some(prev_idx);
        let track = &self.queue[prev_idx];
        self.current_uri = track.uri.clone();
        self.duration_ms = track.duration_ms;
        self.position_ms = 0;
        self.position_at = Some(Instant::now());
        self.playing = true;
        self.buffering = true;
        self.prequeued_for = None;
        self.crossfade_staged_for = None;
        self.pending_resume_seek = None;
        self.error.clear();
        self.rebuild_upcoming();
        Some((self.current_uri.clone(), false))
    }

    fn projected_position_ms(&self) -> u32 {
        if !self.playing || self.buffering {
            return self.position_ms;
        }
        let speed = if self.active_backend == ActiveBackend::Local {
            self.local_speed
        } else {
            1.0
        };
        let elapsed = self
            .position_at
            .map(|t| (t.elapsed().as_secs_f32() * 1000.0 * speed) as u32)
            .unwrap_or(0);
        if self.duration_ms > 0 {
            self.position_ms.saturating_add(elapsed).min(self.duration_ms)
        } else {
            self.position_ms.saturating_add(elapsed)
        }
    }

    fn snapshot(&self) -> SoloistPlaybackSnapshot {
        SoloistPlaybackSnapshot {
            playing: self.playing,
            buffering: self.buffering,
            position_ms: self.projected_position_ms(),
            duration_ms: self.duration_ms,
            volume: self.volume,
            shuffle: self.shuffle,
            repeat: self.repeat.as_str().to_owned(),
            audible_playback_speed: if self.active_backend == ActiveBackend::Local {
                self.local_speed
            } else {
                1.0
            },
            context: self.context.clone(),
            queue: Arc::clone(&self.queue),
            current_index: self.current_index,
            upcoming: Arc::clone(&self.upcoming),
            current_uri: self.current_uri.clone(),
            error: self.error.clone(),
            queue_revision: self.queue_revision,
        }
    }
}

/// Owns the Tokio runtime, read-only Spotify `SessionManager`, `SoloistManager`, `LocalLibrary`, `LocalPlayer`, `PersonalApi`, and HTTP client for lyrics.
pub struct EngineBridge {
    runtime: Runtime,
    session: SessionManager,
    personal_api: Arc<PersonalApi>,
    soloist: Arc<SoloistManager>,
    soloist_state: Arc<Mutex<SoloistBridgeState>>,
    local_library: Arc<Mutex<LocalLibrary>>,
    local_folders: Arc<Mutex<Vec<PathBuf>>>,
    local_watcher: Arc<Mutex<Option<RecommendedWatcher>>>,
    local_player: LocalPlayer,
    loopback: LoopbackTap,
    loopback_active: Arc<AtomicBool>,
    http: reqwest::Client,
    state_dir: PathBuf,
    tx: Sender<BridgeMsg>,
    rx: Receiver<BridgeMsg>,
    egui_ctx: Context,
}

impl EngineBridge {
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        state_directory: PathBuf,
        soloist_cache_mb: u64,
        local_folders_init: Vec<PathBuf>,
        initial_volume: u8,
        initial_dsp: DspSettings,
        audio_device_id: Option<String>,
        audio_device_name: Option<String>,
        egui_ctx: Context,
    ) -> Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("spite-tokio")
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| format!("failed to build HTTP client: {e}"))?;

        let personal_api = PersonalApi::new(state_directory.clone())?;
        let soloist = SoloistManager::new(state_directory.join("soloist"), soloist_cache_mb);
        soloist.set_initial_volume(initial_volume.min(100));
        soloist.set_audio_device_id(audio_device_id);
        let soloist_state = Arc::new(Mutex::new(SoloistBridgeState::new(
            initial_volume,
            &initial_dsp,
        )));

        let relinks = LocalLibrary::load_relinks(&state_directory);
        let local_library = Arc::new(Mutex::new(LocalLibrary::new(relinks)));
        let local_folders = Arc::new(Mutex::new(local_folders_init.clone()));
        let local_watcher = Arc::new(Mutex::new(None));
        let (local_player, mut local_ev_rx) =
            LocalPlayer::start(initial_dsp, audio_device_name.clone());
        let loopback = LoopbackTap::start();
        loopback.set_output_device(audio_device_name);
        let loopback_active = Arc::new(AtomicBool::new(false));

        let (session, mut session_rx) =
            SessionManager::start(runtime.handle(), state_directory.clone())?;
        let (tx, rx) = unbounded();

        // Read-only browse session watcher
        let tx_session = tx.clone();
        let ctx_session = egui_ctx.clone();
        let api_session = Arc::clone(&personal_api);
        let _ = tx.send(BridgeMsg::SessionState(session_rx.borrow().clone()));
        runtime.spawn(async move {
            let mut last_username = String::new();
            let mut last_error = String::new();
            while session_rx.changed().await.is_ok() {
                let snap = session_rx.borrow().clone();
                if !snap.error.is_empty() {
                    if snap.error != last_error {
                        last_error = snap.error.clone();
                        log::warn!("Spotify session error: {last_error}");
                    }
                } else {
                    last_error.clear();
                }
                if snap.auth_state == "ready"
                    && !snap.username.is_empty()
                    && snap.username != last_username
                {
                    last_username = snap.username.clone();
                    api_session.account_changed(&last_username).await;
                } else if snap.auth_state != "ready" && !last_username.is_empty() {
                    last_username.clear();
                    api_session.set_active_account(None);
                }
                let _ = tx_session.send(BridgeMsg::SessionState(snap));
                ctx_session.request_repaint();
            }
        });

        // Personal API status watcher
        let mut status_rx = personal_api.subscribe();
        let tx_api = tx.clone();
        let ctx_api = egui_ctx.clone();
        let api_init = Arc::clone(&personal_api);
        runtime.spawn(async move {
            if let Ok(initial) = api_init.status().await {
                let _ = tx_api.send(BridgeMsg::PersonalApiStatus(initial));
                ctx_api.request_repaint();
            }
            while status_rx.changed().await.is_ok() {
                let status = status_rx.borrow().clone();
                let _ = tx_api.send(BridgeMsg::PersonalApiStatus(status));
                ctx_api.request_repaint();
            }
        });

        // Soloist status & event watcher + prequeue ticker
        let mut sol_status_rx = soloist.subscribe_status();
        let mut sol_event_rx = soloist.subscribe_events();
        let soloist_status_tx = tx.clone();
        let soloist_status_ctx = egui_ctx.clone();
        let initial_sol_status = soloist.status();
        let _ = tx.send(BridgeMsg::SoloistStatus(initial_sol_status));
        runtime.spawn(async move {
            while let Ok(st) = sol_status_rx.recv().await {
                let _ = soloist_status_tx.send(BridgeMsg::SoloistStatus(st));
                soloist_status_ctx.request_repaint();
            }
        });

        let sol_ev_mgr = Arc::clone(&soloist);
        let sol_ev_state = Arc::clone(&soloist_state);
        let sol_ev_session = session.clone();
        let sol_ev_player = local_player.clone();
        let sol_ev_tx = tx.clone();
        let sol_ev_ctx = egui_ctx.clone();
        runtime.spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(500));
            loop {
                tokio::select! {
                    ev = sol_event_rx.recv() => {
                        let Ok(se) = ev else { break; };
                        handle_soloist_event(
                            &sol_ev_mgr,
                            &sol_ev_state,
                            &sol_ev_session,
                            &sol_ev_player,
                            &sol_ev_tx,
                            &sol_ev_ctx,
                            se.event,
                        )
                        .await;
                        sol_ev_ctx.request_repaint();
                    }
                    _ = ticker.tick() => {
                        tick_soloist_prequeue(&sol_ev_mgr, &sol_ev_state).await;
                    }
                }
            }
        });

        // Local player event loop
        let lp_sol = Arc::clone(&soloist);
        let lp_state = Arc::clone(&soloist_state);
        let lp_session = session.clone();
        let lp_player = local_player.clone();
        let lp_tx = tx.clone();
        let lp_ctx = egui_ctx.clone();
        runtime.spawn(async move {
            while let Some(ev) = local_ev_rx.recv().await {
                handle_local_event(
                    &lp_sol,
                    &lp_state,
                    &lp_session,
                    &lp_player,
                    &lp_tx,
                    &lp_ctx,
                    ev,
                )
                .await;
                lp_ctx.request_repaint();
            }
        });

        let sol_enable = Arc::clone(&soloist);
        runtime.spawn(async move {
            let _ = sol_enable.set_enabled(true).await;
        });

        let bridge = Self {
            runtime,
            session,
            personal_api,
            soloist,
            soloist_state,
            local_library,
            local_folders,
            local_watcher,
            local_player,
            loopback,
            loopback_active,
            http,
            state_dir: state_directory,
            tx,
            rx,
            egui_ctx,
        };
        if !local_folders_init.is_empty() {
            bridge.install_local_watcher(&local_folders_init);
            bridge.rescan_local_files();
        }
        Ok(bridge)
    }

    pub fn runtime_handle(&self) -> Handle {
        self.runtime.handle().clone()
    }

    pub fn set_loopback_active(&self, active: bool) {
        let prev = self.loopback_active.swap(active, Ordering::Relaxed);
        if prev != active {
            self.loopback.set_active(active);
        }
    }

    pub fn refresh_output_devices(&self) {
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn_blocking(move || {
            let devices = list_output_devices();
            let _ = tx.send(BridgeMsg::OutputDevicesLoaded(devices));
            ctx.request_repaint();
        });
    }

    pub fn set_output_device(&self, device_id: Option<String>, device_name: Option<String>) {
        let clean_id = device_id.filter(|s| !s.trim().is_empty());
        let clean_name = device_name.filter(|s| !s.trim().is_empty());
        let label = clean_name
            .clone()
            .unwrap_or_else(|| "System Default".to_owned());

        self.local_player.set_output_device(clean_name.clone());
        self.loopback.set_output_device(clean_name);
        self.soloist.set_audio_device_id(clean_id);

        let resume_soloist = {
            let g = self.soloist_state.lock();
            if g.active_backend == ActiveBackend::Soloist
                && g.playing
                && !g.current_uri.is_empty()
            {
                Some((g.current_uri.clone(), g.projected_position_ms()))
            } else {
                None
            }
        };

        let sol = Arc::clone(&self.soloist);
        let state = Arc::clone(&self.soloist_state);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let st = sol.status();
            if st.enabled && st.has_api_key && st.installed {
                let mut rx = sol.subscribe_status();
                let _ = sol.set_enabled(false).await;
                let next = sol.set_enabled(true).await;
                let _ = tx.send(BridgeMsg::SoloistStatus(next));

                if let Some((uri, pos_ms)) = resume_soloist {
                    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
                    loop {
                        if sol.status().state == "ready" && sol.is_connected() {
                            break;
                        }
                        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
                        if rem.is_zero() {
                            break;
                        }
                        if tokio::time::timeout(rem, rx.recv()).await.is_err() {
                            break;
                        }
                    }
                    if sol.is_connected() {
                        if pos_ms > 2_000 {
                            let mut g = state.lock();
                            if g.active_backend == ActiveBackend::Soloist && g.current_uri == uri
                            {
                                g.pending_resume_seek = Some((uri.clone(), pos_ms));
                            }
                        }
                        let sid = sol.session_id();
                        let _ = sol.send(sid, SoloistCommand::PlayUri(uri)).await;
                    }
                }
            }
            let _ = tx.send(BridgeMsg::Toast {
                message: format!("Audio output: {label}"),
                is_error: false,
            });
            ctx.request_repaint();
        });
    }

    pub fn update_dsp(&self, dsp: DspSettings) {
        let clamped = dsp.clamped();
        self.local_player.update_dsp(clamped.clone());
        let snap = {
            let mut g = self.soloist_state.lock();
            g.local_speed = clamped.speed;
            g.crossfade_secs = clamped.crossfade_secs;
            if g.active_backend == ActiveBackend::Local {
                g.position_ms = g.projected_position_ms();
                g.position_at = g.playing.then(Instant::now);
                Some(g.snapshot())
            } else {
                None
            }
        };
        if let Some(s) = snap {
            let _ = self.tx.send(BridgeMsg::SoloistPlayback(s));
        }
    }

    pub fn try_recv(&self) -> Option<BridgeMsg> {
        self.rx.try_recv().ok()
    }

    fn send_soloist_cmd(&self, cmd: SoloistCommand) {
        let sol = Arc::clone(&self.soloist);
        let st = Arc::clone(&self.soloist_state);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let sid = sol.session_id();
            if let Err(err) = sol.send(sid, cmd).await {
                let snap = {
                    let mut guard = st.lock();
                    guard.playing = false;
                    guard.buffering = false;
                    guard.error = err.clone();
                    guard.snapshot()
                };
                let _ = tx.send(BridgeMsg::SoloistPlayback(snap));
                let _ = tx.send(BridgeMsg::Toast {
                    message: err,
                    is_error: true,
                });
                ctx.request_repaint();
            }
        });
    }

    pub fn set_soloist_cache_mb(&self, mb: u64) {
        self.soloist.set_cache_limit_mb(mb);
        let sol = Arc::clone(&self.soloist);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        let label = match mb {
            0 => "Unlimited".to_owned(),
            512 => "512 MB".to_owned(),
            1024 => "1 GB".to_owned(),
            2048 => "2 GB".to_owned(),
            other => format!("{other} MB"),
        };
        self.runtime.spawn(async move {
            let st = sol.status();
            if st.enabled && st.has_api_key && st.installed {
                let _ = sol.set_enabled(false).await;
                let next = sol.set_enabled(true).await;
                let _ = tx.send(BridgeMsg::SoloistStatus(next));
            }
            let _ = tx.send(BridgeMsg::Toast {
                message: format!("Audio cache limit set to {label}"),
                is_error: false,
            });
            ctx.request_repaint();
        });
    }

    pub fn set_soloist_api_key(&self, raw_key: String) {
        let sol = Arc::clone(&self.soloist);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            match sol.set_api_key(raw_key).await {
                Ok(status) => {
                    let _ = tx.send(BridgeMsg::SoloistStatus(status));
                    let _ = tx.send(BridgeMsg::Toast {
                        message: "Saved Spotify Soloist API key".to_owned(),
                        is_error: false,
                    });
                }
                Err(err) => {
                    let _ = tx.send(BridgeMsg::Toast {
                        message: err,
                        is_error: true,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn clear_soloist_api_key(&self) {
        let sol = Arc::clone(&self.soloist);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            match sol.clear_api_key().await {
                Ok(status) => {
                    let _ = tx.send(BridgeMsg::SoloistStatus(status));
                    let _ = tx.send(BridgeMsg::Toast {
                        message: "Removed Spotify Soloist API key".to_owned(),
                        is_error: false,
                    });
                }
                Err(err) => {
                    let _ = tx.send(BridgeMsg::Toast {
                        message: err,
                        is_error: true,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn install_or_update_soloist(&self) {
        let sol = Arc::clone(&self.soloist);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            match sol.install_or_update().await {
                Ok(out) => {
                    let _ = tx.send(BridgeMsg::SoloistStatus(out.status));
                    let _ = tx.send(BridgeMsg::Toast {
                        message: out.message,
                        is_error: false,
                    });
                }
                Err(err) => {
                    let _ = tx.send(BridgeMsg::Toast {
                        message: err,
                        is_error: true,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn reset_soloist_session(&self) {
        let sol = Arc::clone(&self.soloist);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            match sol.reset_session().await {
                Ok(status) => {
                    let _ = tx.send(BridgeMsg::SoloistStatus(status));
                    let _ = tx.send(BridgeMsg::Toast {
                        message: "Reset Soloist pairing session".to_owned(),
                        is_error: false,
                    });
                }
                Err(err) => {
                    let _ = tx.send(BridgeMsg::Toast {
                        message: err,
                        is_error: true,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn restart_soloist(&self) {
        let sol = Arc::clone(&self.soloist);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let status = sol.restart().await;
            let _ = tx.send(BridgeMsg::SoloistStatus(status));
            let _ = tx.send(BridgeMsg::Toast {
                message: "Restarted Spotify Soloist daemon".to_owned(),
                is_error: false,
            });
            ctx.request_repaint();
        });
    }

    pub fn login(&self) {
        self.session.login();
    }

    pub fn cancel_login(&self) {
        self.session.cancel_login();
    }

    pub fn logout(&self) {
        self.session.logout();
    }

    fn spawn_dispatch(&self, cmd: DispatchCmd) {
        let sol = Arc::clone(&self.soloist);
        let st = Arc::clone(&self.soloist_state);
        let session = self.session.clone();
        let lp = self.local_player.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            execute_dispatch(cmd, &sol, &st, &session, &lp, &tx, &ctx).await;
        });
    }

    pub fn play(&self) {
        let (is_local, snap) = {
            let mut g = self.soloist_state.lock();
            g.playing = true;
            g.position_at = Some(Instant::now());
            g.error.clear();
            (g.active_backend == ActiveBackend::Local, g.snapshot())
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        if is_local {
            self.local_player.resume();
        } else {
            self.send_soloist_cmd(SoloistCommand::Play);
        }
    }

    pub fn pause(&self) {
        let (is_local, record_pause, snap) = {
            let mut g = self.soloist_state.lock();
            g.position_ms = g.projected_position_ms();
            g.playing = false;
            g.buffering = false;
            g.position_at = None;
            let is_local = g.active_backend == ActiveBackend::Local;
            let record_pause = is_local && g.recorded_playing;
            if record_pause {
                g.recorded_playing = false;
            }
            (is_local, record_pause, g.snapshot())
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        if is_local {
            self.local_player.pause();
            if record_pause {
                self.session.record_play_paused();
            }
        } else {
            self.send_soloist_cmd(SoloistCommand::Pause);
        }
    }

    pub fn next(&self) {
        let (cmd, snap) = {
            let mut g = self.soloist_state.lock();
            let cmd = if g.advance_next().is_some() {
                g.prepare_current_dispatch()
            } else {
                DispatchCmd::PauseAll
            };
            (cmd, g.snapshot())
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        self.spawn_dispatch(cmd);
    }

    pub fn previous(&self) {
        let (restart_only, is_local, cmd, snap) = {
            let mut g = self.soloist_state.lock();
            let Some((_, restart)) = g.step_previous() else {
                return;
            };
            let is_local = g.active_backend == ActiveBackend::Local;
            let cmd = if restart {
                DispatchCmd::None
            } else {
                g.prepare_current_dispatch()
            };
            (restart, is_local, cmd, g.snapshot())
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        if restart_only {
            if is_local {
                self.local_player.seek(0);
            } else {
                self.send_soloist_cmd(SoloistCommand::Seek(0));
            }
        } else {
            self.spawn_dispatch(cmd);
        }
    }

    pub fn seek(&self, position_ms: u32) {
        let (is_local, snap) = {
            let mut g = self.soloist_state.lock();
            g.position_ms = position_ms;
            g.position_at = Some(Instant::now());
            (g.active_backend == ActiveBackend::Local, g.snapshot())
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        if is_local {
            self.local_player.seek(position_ms);
        } else {
            self.send_soloist_cmd(SoloistCommand::Seek(position_ms));
        }
    }

    pub fn set_volume(&self, percent: u8) {
        let clamped = percent.min(100);
        self.soloist_state.lock().volume = clamped;
        self.soloist.set_initial_volume(clamped);
        self.local_player.set_volume(clamped);
        self.send_soloist_cmd(SoloistCommand::SetVolume(clamped));
    }

    pub fn set_shuffle(&self, enabled: bool) {
        self.local_player.stage_next_crossfade(None);
        let snap = {
            let mut g = self.soloist_state.lock();
            g.shuffle = enabled;
            g.rebuild_upcoming();
            g.prequeued_for = None;
            g.crossfade_staged_for = None;
            g.snapshot()
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
    }

    pub fn set_repeat(&self, mode: RepeatMode) {
        self.local_player.stage_next_crossfade(None);
        let snap = {
            let mut g = self.soloist_state.lock();
            g.repeat = mode;
            g.rebuild_upcoming();
            g.prequeued_for = None;
            g.crossfade_staged_for = None;
            g.snapshot()
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        let mode_str = if mode == RepeatMode::Track { "track" } else { "off" };
        self.send_soloist_cmd(SoloistCommand::SetRepeat(mode_str.to_owned()));
    }

    pub fn clear_audio_cache(&self) {
        let sol = Arc::clone(&self.soloist);
        let cache_dir = self.state_dir.join("soloist").join("cache");
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let res: Result<(), std::io::Error> = sol
                .with_cache_stopped(async move {
                    match tokio::fs::remove_dir_all(&cache_dir).await {
                        Ok(()) => Ok(()),
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        Err(err) => Err(err),
                    }
                })
                .await;
            let msg = match res {
                Ok(()) => BridgeMsg::Toast {
                    message: "Cleared cached audio files".to_owned(),
                    is_error: false,
                },
                Err(err) => BridgeMsg::Toast {
                    message: format!("Could not clear cache: {err}"),
                    is_error: true,
                },
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    pub fn play_queue(&self, mut queue: Vec<Track>, index: usize, context: String) {
        self.local_library.lock().resolve_tracks(&mut queue);
        let (cmd, snap) = {
            let mut g = self.soloist_state.lock();
            let shuffle = g.shuffle;
            let cmd = if g.install_queue(queue, index, context, shuffle).is_some() {
                g.prepare_current_dispatch()
            } else {
                DispatchCmd::None
            };
            (cmd, g.snapshot())
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        self.spawn_dispatch(cmd);
    }

    pub fn play_playlist_queue(
        &self,
        mut queue: Vec<Track>,
        index: usize,
        context: String,
        force_shuffle: bool,
    ) {
        self.local_library.lock().resolve_tracks(&mut queue);
        let (cmd, snap) = {
            let mut g = self.soloist_state.lock();
            let shuffle = force_shuffle || g.shuffle;
            let cmd = if g.install_queue(queue, index, context, shuffle).is_some() {
                g.prepare_current_dispatch()
            } else {
                DispatchCmd::None
            };
            (cmd, g.snapshot())
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        self.spawn_dispatch(cmd);
    }

    pub fn play_existing_queue_row(&self, expected_revision: u64, index: usize) {
        let (cmd, snap) = {
            let mut g = self.soloist_state.lock();
            if g.queue_revision != expected_revision || index >= g.queue.len() {
                return;
            }
            if let Some(prev) = g.current_index {
                g.history.push(prev);
            }
            g.current_index = Some(index);
            let (uri, duration_ms) = {
                let track = &g.queue[index];
                (track.uri.clone(), track.duration_ms)
            };
            g.current_uri = uri;
            g.duration_ms = duration_ms;
            g.position_ms = 0;
            g.position_at = Some(Instant::now());
            g.playing = true;
            g.buffering = true;
            g.prequeued_for = None;
            g.pending_resume_seek = None;
            g.error.clear();
            if let Some(pos) = g.upcoming.iter().position(|&idx| idx == index) {
                let mut rest = g.upcoming.to_vec();
                rest.drain(..=pos);
                g.upcoming = Arc::from(rest);
            } else {
                g.rebuild_upcoming();
            }
            let cmd = g.prepare_current_dispatch();
            (cmd, g.snapshot())
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        self.spawn_dispatch(cmd);
    }

    pub fn play_next(&self, mut track: Track) {
        let track_name = track.name.clone();
        self.local_library.lock().resolve_track(&mut track);
        let (cmd, snap) = {
            let mut g = self.soloist_state.lock();
            let cmd = g.play_next(track);
            (cmd, g.snapshot())
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        let _ = self.tx.send(BridgeMsg::Toast {
            message: format!("Playing next: {track_name}"),
            is_error: false,
        });
        if let Some(cmd) = cmd {
            self.spawn_dispatch(cmd);
        }
    }

    pub fn add_to_queue(&self, mut track: Track) {
        let track_name = track.name.clone();
        self.local_library.lock().resolve_track(&mut track);
        let (cmd, snap) = {
            let mut g = self.soloist_state.lock();
            let cmd = g.append_to_queue(track);
            (cmd, g.snapshot())
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        let _ = self.tx.send(BridgeMsg::Toast {
            message: format!("Added to queue: {track_name}"),
            is_error: false,
        });
        if let Some(cmd) = cmd {
            self.spawn_dispatch(cmd);
        }
    }

    pub fn remove_queue_item(&self, expected_revision: u64, index: usize) {
        let snap = {
            let mut g = self.soloist_state.lock();
            if !g.remove_upcoming(expected_revision, index) {
                return;
            }
            g.snapshot()
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
    }

    pub fn clear_upcoming(&self) {
        let snap = {
            let mut g = self.soloist_state.lock();
            g.clear_upcoming();
            g.snapshot()
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
    }

    pub fn resume_saved_queue(
        &self,
        mut tracks: Vec<Track>,
        index: usize,
        position_ms: u32,
        context: String,
        shuffle: bool,
    ) {
        self.local_library.lock().resolve_tracks(&mut tracks);
        let (cmd, snap) = {
            let mut g = self.soloist_state.lock();
            let Some(uri) = g.install_queue(tracks, index, context, shuffle) else {
                return;
            };
            let clamped_pos = if g.duration_ms > 0 {
                position_ms.min(g.duration_ms.saturating_sub(1_000))
            } else {
                position_ms
            };
            g.position_ms = clamped_pos;
            if clamped_pos > 2_000 {
                g.pending_resume_seek = Some((uri, clamped_pos));
            }
            let cmd = g.prepare_current_dispatch();
            (cmd, g.snapshot())
        };
        let _ = self.tx.send(BridgeMsg::SoloistPlayback(snap));
        self.spawn_dispatch(cmd);
    }

    pub fn load_devices(&self) {
        let api = Arc::clone(&self.personal_api);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let result = api.devices().await;
            let _ = tx.send(BridgeMsg::DevicesLoaded(result));
            ctx.request_repaint();
        });
    }

    pub fn transfer_playback(&self, device_id: String, device_name: String, play: bool) {
        let api = Arc::clone(&self.personal_api);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let body = serde_json::json!({
                "device_ids": [device_id],
                "play": play,
            });
            match api
                .player(reqwest::Method::PUT, "me/player", Some(body))
                .await
            {
                Ok(_) => {
                    let _ = tx.send(BridgeMsg::Toast {
                        message: format!("Transferred playback to {device_name}"),
                        is_error: false,
                    });
                    if let Ok(devices) = api.devices().await {
                        let _ = tx.send(BridgeMsg::DevicesLoaded(Ok(devices)));
                    }
                }
                Err(err) => {
                    let _ = tx.send(BridgeMsg::Toast {
                        message: err,
                        is_error: true,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn resolve_arc_tracks_now(&self, tracks: &mut Arc<[Track]>) {
        self.local_library.lock().resolve_arc_tracks(tracks);
    }

    pub fn set_local_folders(&self, folders: Vec<PathBuf>) {
        *self.local_folders.lock() = folders.clone();
        self.install_local_watcher(&folders);
        self.rescan_local_files();
    }

    pub fn rescan_local_files(&self) {
        let folders = self.local_folders.lock().clone();
        let lib = Arc::clone(&self.local_library);
        let state = Arc::clone(&self.soloist_state);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let scanned = tokio::task::spawn_blocking(move || scan_folders(&folders))
                .await
                .unwrap_or_default();
            let domain_tracks = {
                let mut guard = lib.lock();
                guard.set_tracks(scanned);
                let mut g = state.lock();
                guard.resolve_arc_tracks(&mut g.queue);
                guard.tracks_as_domain()
            };
            let _ = tx.send(BridgeMsg::LocalLibraryUpdated(domain_tracks));
            ctx.request_repaint();
        });
    }

    pub fn relink_local_track(&self, uri: String, path: PathBuf) {
        let domain_tracks = {
            let mut guard = self.local_library.lock();
            guard.set_relink(uri, path);
            LocalLibrary::save_relinks(&self.state_dir, guard.relinks());
            let mut g = self.soloist_state.lock();
            guard.resolve_arc_tracks(&mut g.queue);
            guard.tracks_as_domain()
        };
        let _ = self.tx.send(BridgeMsg::LocalLibraryUpdated(domain_tracks));
        self.egui_ctx.request_repaint();
    }

    pub fn pick_local_folder(&self) {
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            if let Some(handle) = rfd::AsyncFileDialog::new()
                .set_title("Choose music folder")
                .pick_folder()
                .await
            {
                let _ = tx.send(BridgeMsg::FolderPicked(handle.path().to_path_buf()));
                ctx.request_repaint();
            }
        });
    }

    pub fn pick_relink_file(&self, uri: String) {
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            if let Some(handle) = rfd::AsyncFileDialog::new()
                .set_title("Relink local audio file")
                .add_filter("Audio files", &["mp3", "flac", "m4a", "ogg", "wav"])
                .pick_file()
                .await
            {
                let _ = tx.send(BridgeMsg::RelinkFilePicked {
                    uri,
                    path: handle.path().to_path_buf(),
                });
                ctx.request_repaint();
            }
        });
    }

    fn install_local_watcher(&self, folders: &[PathBuf]) {
        let (fs_tx, mut fs_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if res.is_ok() {
                let _ = fs_tx.send(());
            }
        });
        match watcher {
            Ok(mut w) => {
                for folder in folders {
                    if folder.is_dir() {
                        let _ = w.watch(folder, RecursiveMode::Recursive);
                    }
                }
                *self.local_watcher.lock() = Some(w);

                let lib = Arc::clone(&self.local_library);
                let folders_arc = Arc::clone(&self.local_folders);
                let state = Arc::clone(&self.soloist_state);
                let tx = self.tx.clone();
                let ctx = self.egui_ctx.clone();
                self.runtime.spawn(async move {
                    while fs_rx.recv().await.is_some() {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        while fs_rx.try_recv().is_ok() {}
                        let dirs = folders_arc.lock().clone();
                        let scanned = tokio::task::spawn_blocking(move || scan_folders(&dirs))
                            .await
                            .unwrap_or_default();
                        let domain_tracks = {
                            let mut guard = lib.lock();
                            guard.set_tracks(scanned);
                            let mut g = state.lock();
                            guard.resolve_arc_tracks(&mut g.queue);
                            guard.tracks_as_domain()
                        };
                        let _ = tx.send(BridgeMsg::LocalLibraryUpdated(domain_tracks));
                        ctx.request_repaint();
                    }
                });
            }
            Err(err) => {
                log::warn!("local folder watcher unavailable: {err}");
                *self.local_watcher.lock() = None;
            }
        }
    }

    pub fn load_playlist_tree(&self) {
        let session = self.session.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let result = match wait_for_session(&session).await {
                Ok(session) => browse::playlist_tree_browse(&session, 1000).await,
                Err(err) => Err(err),
            };
            let _ = tx.send(BridgeMsg::PlaylistTree(result));
            ctx.request_repaint();
        });
    }

    pub fn load_playlist(&self, id: String) {
        let session = self.session.clone();
        let lib = Arc::clone(&self.local_library);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let result = match wait_for_session(&session).await {
                Ok(session) => match browse::playlist_browse(&session, &id, None).await {
                    Ok(spite_engine::types::PlaylistRead::Changed(mut detail)) => {
                        lib.lock().resolve_arc_tracks(&mut detail.tracks);
                        Ok(detail)
                    }
                    Ok(spite_engine::types::PlaylistRead::Unchanged(_)) => {
                        Err("unexpected unchanged response".to_owned())
                    }
                    Err(err) => Err(err),
                },
                Err(err) => Err(err),
            };
            let _ = tx.send(BridgeMsg::PlaylistLoaded { id, result });
            ctx.request_repaint();
        });
    }

    pub fn load_liked_songs(&self, cursor: Option<String>, append: bool) {
        let session = self.session.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let result = match wait_for_session(&session).await {
                Ok(session) => browse::liked_songs_browse(&session, cursor.as_deref()).await,
                Err(err) => Err(err),
            };
            let _ = tx.send(BridgeMsg::LikedSongsLoaded { append, result });
            ctx.request_repaint();
        });
    }

    pub fn load_album(&self, id: String) {
        let session = self.session.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let result = match wait_for_session(&session).await {
                Ok(session) => browse::album_browse(&session, &id).await,
                Err(err) => Err(err),
            };
            let _ = tx.send(BridgeMsg::AlbumLoaded { id, result });
            ctx.request_repaint();
        });
    }

    pub fn load_artist(&self, id: String) {
        let session = self.session.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let result = match wait_for_session(&session).await {
                Ok(session) => browse::artist_browse(&session, &id).await,
                Err(err) => Err(err),
            };
            let _ = tx.send(BridgeMsg::ArtistLoaded { id, result });
            ctx.request_repaint();
        });
    }

    pub fn search(&self, query: String) {
        let session = self.session.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let result = match wait_for_session(&session).await {
                Ok(session) => browse::search_browse(&session, &query, 24).await,
                Err(err) => Err(err),
            };
            let _ = tx.send(BridgeMsg::SearchLoaded { query, result });
            ctx.request_repaint();
        });
    }

    pub fn load_playlist_covers(&self, playlists: Vec<Playlist>) {
        let pending: Vec<Playlist> = playlists
            .into_iter()
            .filter(|pl| {
                !pl.id.is_empty()
                    && !pl.name.trim().is_empty()
                    && pl.cover_url.is_empty()
                    && pl.cover_urls.is_empty()
            })
            .take(96)
            .collect();
        if pending.is_empty() {
            return;
        }
        let session = self.session.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let Ok(session) = wait_for_session(&session).await else {
                return;
            };
            for chunk in pending.chunks(32) {
                match browse::playlist_covers_browse(&session, chunk.to_vec()).await {
                    Ok(updated) => {
                        let _ = tx.send(BridgeMsg::PlaylistCoversLoaded(updated));
                        ctx.request_repaint();
                    }
                    Err(err) => {
                        log::warn!("playlist covers batch failed: {err}");
                    }
                }
            }
        });
    }

    pub fn load_followed_artists(&self) {
        let session = self.session.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let result = match wait_for_session(&session).await {
                Ok(session) => follow::followed_artists(&session).await,
                Err(err) => Err(err),
            };
            let _ = tx.send(BridgeMsg::FollowedArtistsLoaded(result));
            ctx.request_repaint();
        });
    }

    pub fn load_home_recommendations(&self, seed_playlist_id: String) {
        if seed_playlist_id.trim().is_empty() {
            return;
        }
        let session = self.session.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let result = match wait_for_session(&session).await {
                Ok(session) => browse::playlist_recommendations_browse(&session, &seed_playlist_id)
                    .await
                    .map(|recs| recs.tracks),
                Err(err) => Err(err),
            };
            let _ = tx.send(BridgeMsg::HomeRecommendationsLoaded(result));
            ctx.request_repaint();
        });
    }

    pub fn load_recent_history(&self) {
        let session = self.session.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn_blocking(move || {
            let query = HistoryQuery {
                offset: 0,
                limit: 36,
                ..Default::default()
            };
            let result = session.get_history(query).map(|page| {
                let mut seen = HashSet::new();
                let mut tracks = Vec::new();
                for entry in page.entries {
                    if entry.track.uri.is_empty() || entry.track.name.trim().is_empty() {
                        continue;
                    }
                    if seen.insert(entry.track.uri.clone()) {
                        tracks.push(entry.track);
                    }
                }
                tracks
            });
            let _ = tx.send(BridgeMsg::HistoryLoaded(result));
            ctx.request_repaint();
        });
    }

    pub fn fetch_lyrics(&self, mut query: TrackQuery, local_path: Option<PathBuf>) {
        let http = self.http.clone();
        let state_dir = self.state_dir.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            if let Some(path) = local_path {
                query.local_lyrics = tokio::task::spawn_blocking(move || extract_local_lyrics(&path))
                    .await
                    .ok()
                    .flatten();
            }
            let track_key = query.track_key.clone();
            let result = spite_lyrics::providers::fetch_lyrics(&http, &state_dir, &query).await;
            let _ = tx.send(BridgeMsg::LyricsLoaded { track_key, result });
            ctx.request_repaint();
        });
    }

    pub fn save_lyrics_offset(&self, track_key: String, offset_ms: i32) {
        let state_dir = self.state_dir.clone();
        self.runtime.spawn_blocking(move || {
            spite_lyrics::cache::save_offset(&state_dir, &track_key, offset_ms);
        });
    }

    pub fn configure_personal_api(&self, client_id: String) {
        let api = Arc::clone(&self.personal_api);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            match api.configure(client_id).await {
                Ok(status) => {
                    let _ = tx.send(BridgeMsg::PersonalApiStatus(status));
                    let _ = tx.send(BridgeMsg::Toast {
                        message: "Saved Spotify Developer Client ID".to_owned(),
                        is_error: false,
                    });
                }
                Err(err) => {
                    let _ = tx.send(BridgeMsg::Toast {
                        message: err,
                        is_error: true,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn authorize_personal_api(&self, client_id_draft: String, enable_devices: bool) {
        let api = Arc::clone(&self.personal_api);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let trimmed = client_id_draft.trim();
            if !trimmed.is_empty() {
                match api.configure(trimmed.to_owned()).await {
                    Ok(status) => {
                        let _ = tx.send(BridgeMsg::PersonalApiStatus(status));
                    }
                    Err(err) => {
                        let _ = tx.send(BridgeMsg::Toast {
                            message: err,
                            is_error: true,
                        });
                        ctx.request_repaint();
                        return;
                    }
                }
            }
            match api.authorize(enable_devices).await {
                Ok(auth) => {
                    if let Err(err) = open::that(&auth.url) {
                        let _ = tx.send(BridgeMsg::Toast {
                            message: format!("Could not open browser: {err}"),
                            is_error: true,
                        });
                    }
                }
                Err(err) => {
                    let _ = tx.send(BridgeMsg::Toast {
                        message: err,
                        is_error: true,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn cancel_personal_api_auth(&self) {
        let api = Arc::clone(&self.personal_api);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let status = api.cancel_authorization().await;
            let _ = tx.send(BridgeMsg::PersonalApiStatus(status));
            let _ = tx.send(BridgeMsg::Toast {
                message: "Cancelled Spotify Developer authorization".to_owned(),
                is_error: false,
            });
            ctx.request_repaint();
        });
    }

    pub fn disconnect_personal_api(&self) {
        let api = Arc::clone(&self.personal_api);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            match api.disconnect().await {
                Ok(status) => {
                    let _ = tx.send(BridgeMsg::PersonalApiStatus(status));
                }
                Err(err) => {
                    let _ = tx.send(BridgeMsg::Toast {
                        message: err,
                        is_error: true,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn check_saved(&self, uris: Vec<String>) {
        if uris.is_empty() {
            return;
        }
        let api = Arc::clone(&self.personal_api);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            for chunk in uris.chunks(40) {
                let batch = chunk.to_vec();
                if let Ok(saved) = api.contains(batch.clone()).await {
                    let _ = tx.send(BridgeMsg::SavedStatus { uris: batch, saved });
                    ctx.request_repaint();
                }
            }
        });
    }

    pub fn set_saved(&self, uri: String, saved: bool) {
        let api = Arc::clone(&self.personal_api);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let result = api.set_saved(vec![uri.clone()], saved).await;
            let _ = tx.send(BridgeMsg::SavedChanged { uri, saved, result });
            ctx.request_repaint();
        });
    }

    pub fn shutdown(&self) {
        *self.local_watcher.lock() = None;
        self.loopback.shutdown();
        self.local_player.shutdown();
        self.soloist.shutdown_sync();
        self.session.shutdown();
    }
}

enum HistoryOp {
    None,
    Started(Track),
    Paused,
    Completed,
}

async fn execute_dispatch(
    cmd: DispatchCmd,
    soloist: &Arc<SoloistManager>,
    state: &Arc<Mutex<SoloistBridgeState>>,
    session: &SessionManager,
    local_player: &LocalPlayer,
    tx: &Sender<BridgeMsg>,
    ctx: &Context,
) {
    match cmd {
        DispatchCmd::None => {}
        DispatchCmd::PlaySoloist { uri, stop_local } => {
            if stop_local {
                local_player.stop();
            }
            let sid = soloist.session_id();
            if let Err(err) = soloist.send(sid, SoloistCommand::PlayUri(uri)).await {
                let snap = {
                    let mut guard = state.lock();
                    guard.playing = false;
                    guard.buffering = false;
                    guard.error = err.clone();
                    guard.snapshot()
                };
                let _ = tx.send(BridgeMsg::SoloistPlayback(snap));
                let _ = tx.send(BridgeMsg::Toast {
                    message: err,
                    is_error: true,
                });
                ctx.request_repaint();
            }
        }
        DispatchCmd::PlayLocal {
            track,
            path,
            volume,
            pause_soloist,
        } => {
            if pause_soloist {
                let sid = soloist.session_id();
                let _ = soloist.send(sid, SoloistCommand::Pause).await;
            }
            let resume_seek = {
                let mut guard = state.lock();
                guard.recorded_playing = true;
                guard.recorded_uri = track.uri.clone();
                guard
                    .pending_resume_seek
                    .take()
                    .filter(|(uri, _)| uri == &track.uri)
                    .map(|(_, ms)| ms)
            };
            local_player.play(path, volume);
            if let Some(ms) = resume_seek {
                local_player.seek(ms);
            }
            session.record_play_started(&track);
        }
        DispatchCmd::UnmatchedLocal { title, stop_local } => {
            if stop_local {
                local_player.stop();
            }
            let _ = tx.send(BridgeMsg::Toast {
                message: format!(
                    "Local file not found for \"{title}\". Click Relink or add its folder in Settings."
                ),
                is_error: true,
            });
            ctx.request_repaint();
        }
        DispatchCmd::PauseAll => {
            local_player.pause();
            let sid = soloist.session_id();
            let _ = soloist.send(sid, SoloistCommand::Pause).await;
        }
    }
}

async fn handle_local_event(
    soloist: &Arc<SoloistManager>,
    state: &Arc<Mutex<SoloistBridgeState>>,
    session: &SessionManager,
    local_player: &LocalPlayer,
    tx: &Sender<BridgeMsg>,
    ctx: &Context,
    event: LocalPlayerEvent,
) {
    let mut emit_snapshot = false;
    let mut dispatch = DispatchCmd::None;
    let mut stage_crossfade_path: Option<PathBuf> = None;
    let mut finalize_then_start: Option<Track> = None;
    let mut history_op = HistoryOp::None;
    let mut error_toast: Option<String> = None;

    {
        let mut g = state.lock();
        if g.active_backend != ActiveBackend::Local {
            return;
        }
        match event {
            LocalPlayerEvent::Playing { duration_ms, .. } => {
                g.playing = true;
                g.buffering = false;
                if duration_ms > 0 {
                    g.duration_ms = duration_ms;
                }
                g.position_at = Some(Instant::now());
                g.error.clear();
                emit_snapshot = true;
            }
            LocalPlayerEvent::Crossfaded { path, duration_ms } => {
                if let Some(next_idx) = g.next_track_index()
                    && g.queue
                        .get(next_idx)
                        .and_then(|t| t.local_path.as_deref())
                        .is_some_and(|p| PathBuf::from(p) == path)
                    && g.advance_next().is_some()
                {
                    if duration_ms > 0 {
                        g.duration_ms = duration_ms;
                    }
                    g.playing = true;
                    g.buffering = false;
                    g.position_ms = 0;
                    g.position_at = Some(Instant::now());
                    if let Some(new_track) = g.current_index.and_then(|i| g.queue.get(i)).cloned()
                    {
                        g.recorded_playing = true;
                        g.recorded_uri = new_track.uri.clone();
                        finalize_then_start = Some(new_track);
                    }
                    emit_snapshot = true;
                }
            }
            LocalPlayerEvent::Paused => {
                g.position_ms = g.projected_position_ms();
                g.playing = false;
                g.buffering = false;
                g.position_at = None;
                if g.recorded_playing {
                    g.recorded_playing = false;
                    history_op = HistoryOp::Paused;
                }
                emit_snapshot = true;
            }
            LocalPlayerEvent::Position {
                position_ms,
                duration_ms,
            } => {
                g.position_ms = position_ms;
                if duration_ms > 0 {
                    g.duration_ms = duration_ms;
                }
                g.position_at = g.playing.then(Instant::now);

                if g.crossfade_secs > 0.2
                    && g.repeat != RepeatMode::Track
                    && g.duration_ms > 0
                {
                    let rem_ms = g.duration_ms.saturating_sub(position_ms);
                    let lead_ms = ((g.crossfade_secs * 1000.0).round() as u32).saturating_add(1_500);
                    if rem_ms <= lead_ms
                        && let Some(next_idx) = g.next_track_index()
                        && let Some(next_track) = g.queue.get(next_idx)
                        && next_track.is_local
                        && let Some(next_path) = next_track.local_path.as_deref()
                    {
                        let path_buf = PathBuf::from(next_path);
                        let key = (g.current_uri.clone(), next_path.to_owned());
                        if g.crossfade_staged_for.as_ref() != Some(&key) {
                            g.crossfade_staged_for = Some(key);
                            stage_crossfade_path = Some(path_buf);
                        }
                    }
                }

                let _ = tx.send(BridgeMsg::Position(PositionHeartbeat {
                    position_ms,
                    duration_ms: g.duration_ms,
                }));
            }
            LocalPlayerEvent::Finished => {
                if g.recorded_playing {
                    g.recorded_playing = false;
                    history_op = HistoryOp::Completed;
                }
                if g.repeat == RepeatMode::Track {
                    g.position_ms = 0;
                    g.position_at = Some(Instant::now());
                    g.playing = true;
                    g.buffering = true;
                    dispatch = g.prepare_current_dispatch();
                } else if g.advance_next().is_some() {
                    dispatch = g.prepare_current_dispatch();
                } else {
                    g.playing = false;
                    g.buffering = false;
                    g.position_ms = g.duration_ms;
                    g.position_at = None;
                }
                emit_snapshot = true;
            }
            LocalPlayerEvent::Error(err) => {
                g.playing = false;
                g.buffering = false;
                g.position_at = None;
                g.error = err.clone();
                if g.recorded_playing {
                    g.recorded_playing = false;
                    history_op = HistoryOp::Paused;
                }
                error_toast = Some(err);
                emit_snapshot = true;
            }
        }
    }

    if let Some(path) = stage_crossfade_path {
        local_player.stage_next_crossfade(Some(path));
    }

    if let Some(new_track) = finalize_then_start {
        session.record_play_finalized(true);
        session.record_play_started(&new_track);
    }

    match history_op {
        HistoryOp::None => {}
        HistoryOp::Started(track) => session.record_play_started(&track),
        HistoryOp::Paused => session.record_play_paused(),
        HistoryOp::Completed => session.record_play_finalized(true),
    }

    if let Some(err) = error_toast {
        let _ = tx.send(BridgeMsg::Toast {
            message: err,
            is_error: true,
        });
    }

    if emit_snapshot {
        let snap = state.lock().snapshot();
        let _ = tx.send(BridgeMsg::SoloistPlayback(snap));
    }

    execute_dispatch(dispatch, soloist, state, session, local_player, tx, ctx).await;
}

async fn handle_soloist_event(
    soloist: &Arc<SoloistManager>,
    state: &Arc<Mutex<SoloistBridgeState>>,
    session: &SessionManager,
    local_player: &LocalPlayer,
    tx: &Sender<BridgeMsg>,
    ctx: &Context,
    event: SoloistEvent,
) {
    let mut emit_snapshot = false;
    let mut next_dispatch = DispatchCmd::None;
    let mut history_op = HistoryOp::None;
    let mut resume_seek_ms: Option<u32> = None;

    {
        let mut g = state.lock();
        if g.active_backend != ActiveBackend::Soloist {
            return;
        }
        let mut natural_end = false;
        match event {
            SoloistEvent::PlaybackState(snap) => {
                let is_playing = snap.status == "playing";
                let is_buffering = snap.status == "loading" || snap.status == "buffering";
                g.playing = is_playing;
                g.buffering = is_buffering;
                g.position_ms = snap.position.projected_now(is_playing);
                g.position_at = is_playing.then(Instant::now);
                g.volume = snap.volume;
                if snap.item.duration_ms > 0 {
                    g.duration_ms = snap.item.duration_ms;
                }
                if !snap.item.is_empty()
                    && (snap.item.uri != g.current_uri || g.current_index.is_none())
                {
                    sync_soloist_track(&mut g, &snap.item);
                }
                emit_snapshot = true;
            }
            SoloistEvent::TrackChanged { item } => {
                if !item.is_empty() {
                    if item.duration_ms > 0 {
                        g.duration_ms = item.duration_ms;
                    }
                    if item.uri != g.current_uri || g.current_index.is_none() {
                        sync_soloist_track(&mut g, &item);
                    }
                    g.buffering = false;
                    emit_snapshot = true;
                }
            }
            SoloistEvent::PlaybackChanged { status } => {
                let was_playing = g.playing;
                g.playing = status == "playing";
                g.buffering = status == "loading" || status == "buffering";
                if g.playing
            && !g.buffering
            && let Some((uri, ms)) = &g.pending_resume_seek
            && uri == &g.current_uri
        {
            resume_seek_ms = Some(*ms);
            g.pending_resume_seek = None;
        }

        if g.playing {
                    g.position_at = Some(Instant::now());
                } else {
                    g.position_ms = g.projected_position_ms();
                    g.position_at = None;
                    // Handle natural track completion if Soloist stopped near track end
                    let near_end = g.duration_ms > 0
                        && g.position_ms.saturating_add(4_000) >= g.duration_ms;
                    if was_playing && (status == "stopped" || status == "idle") && near_end {
                        natural_end = true;
                        if g.repeat == RepeatMode::Track {
                            if !g.current_uri.is_empty() {
                                next_dispatch = g.prepare_current_dispatch();
                            }
                        } else if g.advance_next().is_some() {
                            next_dispatch = g.prepare_current_dispatch();
                        }
                    }
                }
                emit_snapshot = true;
            }
            SoloistEvent::PositionSync { position } => {
                g.position_ms = position.projected_now(g.playing);
                g.position_at = g.playing.then(Instant::now);
                let _ = tx.send(BridgeMsg::Position(PositionHeartbeat {
                    position_ms: g.position_ms,
                    duration_ms: g.duration_ms,
                }));
            }
            SoloistEvent::VolumeChanged { volume } => {
                g.volume = volume;
                let _ = tx.send(BridgeMsg::Volume(volume));
            }
            SoloistEvent::Error { message } => {
                log::warn!("Soloist playback error: {message}");
                g.playing = false;
                g.buffering = false;
                g.error = message.clone();
                emit_snapshot = true;
            }
            SoloistEvent::Disconnected => {
                if g.playing
            && !g.buffering
            && let Some((uri, ms)) = &g.pending_resume_seek
            && uri == &g.current_uri
        {
            resume_seek_ms = Some(*ms);
            g.pending_resume_seek = None;
        }

        if g.playing {
                    g.playing = false;
                    g.buffering = false;
                    g.position_at = None;
                    emit_snapshot = true;
                }
            }
            SoloistEvent::AuthState { .. }
            | SoloistEvent::DeviceChanged { .. }
            | SoloistEvent::ContextChanged { .. }
            | SoloistEvent::OptionsChanged { .. }
            | SoloistEvent::QueueChanged { .. }
            | SoloistEvent::CommandResult { .. } => {}
        }

        if g.playing
            && !g.buffering
            && let Some((uri, ms)) = &g.pending_resume_seek
            && uri == &g.current_uri
        {
            resume_seek_ms = Some(*ms);
            g.pending_resume_seek = None;
        }

        if g.playing {
            if !g.recorded_playing || g.recorded_uri != g.current_uri {
                if let Some(track) = g.current_index.and_then(|idx| g.queue.get(idx)).cloned()
                    && !track.uri.is_empty()
                {
                    g.recorded_playing = true;
                    g.recorded_uri = track.uri.clone();
                    history_op = HistoryOp::Started(track);
                }
            }
        } else if g.recorded_playing {
            g.recorded_playing = false;
            history_op = if natural_end {
                HistoryOp::Completed
            } else {
                HistoryOp::Paused
            };
        }
    }

    match history_op {
        HistoryOp::None => {}
        HistoryOp::Started(track) => session.record_play_started(&track),
        HistoryOp::Paused => session.record_play_paused(),
        HistoryOp::Completed => session.record_play_finalized(true),
    }

    if emit_snapshot {
        let snap = state.lock().snapshot();
        let _ = tx.send(BridgeMsg::SoloistPlayback(snap));
    }

    execute_dispatch(next_dispatch, soloist, state, session, local_player, tx, ctx).await;

    if let Some(ms) = resume_seek_ms {
        let sid = soloist.session_id();
        let _ = soloist.send(sid, SoloistCommand::Seek(ms)).await;
    }
}

fn sync_soloist_track(g: &mut SoloistBridgeState, item: &SoloistEntity) {
    let incoming_uri = item.uri.as_str();
    if let Some(&next_idx) = g.upcoming.first() {
        if g.queue.get(next_idx).is_some_and(|t| t.uri == incoming_uri) {
            if let Some(prev) = g.current_index {
                g.history.push(prev);
            }
            let mut rest = g.upcoming.to_vec();
            rest.remove(0);
            g.upcoming = Arc::from(rest);
            g.current_index = Some(next_idx);
            g.current_uri = incoming_uri.to_owned();
            g.position_ms = 0;
            g.position_at = Some(Instant::now());
            g.prequeued_for = None;
            return;
        }
    }
    if let Some(found) = g.queue.iter().position(|t| t.uri == incoming_uri) {
        g.current_index = Some(found);
        g.current_uri = incoming_uri.to_owned();
        g.prequeued_for = None;
        g.rebuild_upcoming();
    } else if let Some(track) = item.to_track() {
        g.queue = Arc::from([track]);
        g.current_index = Some(0);
        g.upcoming = Arc::from([]);
        g.current_uri = incoming_uri.to_owned();
        g.prequeued_for = None;
        g.queue_revision = g.queue_revision.wrapping_add(1);
    } else {
        g.current_uri = incoming_uri.to_owned();
    }
}

async fn wait_for_session(session_mgr: &SessionManager) -> Result<Session, String> {
    for attempt in 0..24 {
        match session_mgr.session().await {
            Ok(session) => return Ok(session),
            Err(err) if attempt < 23 && err.contains("still in progress") => {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Err(err) => return Err(err),
        }
    }
    session_mgr.session().await
}

async fn tick_soloist_prequeue(
    soloist: &Arc<SoloistManager>,
    state: &Arc<Mutex<SoloistBridgeState>>,
) {
    let maybe_next = {
        let mut g = state.lock();
        if g.active_backend != ActiveBackend::Soloist
            || !g.playing
            || g.buffering
            || g.duration_ms == 0
            || g.repeat == RepeatMode::Track
        {
            return;
        }
        let pos = g.projected_position_ms();
        let rem = g.duration_ms.saturating_sub(pos);
        if rem > SOLOIST_PREQUEUE_LEAD_MS {
            return;
        }
        let Some(next_idx) = g.next_track_index() else {
            return;
        };
        if g.queue[next_idx].is_local {
            return;
        }
        let next_uri = g.queue[next_idx].uri.clone();
        let key = (g.current_uri.clone(), next_uri.clone());
        if g.prequeued_for.as_ref() == Some(&key) {
            return;
        }
        g.prequeued_for = Some(key);
        Some(next_uri)
    };

    if let Some(uri) = maybe_next {
        let sid = soloist.session_id();
        let _ = soloist.send(sid, SoloistCommand::AddToQueue(uri)).await;
    }
}

pub fn collect_playlists_from_tree(
    nodes: &[RootlistNode],
    out: &mut HashMap<String, spite_engine::types::Playlist>,
) {
    for node in nodes {
        match node {
            RootlistNode::Playlist { playlist } => {
                out.insert(playlist.id.clone(), playlist.clone());
            }
            RootlistNode::Folder { children, .. } => {
                collect_playlists_from_tree(children, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(i: usize) -> Track {
        Track {
            id: format!("id_{i}"),
            uri: format!("spotify:track:{i}"),
            name: format!("Track {i}"),
            duration_ms: 180_000,
            ..Track::default()
        }
    }

    #[test]
    fn play_next_and_append_preserve_order_across_shuffle_advances() {
        let mut st = SoloistBridgeState::new(80, &DspSettings::default());
        let tracks: Vec<Track> = (0..4).map(track).collect();
        st.install_queue(tracks, 0, "playlist:p1".to_owned(), true);
        assert_eq!(st.current_index, Some(0));

        assert!(st.play_next(track(10)).is_none());
        assert!(st.append_to_queue(track(11)).is_none());
        assert_eq!(st.queue.len(), 6);
        assert_eq!(st.upcoming.first().copied(), Some(4));
        assert_eq!(st.upcoming.last().copied(), Some(5));

        let next_uri = st.advance_next().unwrap();
        assert_eq!(next_uri, "spotify:track:10");
        assert_eq!(st.current_index, Some(4));
        assert_eq!(st.upcoming.last().copied(), Some(5));
    }

    #[test]
    fn remove_upcoming_and_clear_upcoming_respect_revision() {
        let mut st = SoloistBridgeState::new(80, &DspSettings::default());
        st.install_queue((0..4).map(track).collect(), 0, "album:a1".to_owned(), false);
        let rev = st.queue_revision;

        assert!(!st.remove_upcoming(rev.wrapping_add(1), 2));
        assert!(!st.remove_upcoming(rev, 0)); // cannot remove active track
        assert!(st.remove_upcoming(rev, 2));
        assert_eq!(st.upcoming.as_ref(), &[1, 3]);
        assert_eq!(st.queue_revision, rev.wrapping_add(1));

        st.clear_upcoming();
        assert!(st.upcoming.is_empty());
        assert_eq!(st.queue_revision, rev.wrapping_add(2));
    }
}
