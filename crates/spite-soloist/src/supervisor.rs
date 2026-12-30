use std::future::Future;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{Mutex as AsyncMutex, broadcast, mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

use crate::install::{
    KeyVault, OsKeyringVault, apply_api_key_to_data_dir, extract_binary_from_archive,
    platform_build, probe_version_sync, response_release_tag, vault_blocking,
};
use crate::process::{
    SoloistJob, cleanup_stale_soloist_sync, configure_hidden, send_graceful_stop,
    stderr_has_api_key_error, stderr_has_lock_conflict, summarize_stderr,
};
use crate::protocol::{
    DEFAULT_DEVICE_NAME, SoloistCommand, SoloistEvent, encode_commands, parse_event,
};

/// Exit code documented by Spotify Soloist when a 90-day build has expired.
pub const EXPIRED_EXIT_CODE: i32 = 10;

const MIN_CACHE_SIZE_MB: u64 = 100;
const WS_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(15);
const WS_DISCOVERY_POLL: Duration = Duration::from_millis(50);
const MAX_CRASH_RETRIES: u32 = 3;
const MAX_ARCHIVE_BYTES: usize = 150 * 1024 * 1024;
const API_KEY_MARKER: &str = ".spite_fy_api_key_ready";
const RELEASE_TAG_FILE: &str = ".release_tag";

#[derive(Debug, Error)]
pub enum SoloistError {
    #[error("{0}")]
    InvalidKey(String),
    #[error("{0}")]
    NotReady(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("{0}")]
    Failed(String),
}

impl From<String> for SoloistError {
    fn from(value: String) -> Self {
        Self::Failed(value)
    }
}

/// Normalizes an audio cache limit in MB to what `soloist --cache-size` accepts:
/// `0` (unlimited) or at least `100`.
pub fn clamp_cache_size_mb(mb: u64) -> u64 {
    if mb == 0 {
        0
    } else {
        mb.max(MIN_CACHE_SIZE_MB)
    }
}

/// Validates a user-pasted Spotify Soloist API key without echoing it in errors.
pub fn validate_api_key(raw: &str) -> Result<String, SoloistError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SoloistError::InvalidKey(
            "Enter your Spotify Soloist API key.".to_owned(),
        ));
    }
    if trimmed.len() < 16 || trimmed.len() > 512 {
        return Err(SoloistError::InvalidKey(
            "That does not look like a valid Spotify Soloist API key.".to_owned(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(SoloistError::InvalidKey(
            "The Soloist API key cannot contain spaces or line breaks.".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// App-owned directories for the managed Soloist binary and runtime state.
#[derive(Clone, Debug)]
pub struct SoloistPaths {
    pub binary: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl SoloistPaths {
    pub fn new(root: PathBuf) -> Self {
        let bin_name = platform_build().map_or("soloist", |b| b.binary_name);
        Self {
            binary: root.join("bin").join(bin_name),
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
        }
    }

    pub fn ws_addr_path(&self) -> PathBuf {
        self.data_dir.join("ws.addr")
    }

    pub fn ws_port_path(&self) -> PathBuf {
        self.data_dir.join("ws.port")
    }

    pub fn key_marker_path(&self) -> PathBuf {
        self.data_dir.join(API_KEY_MARKER)
    }

    pub fn release_tag_path(&self) -> PathBuf {
        self.binary
            .parent()
            .unwrap_or(self.binary.as_path())
            .join(RELEASE_TAG_FILE)
    }

    pub fn pid_path(&self) -> PathBuf {
        self.data_dir.join("soloist.pid")
    }
}

/// Initial configuration passed to [`SoloistManager::new`].
#[derive(Clone, Debug)]
pub struct SoloistConfig {
    pub root_dir: PathBuf,
    pub device_name: String,
    pub cache_limit_mb: u64,
    pub initial_volume: u8,
    pub audio_device_id: Option<String>,
    pub proxy_mode: String,
    pub proxy_url: String,
}

impl SoloistConfig {
    pub fn new(root_dir: PathBuf) -> Self {
        Self {
            root_dir,
            device_name: DEFAULT_DEVICE_NAME.to_owned(),
            cache_limit_mb: 0,
            initial_volume: 100,
            audio_device_id: None,
            proxy_mode: "system".to_owned(),
            proxy_url: String::new(),
        }
    }
}

/// Lifecycle state of the managed Soloist daemon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoloistState {
    #[default]
    Off,
    SetupRequired,
    Downloading,
    Starting,
    NeedsPairing,
    Ready,
    Updating,
    Error,
}

/// Result of checking for or applying a Spotify Soloist binary update.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SoloistUpdateOutcome {
    pub status: SoloistStatus,
    pub updated: bool,
    pub message: String,
}

/// Frontend-facing status snapshot for Spotify Soloist.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SoloistStatus {
    pub supported: bool,
    pub enabled: bool,
    pub installed: bool,
    pub version: String,
    pub has_api_key: bool,
    pub state: SoloistState,
    pub logged_in: bool,
    pub is_active: bool,
    pub device_name: String,
    pub error: String,
}

impl SoloistStatus {
    fn initial(supported: bool, installed: bool, has_api_key: bool, device_name: String) -> Self {
        Self {
            supported,
            enabled: false,
            installed,
            version: String::new(),
            has_api_key,
            state: SoloistState::Off,
            logged_in: false,
            is_active: false,
            device_name,
            error: String::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SessionEvent {
    pub session_id: u64,
    pub event: SoloistEvent,
}

#[derive(Default)]
struct ControlState {
    ws_tx: Option<mpsc::Sender<SoloistCommand>>,
    session_id: u64,
    stop_tx: Option<watch::Sender<bool>>,
    child: Option<tokio::process::Child>,
    job: Option<SoloistJob>,
    closed: bool,
}

impl ControlState {
    fn stopping(&self) -> bool {
        self.closed || self.stop_tx.as_ref().is_some_and(|tx| *tx.borrow())
    }
}

enum WsDiscovery {
    Ready(String),
    Exited(Option<i32>),
    TimedOut,
}

/// Supervises the Spotify Soloist binary, OS keyring API key, child process,
/// and local WebSocket control session.
pub struct SoloistManager {
    paths: SoloistPaths,
    configured_device_name: String,
    http: reqwest::Client,
    status_tx: watch::Sender<SoloistStatus>,
    events_tx: broadcast::Sender<SessionEvent>,
    control: Mutex<ControlState>,
    supervisor_task: AsyncMutex<Option<tokio::task::JoinHandle<()>>>,
    op_lock: AsyncMutex<()>,
    binary_install: Arc<AsyncMutex<()>>,
    cache_limit_mb: AtomicU64,
    initial_volume: AtomicU8,
    audio_device_id: Mutex<Option<String>>,
    cached_device_id: Mutex<Option<String>>,
    vault: Arc<dyn KeyVault>,
}

fn build_soloist_http(proxy_mode: &str, proxy_url: &str) -> reqwest::Client {
    let builder = reqwest::Client::builder()
        .user_agent("spitefy/0.2.0")
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120));
    let configured = match proxy_mode.trim().to_ascii_lowercase().as_str() {
        "none" => builder.no_proxy(),
        "manual" => {
            let trimmed = proxy_url.trim();
            match reqwest::Proxy::all(trimmed) {
                Ok(p) => builder
                    .proxy(p.no_proxy(reqwest::NoProxy::from_string("127.0.0.1,localhost,::1"))),
                Err(e) => {
                    log::error!(
                        "Invalid manual proxy URL '{trimmed}' for Soloist: {e}; failing closed"
                    );
                    let mut fc = reqwest::Client::builder();
                    if let Ok(p) = reqwest::Proxy::all("http://127.0.0.1:0") {
                        fc = fc.proxy(p);
                    }
                    fc
                }
            }
        }
        _ => builder,
    };
    configured.build().unwrap_or_else(|e| {
        log::error!("Soloist HTTP client build failed ({e}); failing closed");
        let mut fc = reqwest::Client::builder();
        if let Ok(p) = reqwest::Proxy::all("http://127.0.0.1:0") {
            fc = fc.proxy(p);
        }
        fc.build().expect("fail-closed reqwest client")
    })
}

impl SoloistManager {
    pub fn new(config: SoloistConfig) -> Arc<Self> {
        Self::new_with_vault(config, Arc::new(OsKeyringVault))
    }

    pub(crate) fn new_with_vault(config: SoloistConfig, vault: Arc<dyn KeyVault>) -> Arc<Self> {
        let paths = SoloistPaths::new(config.root_dir);
        let supported = platform_build().is_some();
        let installed = paths.binary.is_file();
        let has_api_key = paths.key_marker_path().is_file();
        let device_name = if config.device_name.trim().is_empty() {
            DEFAULT_DEVICE_NAME.to_owned()
        } else {
            config.device_name.trim().to_owned()
        };
        let initial =
            SoloistStatus::initial(supported, installed, has_api_key, device_name.clone());
        let (status_tx, _) = watch::channel(initial);
        let (events_tx, _) = broadcast::channel(128);
        let http = build_soloist_http(&config.proxy_mode, &config.proxy_url);
        let cached_device_id = std::fs::read_to_string(paths.data_dir.join(".device_id"))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Arc::new(Self {
            paths,
            configured_device_name: device_name,
            http,
            status_tx,
            events_tx,
            control: Mutex::new(ControlState::default()),
            supervisor_task: AsyncMutex::new(None),
            op_lock: AsyncMutex::new(()),
            binary_install: Arc::new(AsyncMutex::new(())),
            cache_limit_mb: AtomicU64::new(config.cache_limit_mb),
            initial_volume: AtomicU8::new(config.initial_volume.min(100)),
            audio_device_id: Mutex::new(config.audio_device_id.filter(|s| !s.trim().is_empty())),
            cached_device_id: Mutex::new(cached_device_id),
            vault,
        })
    }

    pub fn paths(&self) -> &SoloistPaths {
        &self.paths
    }

    pub fn status(&self) -> SoloistStatus {
        self.status_tx.borrow().clone()
    }

    pub fn subscribe_status(&self) -> watch::Receiver<SoloistStatus> {
        self.status_tx.subscribe()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<SessionEvent> {
        self.events_tx.subscribe()
    }

    pub fn set_cache_limit_mb(&self, mb: u64) {
        self.cache_limit_mb.store(mb, Ordering::Relaxed);
    }

    pub fn set_initial_volume(&self, volume: u8) {
        self.initial_volume
            .store(volume.min(100), Ordering::Relaxed);
    }

    pub fn set_audio_device_id(&self, id: Option<String>) {
        *self.audio_device_id.lock() = id.filter(|s| !s.trim().is_empty());
    }

    pub fn is_connected(&self) -> bool {
        self.control.lock().ws_tx.is_some()
    }

    pub fn session_id(&self) -> u64 {
        self.control.lock().session_id
    }

    pub fn device_id(&self) -> Option<String> {
        self.cached_device_id.lock().clone()
    }

    fn refresh_cached_device_id(&self) {
        let id = std::fs::read_to_string(self.paths.data_dir.join(".device_id"))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        if id.is_some() {
            *self.cached_device_id.lock() = id;
        }
    }

    pub async fn activate_and_wait(&self, timeout: Duration) -> Result<bool, SoloistError> {
        if self.status().is_active {
            return Ok(true);
        }
        let mut status_rx = self.subscribe_status();
        self.send_command(SoloistCommand::Activate).await?;
        let activated = tokio::time::timeout(timeout, async {
            loop {
                if status_rx.borrow_and_update().is_active {
                    return true;
                }
                if status_rx.changed().await.is_err() {
                    return false;
                }
            }
        })
        .await
        .unwrap_or(false);
        Ok(activated)
    }

    /// Probes version and checks the OS credential vault asynchronously so initial
    /// status reflects reality even before calling `start`.
    pub async fn refresh_probe(&self) -> SoloistStatus {
        let installed = self.paths.binary.is_file();
        let has_key = self.refresh_has_api_key().await;
        let version = if installed && self.status().version.is_empty() {
            let bin = self.paths.binary.clone();
            tokio::task::spawn_blocking(move || probe_version_sync(&bin))
                .await
                .ok()
                .flatten()
                .unwrap_or_default()
        } else {
            self.status().version
        };
        self.update_status(|s| {
            s.installed = installed;
            s.has_api_key = has_key;
            if !version.is_empty() {
                s.version = version;
            }
        })
    }

    fn update_status(&self, mutate: impl FnOnce(&mut SoloistStatus)) -> SoloistStatus {
        let mut updated = None;
        self.status_tx.send_if_modified(|current| {
            let before = current.clone();
            mutate(current);
            updated = Some(current.clone());
            *current != before
        });
        updated.unwrap_or_else(|| self.status())
    }

    /// Sends a command to the active WebSocket session without session gating.
    pub async fn send_command(&self, command: SoloistCommand) -> Result<(), SoloistError> {
        let session_id = self.session_id();
        self.send_for_session(session_id, command).await
    }

    /// Sends a command only if `session_id` matches the active WS connection.
    pub async fn send_for_session(
        &self,
        session_id: u64,
        command: SoloistCommand,
    ) -> Result<(), SoloistError> {
        let tx = {
            let ctl = self.control.lock();
            if ctl.session_id != session_id {
                return Err(SoloistError::NotReady(
                    "Spotify Soloist reconnected. Try again in a moment.".to_owned(),
                ));
            }
            ctl.ws_tx.clone()
        };
        let Some(tx) = tx else {
            return Err(SoloistError::NotReady(self.not_ready_message()));
        };
        tx.send(command)
            .await
            .map_err(|_| SoloistError::NotReady(self.not_ready_message()))
    }

    pub fn not_ready_message(&self) -> String {
        let status = self.status();
        if !status.supported {
            return "Spotify Soloist is not supported on this platform.".to_owned();
        }
        if !status.has_api_key {
            return "Add your Spotify Soloist API key to start local playback.".to_owned();
        }
        match status.state {
            SoloistState::Downloading => {
                "Spotify Soloist is downloading. Try again in a moment.".to_owned()
            }
            SoloistState::Updating => {
                "Spotify Soloist is updating. Try again in a moment.".to_owned()
            }
            SoloistState::Starting => {
                "Spotify Soloist is starting up. Try again in a moment.".to_owned()
            }
            SoloistState::NeedsPairing => format!(
                "Pair once in Spotify: select \"{}\" in Spotify's Connect device picker.",
                status.device_name
            ),
            SoloistState::Error if !status.error.is_empty() => status.error,
            _ => "Spotify Soloist is not connected yet.".to_owned(),
        }
    }

    pub async fn start(self: &Arc<Self>) -> SoloistStatus {
        self.set_enabled(true).await
    }

    pub async fn stop(self: &Arc<Self>) -> SoloistStatus {
        self.set_enabled(false).await
    }

    pub async fn set_enabled(self: &Arc<Self>, enabled: bool) -> SoloistStatus {
        let _op = self.op_lock.lock().await;
        if !enabled {
            self.stop_locked().await;
            return self.update_status(|s| {
                s.enabled = false;
                s.state = SoloistState::Off;
                s.logged_in = false;
                s.is_active = false;
                s.error.clear();
            });
        }
        let current = self.status();
        if !current.supported {
            return current;
        }
        let recovering = current.enabled
            && matches!(
                current.state,
                SoloistState::Error | SoloistState::SetupRequired | SoloistState::Off
            );
        if current.enabled && !recovering {
            return current;
        }
        let has_key = self.refresh_has_api_key().await;
        let installed = self.paths.binary.is_file();
        if recovering && has_key {
            self.stop_locked().await;
        }
        let status = self.update_status(|s| {
            s.enabled = true;
            s.has_api_key = has_key;
            s.installed = installed;
            s.error.clear();
            s.state = if !has_key {
                SoloistState::SetupRequired
            } else if installed {
                SoloistState::Starting
            } else {
                SoloistState::Downloading
            };
        });
        if !has_key {
            return status;
        }
        self.start_supervisor_locked().await;
        self.status()
    }

    pub async fn save_api_key(
        self: &Arc<Self>,
        raw_key: &str,
    ) -> Result<SoloistStatus, SoloistError> {
        let _op = self.op_lock.lock().await;
        let key = validate_api_key(raw_key)?;
        let installed = self.paths.binary.is_file();
        let enabled = self.status().enabled;
        if !enabled && installed {
            apply_api_key_to_data_dir(
                &self.paths.binary,
                &self.paths.data_dir,
                &self.paths.key_marker_path(),
                &key,
            )
            .await
            .map_err(SoloistError::Failed)?;
        }
        let key_for_vault = key.clone();
        let vault = Arc::clone(&self.vault);
        vault_blocking("Soloist credential store task failed", move || {
            vault.save(&key_for_vault)
        })
        .await
        .map_err(SoloistError::Failed)?;

        if enabled {
            let _ = tokio::fs::remove_file(self.paths.key_marker_path()).await;
        }
        self.update_status(|s| {
            s.has_api_key = true;
            s.installed = installed;
            s.error.clear();
            if enabled {
                s.state = if installed {
                    SoloistState::Starting
                } else {
                    SoloistState::Downloading
                };
            }
        });
        if enabled {
            self.stop_locked().await;
            self.start_supervisor_locked().await;
        }
        Ok(self.status())
    }

    pub async fn clear_api_key(self: &Arc<Self>) -> Result<SoloistStatus, SoloistError> {
        let _op = self.op_lock.lock().await;
        self.stop_locked().await;
        let bin = self.paths.binary.clone();
        let data_dir = self.paths.data_dir.clone();
        let _ =
            tokio::task::spawn_blocking(move || cleanup_stale_soloist_sync(&bin, &data_dir)).await;
        let vault = Arc::clone(&self.vault);
        vault_blocking("Soloist credential store task failed", move || {
            vault.erase()
        })
        .await
        .map_err(SoloistError::Failed)?;
        if self.paths.data_dir.exists() {
            let _ = tokio::fs::remove_dir_all(&self.paths.data_dir).await;
        }
        Ok(self.update_status(|s| {
            s.has_api_key = false;
            s.logged_in = false;
            s.is_active = false;
            s.error.clear();
            s.state = if s.enabled {
                SoloistState::SetupRequired
            } else {
                SoloistState::Off
            };
        }))
    }

    pub async fn restart(self: &Arc<Self>) -> SoloistStatus {
        let _op = self.op_lock.lock().await;
        self.stop_locked().await;
        let has_key = self.refresh_has_api_key().await;
        let installed = self.paths.binary.is_file();
        let enabled = self.status().enabled;
        let status = self.update_status(|s| {
            s.has_api_key = has_key;
            s.installed = installed;
            s.logged_in = false;
            s.is_active = false;
            s.error.clear();
            s.state = if !enabled {
                SoloistState::Off
            } else if !has_key {
                SoloistState::SetupRequired
            } else if installed {
                SoloistState::Starting
            } else {
                SoloistState::Downloading
            };
        });
        if enabled && has_key {
            self.start_supervisor_locked().await;
            self.status()
        } else {
            status
        }
    }

    pub async fn reset_session(self: &Arc<Self>) -> Result<SoloistStatus, SoloistError> {
        let _op = self.op_lock.lock().await;
        let was_enabled = self.status().enabled;
        self.stop_locked().await;
        let bin = self.paths.binary.clone();
        let data_dir = self.paths.data_dir.clone();
        let _ =
            tokio::task::spawn_blocking(move || cleanup_stale_soloist_sync(&bin, &data_dir)).await;
        if self.paths.data_dir.exists()
            && let Err(err) = tokio::fs::remove_dir_all(&self.paths.data_dir).await
        {
            let msg = format!(
                "Could not clear Soloist session data ({}): {err}",
                self.paths.data_dir.display()
            );
            self.update_status(|s| {
                s.state = SoloistState::Error;
                s.error = msg.clone();
            });
            return Err(SoloistError::Failed(msg));
        }
        let has_key = self.refresh_has_api_key().await;
        let installed = self.paths.binary.is_file();
        self.update_status(|s| {
            s.has_api_key = has_key;
            s.installed = installed;
            s.logged_in = false;
            s.is_active = false;
            s.error.clear();
            s.state = if !was_enabled {
                SoloistState::Off
            } else if !has_key {
                SoloistState::SetupRequired
            } else if installed {
                SoloistState::Starting
            } else {
                SoloistState::Downloading
            };
        });
        if was_enabled && has_key {
            self.start_supervisor_locked().await;
        }
        Ok(self.status())
    }

    pub async fn check_for_update(self: &Arc<Self>) -> Result<SoloistUpdateOutcome, SoloistError> {
        let _op = self.op_lock.lock().await;
        let build = platform_build().ok_or_else(|| {
            SoloistError::Unsupported(
                "Spotify Soloist has no official build for this platform.".to_owned(),
            )
        })?;
        let already_installed = self.paths.binary.is_file();
        let cached_tag = if already_installed {
            tokio::fs::read_to_string(self.paths.release_tag_path())
                .await
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        } else {
            None
        };
        if let Some(cached) = cached_tag.as_deref()
            && let Ok(resp) = self.http.head(build.url).send().await
            && resp.status().is_success()
            && response_release_tag(&resp).as_deref() == Some(cached)
        {
            return Ok(SoloistUpdateOutcome {
                status: self.status(),
                updated: false,
                message: "Already on the latest version.".to_owned(),
            });
        }

        let previous = self.status();
        let phase = if already_installed {
            SoloistState::Updating
        } else {
            SoloistState::Downloading
        };
        let (bytes, release_tag) = match self.fetch_archive(build.url, phase).await {
            Ok(fetched) => fetched,
            Err(error) => {
                if already_installed {
                    self.update_status(|s| {
                        s.state = previous.state;
                    });
                } else {
                    self.update_status(|s| {
                        s.state = SoloistState::Error;
                        s.error = error.clone();
                    });
                }
                return Err(SoloistError::Failed(error));
            }
        };

        let dest = self.paths.binary.clone();
        let staged = dest.with_extension("staged");
        let binary_name = build.binary_name;
        let staged_for_extract = staged.clone();
        let _install_guard = self.binary_install.lock().await;
        let extracted = tokio::task::spawn_blocking(move || -> Result<String, String> {
            let _ = std::fs::remove_file(&staged_for_extract);
            extract_binary_from_archive(&bytes, binary_name, &staged_for_extract)?;
            let version = probe_version_sync(&staged_for_extract).unwrap_or_default();
            Ok(version)
        })
        .await
        .map_err(|e| SoloistError::Failed(format!("Soloist extraction task failed: {e}")))?;
        drop(_install_guard);

        let version = match extracted {
            Ok(v) => v,
            Err(error) => {
                let _ = tokio::fs::remove_file(&staged).await;
                if already_installed {
                    self.update_status(|s| {
                        s.state = previous.state;
                        s.error = error.clone();
                    });
                } else {
                    self.update_status(|s| {
                        s.state = SoloistState::Error;
                        s.logged_in = false;
                        s.is_active = false;
                        s.error = error.clone();
                    });
                }
                return Err(SoloistError::Failed(error));
            }
        };

        self.stop_locked().await;
        let mut rename_err = None;
        for attempt in 0..5_u32 {
            match tokio::fs::rename(&staged, &dest).await {
                Ok(()) => {
                    rename_err = None;
                    break;
                }
                Err(err) => {
                    rename_err = Some(err);
                    if attempt < 4 {
                        tokio::time::sleep(Duration::from_millis(50 * u64::from(attempt + 1)))
                            .await;
                    }
                }
            }
        }
        if let Some(err) = rename_err {
            let _ = tokio::fs::remove_file(&staged).await;
            let error = format!("could not install updated Soloist binary: {err}");
            self.update_status(|s| {
                s.state = SoloistState::Error;
                s.logged_in = false;
                s.is_active = false;
                s.error = error.clone();
            });
            return Err(SoloistError::Failed(error));
        }
        if let Some(tag) = release_tag.as_deref() {
            let _ = tokio::fs::write(self.paths.release_tag_path(), tag).await;
        }
        self.update_status(|s| {
            s.installed = true;
            s.version = version.clone();
            s.error.clear();
        });
        if previous.enabled && self.status().has_api_key {
            self.start_supervisor_locked().await;
        } else {
            self.update_status(|s| {
                s.state = if s.enabled {
                    SoloistState::SetupRequired
                } else {
                    SoloistState::Off
                };
            });
        }
        let updated = !already_installed
            || version != previous.version
            || (release_tag.is_some() && release_tag != cached_tag);
        let message = if !already_installed {
            "Downloaded Spotify Soloist.".to_owned()
        } else if updated {
            "Updated to the latest version.".to_owned()
        } else {
            "Already on the latest version.".to_owned()
        };
        Ok(SoloistUpdateOutcome {
            status: self.status(),
            updated,
            message,
        })
    }

    pub async fn shutdown(self: &Arc<Self>) {
        {
            let mut ctl = self.control.lock();
            ctl.closed = true;
            self.request_stop_graceful(&mut ctl);
        }
        let mut task = self.supervisor_task.lock().await;
        if let Some(handle) = task.take() {
            let _ = handle.await;
        } else {
            self.kill_child().await;
        }
    }

    pub fn shutdown_sync(&self) {
        let mut ctl = self.control.lock();
        ctl.closed = true;
        self.request_stop_immediate(&mut ctl);
        let _ = std::fs::remove_file(self.paths.ws_addr_path());
        let _ = std::fs::remove_file(self.paths.ws_port_path());
        let _ = std::fs::remove_file(self.paths.pid_path());
    }

    async fn refresh_has_api_key(&self) -> bool {
        if self.paths.key_marker_path().is_file() {
            return true;
        }
        let vault = Arc::clone(&self.vault);
        vault_blocking("Soloist credential read failed", move || vault.load())
            .await
            .ok()
            .flatten()
            .is_some()
    }

    fn request_stop_graceful(&self, ctl: &mut ControlState) {
        if let Some(tx) = &ctl.stop_tx {
            tx.send_replace(true);
        }
        self.end_session(ctl);
    }

    fn request_stop_immediate(&self, ctl: &mut ControlState) {
        if let Some(tx) = &ctl.stop_tx {
            tx.send_replace(true);
        }
        self.end_session(ctl);
        if let Some(job) = ctl.job.take() {
            job.terminate();
        }
        if let Some(child) = ctl.child.as_mut() {
            let _ = child.start_kill();
        }
    }

    fn end_session(&self, ctl: &mut ControlState) {
        if ctl.ws_tx.take().is_none() {
            return;
        }
        ctl.session_id = ctl.session_id.wrapping_add(1);
        self.update_status(|s| {
            s.logged_in = false;
            s.is_active = false;
        });
        let _ = self.events_tx.send(SessionEvent {
            session_id: ctl.session_id,
            event: SoloistEvent::Disconnected,
        });
    }

    async fn stop_locked(&self) {
        self.request_stop_graceful(&mut self.control.lock());
        let mut task = self.supervisor_task.lock().await;
        if let Some(handle) = task.take() {
            let _ = handle.await;
        } else {
            self.kill_child().await;
        }
        let _install = self.binary_install.lock().await;
    }

    async fn start_supervisor_locked(self: &Arc<Self>) {
        self.start_task_locked(Self::run_supervisor).await;
    }

    async fn start_task_locked<F: Future<Output = ()> + Send + 'static>(
        self: &Arc<Self>,
        run: impl FnOnce(Arc<Self>) -> F,
    ) {
        self.stop_locked().await;
        let mut task = self.supervisor_task.lock().await;
        let mut ctl = self.control.lock();
        if ctl.closed {
            return;
        }
        let (stop_tx, mut stop_rx) = watch::channel(false);
        ctl.stop_tx = Some(stop_tx);
        let run = run(Arc::clone(self));
        let manager = Arc::clone(self);
        *task = Some(tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = stop_rx.changed() => {}
                _ = run => {}
            }
            manager.end_session(&mut manager.control.lock());
            manager.kill_child().await;
        }));
    }

    async fn ensure_key_applied(&self) -> Result<(), String> {
        if self.paths.key_marker_path().is_file() {
            return Ok(());
        }
        let vault = Arc::clone(&self.vault);
        let key = vault_blocking("Soloist credential read failed", move || vault.load())
            .await?
            .ok_or_else(|| {
                "No Spotify Soloist API key saved. Add your Soloist API key first.".to_owned()
            })?;
        apply_api_key_to_data_dir(
            &self.paths.binary,
            &self.paths.data_dir,
            &self.paths.key_marker_path(),
            &key,
        )
        .await
    }

    async fn fetch_archive(
        &self,
        url: &str,
        phase: SoloistState,
    ) -> Result<(Vec<u8>, Option<String>), String> {
        self.update_status(|s| {
            s.state = phase;
            s.error.clear();
        });
        log::info!("downloading Spotify Soloist from {url}");
        let mut response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Could not download Spotify Soloist: {e}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "Spotify Soloist download returned HTTP {}",
                response.status().as_u16()
            ));
        }
        let release_tag = response_release_tag(&response);
        if let Some(len) = response.content_length()
            && len > MAX_ARCHIVE_BYTES as u64
        {
            return Err(format!(
                "Spotify Soloist archive exceeds maximum allowed size ({MAX_ARCHIVE_BYTES} bytes)."
            ));
        }
        let mut buf = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| format!("Could not read Spotify Soloist download: {e}"))?
        {
            if buf.len().saturating_add(chunk.len()) > MAX_ARCHIVE_BYTES {
                return Err(format!(
                    "Spotify Soloist archive exceeds maximum allowed size ({MAX_ARCHIVE_BYTES} bytes)."
                ));
            }
            buf.extend_from_slice(&chunk);
        }
        Ok((buf, release_tag))
    }

    async fn download_and_extract(&self, phase: SoloistState) -> Result<String, String> {
        let build = platform_build()
            .ok_or_else(|| "Spotify Soloist has no official build for this platform.".to_owned())?;
        let (bytes, release_tag) = self.fetch_archive(build.url, phase).await?;
        let dest = self.paths.binary.clone();
        let binary_name = build.binary_name;
        let _install = self.binary_install.lock().await;
        if self.control.lock().stopping() {
            return Err("Spotify Soloist startup was cancelled.".to_owned());
        }
        let version = tokio::task::spawn_blocking(move || -> Result<String, String> {
            extract_binary_from_archive(&bytes, binary_name, &dest)?;
            Ok(probe_version_sync(&dest).unwrap_or_default())
        })
        .await
        .map_err(|e| format!("Soloist extraction task failed: {e}"))??;
        if let Some(tag) = release_tag {
            let _ = tokio::fs::write(self.paths.release_tag_path(), tag).await;
        }
        self.update_status(|s| {
            s.installed = true;
            s.version = version.clone();
        });
        Ok(version)
    }

    async fn run_supervisor(self: Arc<Self>) {
        if !self.paths.binary.is_file() {
            if let Err(error) = self.download_and_extract(SoloistState::Downloading).await {
                log::error!("Soloist download failed: {error}");
                self.set_supervisor_error(error);
                return;
            }
        } else if self.status().version.is_empty() {
            let bin = self.paths.binary.clone();
            if let Ok(Some(version)) =
                tokio::task::spawn_blocking(move || probe_version_sync(&bin)).await
            {
                self.update_status(|s| {
                    s.installed = true;
                    s.version = version;
                });
            }
        }

        if let Err(error) = self.ensure_key_applied().await {
            log::error!("Soloist key setup failed: {error}");
            self.set_supervisor_error(error);
            return;
        }

        let mut crash_count: u32 = 0;
        let mut updated_for_expiry = false;
        let mut retried_stale_cleanup = false;
        let mut retried_key_reapply = false;

        loop {
            self.update_status(|s| {
                s.state = SoloistState::Starting;
                s.logged_in = false;
                s.is_active = false;
                s.error.clear();
            });

            if let Err(e) = tokio::fs::create_dir_all(&self.paths.data_dir).await {
                self.set_supervisor_error(format!("Could not create Soloist data dir: {e}"));
                return;
            }
            if let Err(e) = tokio::fs::create_dir_all(&self.paths.cache_dir).await {
                self.set_supervisor_error(format!("Could not create Soloist cache dir: {e}"));
                return;
            }
            {
                let bin = self.paths.binary.clone();
                let data_dir = self.paths.data_dir.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    cleanup_stale_soloist_sync(&bin, &data_dir)
                })
                .await;
            }
            let _ = tokio::fs::remove_file(self.paths.ws_addr_path()).await;
            let _ = tokio::fs::remove_file(self.paths.ws_port_path()).await;

            let cache_mb = clamp_cache_size_mb(self.cache_limit_mb.load(Ordering::Relaxed));
            let initial_vol = self.initial_volume.load(Ordering::Relaxed).min(100);
            let audio_device_id = self.audio_device_id.lock().clone();

            let mut cmd = tokio::process::Command::new(&self.paths.binary);
            cmd.arg("-n")
                .arg(&self.configured_device_name)
                .arg("-D")
                .arg(&self.paths.data_dir)
                .arg("-C")
                .arg(&self.paths.cache_dir)
                .arg("-z")
                .arg(cache_mb.to_string())
                .arg("-i")
                .arg(initial_vol.to_string())
                .arg("-w")
                .arg("127.0.0.1:0");
            if let Some(dev_id) = audio_device_id.as_deref().filter(|s| !s.is_empty()) {
                cmd.arg("-d").arg(dev_id);
            }
            cmd.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            configure_hidden(&mut cmd);

            let (stdout, stderr) = {
                if self.control.lock().stopping() {
                    return;
                }
                let mut child = match cmd.spawn() {
                    Ok(child) => child,
                    Err(error) => {
                        self.set_supervisor_error(format!(
                            "Could not start Spotify Soloist: {error}"
                        ));
                        return;
                    }
                };
                let job = SoloistJob::new();
                if let Some(ref j) = job {
                    j.assign_child(&child);
                }
                let pipes = (child.stdout.take(), child.stderr.take());
                let mut ctl = self.control.lock();
                if ctl.stopping() {
                    if let Some(j) = job {
                        j.terminate();
                    }
                    let _ = child.start_kill();
                    return;
                }
                ctl.job = job;
                ctl.child = Some(child);
                pipes
            };

            let recent_stderr = Arc::new(Mutex::new(Vec::<String>::new()));
            let stderr_handle = stderr.map(|stderr| {
                let recent = Arc::clone(&recent_stderr);
                tokio::spawn(async move {
                    let mut lines = BufReader::new(stderr).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            log::warn!("soloist: {trimmed}");
                            let mut guard = recent.lock();
                            if guard.len() >= 12 {
                                guard.remove(0);
                            }
                            guard.push(trimmed.to_owned());
                        }
                    }
                })
            });
            if let Some(stdout) = stdout {
                tokio::spawn(async move {
                    let mut lines = BufReader::new(stdout).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            log::info!("soloist: {trimmed}");
                        }
                    }
                });
            }

            match self.wait_for_ws_endpoint().await {
                WsDiscovery::Exited(code) => {
                    if let Some(handle) = stderr_handle {
                        let _ = tokio::time::timeout(Duration::from_millis(250), handle).await;
                    }
                    if self.control.lock().stopping() {
                        return;
                    }
                    if code == Some(EXPIRED_EXIT_CODE) && !updated_for_expiry {
                        log::info!(
                            "Spotify Soloist build expired (exit code 10); updating automatically"
                        );
                        updated_for_expiry = true;
                        match self.download_and_extract(SoloistState::Updating).await {
                            Ok(_) => continue,
                            Err(error) => {
                                self.set_supervisor_error(error);
                                return;
                            }
                        }
                    }
                    let lines = recent_stderr.lock().clone();
                    if stderr_has_lock_conflict(&lines) && !retried_stale_cleanup {
                        retried_stale_cleanup = true;
                        log::warn!(
                            "Soloist reported an active session lock; cleaning up stale process and retrying once"
                        );
                        let bin = self.paths.binary.clone();
                        let data_dir = self.paths.data_dir.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            cleanup_stale_soloist_sync(&bin, &data_dir)
                        })
                        .await;
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        continue;
                    }
                    if stderr_has_api_key_error(&lines) && !retried_key_reapply {
                        retried_key_reapply = true;
                        log::warn!(
                            "Soloist stored API key was unreadable; re-applying from OS credential store and retrying once"
                        );
                        let _ = tokio::fs::remove_file(self.paths.key_marker_path()).await;
                        let _ = tokio::fs::remove_file(
                            self.paths.data_dir.join("credentials").join("api_key"),
                        )
                        .await;
                        if let Err(error) = self.ensure_key_applied().await {
                            self.set_supervisor_error(error);
                            return;
                        }
                        continue;
                    }
                    let detail = summarize_stderr(&lines);
                    let message = if detail.is_empty() {
                        format!("Spotify Soloist exited unexpectedly (code {code:?}).")
                    } else {
                        format!("Spotify Soloist stopped: {detail}")
                    };
                    if code == Some(1) {
                        self.set_supervisor_error(message);
                        return;
                    }
                    crash_count += 1;
                    if crash_count > MAX_CRASH_RETRIES {
                        self.set_supervisor_error(message);
                        return;
                    }
                    tokio::time::sleep(Duration::from_secs(u64::from(crash_count) * 2)).await;
                }
                WsDiscovery::TimedOut => {
                    self.set_supervisor_error(
                        "Spotify Soloist started but did not open its local WebSocket API."
                            .to_owned(),
                    );
                    return;
                }
                WsDiscovery::Ready(ws_url) => {
                    log::info!("connecting to Spotify Soloist at {ws_url}");
                    let session_started = Instant::now();
                    self.run_ws_session(&ws_url).await;
                    {
                        let mut ctl = self.control.lock();
                        self.end_session(&mut ctl);
                        if ctl.stopping() {
                            return;
                        }
                    }
                    if session_started.elapsed() >= Duration::from_secs(5) {
                        crash_count = 0;
                        retried_stale_cleanup = false;
                        retried_key_reapply = false;
                    }
                    let exit_code = self.wait_for_child_exit().await;
                    if let Some(code) = exit_code {
                        if let Some(handle) = stderr_handle {
                            let _ = tokio::time::timeout(Duration::from_millis(250), handle).await;
                        }
                        if code == Some(EXPIRED_EXIT_CODE) && !updated_for_expiry {
                            log::info!("Spotify Soloist build expired; updating automatically");
                            updated_for_expiry = true;
                            match self.download_and_extract(SoloistState::Updating).await {
                                Ok(_) => continue,
                                Err(error) => {
                                    self.set_supervisor_error(error);
                                    return;
                                }
                            }
                        }
                        crash_count += 1;
                        if crash_count > MAX_CRASH_RETRIES {
                            let lines = recent_stderr.lock().clone();
                            let detail = summarize_stderr(&lines);
                            self.set_supervisor_error(if detail.is_empty() {
                                format!("Spotify Soloist exited (code {code:?}).")
                            } else {
                                format!("Spotify Soloist stopped: {detail}")
                            });
                            return;
                        }
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    } else {
                        {
                            let mut ctl = self.control.lock();
                            if let Some(job) = ctl.job.take() {
                                job.terminate();
                            }
                            if let Some(proc) = ctl.child.as_mut() {
                                let _ = proc.start_kill();
                            }
                        }
                        if self.wait_for_child_exit().await.is_none() {
                            self.set_supervisor_error(
                                "Could not stop Spotify Soloist after losing its local API."
                                    .to_owned(),
                            );
                            return;
                        }
                        crash_count += 1;
                        if crash_count > MAX_CRASH_RETRIES {
                            self.set_supervisor_error(
                                "Lost connection to Spotify Soloist local API.".to_owned(),
                            );
                            return;
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            }
        }
    }

    fn set_supervisor_error(&self, error: String) {
        self.update_status(|s| {
            s.state = SoloistState::Error;
            s.logged_in = false;
            s.is_active = false;
            s.error = error;
        });
    }

    async fn kill_child(&self) {
        let (job, child) = {
            let mut ctl = self.control.lock();
            (ctl.job.take(), ctl.child.take())
        };
        if let Some(mut proc) = child {
            let signaled = if let Some(pid) = proc.id() {
                tokio::task::spawn_blocking(move || send_graceful_stop(pid))
                    .await
                    .unwrap_or(false)
            } else {
                false
            };
            let exited_gracefully = if signaled {
                tokio::time::timeout(Duration::from_millis(2500), proc.wait())
                    .await
                    .is_ok_and(|res| res.is_ok())
            } else {
                false
            };
            if !exited_gracefully {
                if let Some(ref j) = job {
                    j.terminate();
                }
                let _ = proc.start_kill();
                let _ = proc.wait().await;
            }
        } else if let Some(ref j) = job {
            j.terminate();
        }
        drop(job);
        let _ = tokio::fs::remove_file(self.paths.ws_addr_path()).await;
        let _ = tokio::fs::remove_file(self.paths.ws_port_path()).await;
        let _ = tokio::fs::remove_file(self.paths.pid_path()).await;
    }

    fn reap_child_if_exited(&self) -> Option<Option<i32>> {
        let mut ctl = self.control.lock();
        let status = ctl.child.as_mut()?.try_wait().ok()??;
        ctl.child = None;
        if let Some(job) = ctl.job.take() {
            job.terminate();
        }
        Some(status.code())
    }

    async fn wait_for_child_exit(&self) -> Option<Option<i32>> {
        let deadline = Instant::now() + Duration::from_millis(2000);
        loop {
            if let Some(code) = self.reap_child_if_exited() {
                return Some(code);
            }
            if Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(WS_DISCOVERY_POLL).await;
        }
    }

    async fn wait_for_ws_endpoint(&self) -> WsDiscovery {
        let deadline = Instant::now() + WS_DISCOVERY_TIMEOUT;
        loop {
            if let (Ok(addr), Ok(port)) = (
                tokio::fs::read_to_string(self.paths.ws_addr_path()).await,
                tokio::fs::read_to_string(self.paths.ws_port_path()).await,
            ) {
                let addr = addr.trim();
                let port: u16 = port.trim().parse().unwrap_or(0);
                if let Ok(ip) = addr.parse::<std::net::IpAddr>()
                    && ip.is_loopback()
                    && port > 0
                {
                    let url = match ip {
                        std::net::IpAddr::V4(v4) => format!("ws://{v4}:{port}"),
                        std::net::IpAddr::V6(v6) => format!("ws://[{v6}]:{port}"),
                    };
                    return WsDiscovery::Ready(url);
                }
            }
            if let Some(code) = self.reap_child_if_exited() {
                return WsDiscovery::Exited(code);
            }
            if Instant::now() >= deadline {
                return WsDiscovery::TimedOut;
            }
            tokio::time::sleep(WS_DISCOVERY_POLL).await;
        }
    }

    async fn run_ws_session(&self, ws_url: &str) {
        let mut stream = None;
        for attempt in 0..5u8 {
            match tokio_tungstenite::connect_async(ws_url).await {
                Ok((ws, _)) => {
                    stream = Some(ws);
                    break;
                }
                Err(error) => {
                    if attempt == 4 {
                        log::warn!("could not connect to Soloist WebSocket {ws_url}: {error}");
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
            }
        }
        let Some(stream) = stream else {
            return;
        };

        let (mut write, mut read) = stream.split();
        let (cmd_tx, mut cmd_rx) = mpsc::channel::<SoloistCommand>(64);
        self.refresh_cached_device_id();
        {
            let mut ctl = self.control.lock();
            if ctl.stopping() {
                return;
            }
            ctl.ws_tx = Some(cmd_tx);
        }

        if let Some(init_frame) = encode_commands(&SoloistCommand::GetAuthState)
            .into_iter()
            .next()
        {
            let _ = write.send(Message::Text(init_frame.into())).await;
        }

        loop {
            tokio::select! {
                cmd = cmd_rx.recv() => {
                    let Some(cmd) = cmd else { return; };
                    for frame in encode_commands(&cmd) {
                        if write.send(Message::Text(frame.into())).await.is_err() {
                            return;
                        }
                    }
                }
                incoming = read.next() => {
                    match incoming {
                        Some(Ok(Message::Text(text))) => {
                            if let Some(event) = parse_event(&text) {
                                let ctl = self.control.lock();
                                if ctl.stopping() {
                                    return;
                                }
                                self.apply_event_to_status(&event);
                                let _ = self.events_tx.send(SessionEvent {
                                    session_id: ctl.session_id,
                                    event,
                                });
                            }
                        }
                        Some(Ok(Message::Ping(payload))) => {
                            let _ = write.send(Message::Pong(payload)).await;
                        }
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                        Some(Ok(_)) => {}
                    }
                }
            }
        }
    }

    fn apply_event_to_status(&self, event: &SoloistEvent) {
        match event {
            SoloistEvent::AuthState {
                logged_in,
                is_active,
                device_name,
            } => {
                self.refresh_cached_device_id();
                self.update_status(|s| {
                    s.logged_in = *logged_in;
                    s.is_active = *is_active;
                    if !device_name.is_empty() {
                        s.device_name = device_name.clone();
                    }
                    s.error.clear();
                    s.state = if *logged_in {
                        SoloistState::Ready
                    } else {
                        SoloistState::NeedsPairing
                    };
                });
            }
            SoloistEvent::DeviceChanged {
                is_active,
                device_name,
            } => {
                self.update_status(|s| {
                    s.is_active = *is_active;
                    if !device_name.is_empty() {
                        s.device_name = device_name.clone();
                    }
                });
            }
            SoloistEvent::PlaybackState(snapshot) => {
                self.update_status(|s| {
                    s.logged_in = true;
                    s.is_active = snapshot.is_active;
                    s.state = SoloistState::Ready;
                    s.error.clear();
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_api_key_without_echoing_secret() {
        assert!(validate_api_key("").is_err());
        assert!(validate_api_key("short").is_err());
        assert!(validate_api_key("abc def ghi jkl mno pqr").is_err());
        assert_eq!(
            validate_api_key("  valid_soloist_api_key_123456  ").unwrap(),
            "valid_soloist_api_key_123456"
        );
    }

    #[test]
    fn clamps_cache_size_mb() {
        assert_eq!(clamp_cache_size_mb(0), 0);
        assert_eq!(clamp_cache_size_mb(25), 100);
        assert_eq!(clamp_cache_size_mb(1024), 1024);
    }

    #[tokio::test]
    async fn set_enabled_retries_when_enabled_in_error_or_setup_required() {
        let dir = std::env::temp_dir().join(format!(
            "spite_soloist_retry_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let mgr = SoloistManager::new_with_vault(
            SoloistConfig::new(dir.clone()),
            Arc::new(crate::install::MemoryKeyVault::default()),
        );

        if mgr.status().supported {
            // Simulate an enabled manager stuck in Error without an API key.
            mgr.update_status(|s| {
                s.enabled = true;
                s.state = SoloistState::Error;
                s.error = "simulated startup failure".to_owned();
            });
            let after = mgr.set_enabled(true).await;
            assert!(after.enabled);
            assert!(after.error.is_empty());
            assert_eq!(after.state, SoloistState::SetupRequired);

            // Re-enabling again from SetupRequired must still re-probe cleanly and never hang.
            let again = mgr.set_enabled(true).await;
            assert!(again.enabled);
            assert_eq!(again.state, SoloistState::SetupRequired);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
