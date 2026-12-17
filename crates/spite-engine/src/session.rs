//! Read-only Spotify metadata session manager + local listening history host.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use librespot_core::Session;
use librespot_core::cache::Cache;
use parking_lot::Mutex;
use tokio::runtime::Handle;
use tokio::sync::{Notify, watch};

use crate::auth::{self, AuthFailure, ConnectedSession};
use crate::history::ListeningHistory;
use crate::types::{AuthState, HistoryPage, HistoryQuery, Track};

const RECONNECT_BACKOFF_MIN: Duration = Duration::from_secs(2);
const RECONNECT_BACKOFF_MAX: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionSnapshot {
    pub ready: bool,
    pub auth_state: String,
    pub auth_url: String,
    pub username: String,
    pub is_premium: bool,
    pub error: String,
}

struct SessionInner {
    cache: Cache,
    temporary_directory: PathBuf,
    credentials_file: PathBuf,
    snapshot_tx: watch::Sender<SessionSnapshot>,
    reconnect_signal: Notify,
    active_session: Mutex<Option<Session>>,
    oauth_cancel: Mutex<Option<Arc<AtomicBool>>>,
    history: Mutex<ListeningHistory>,
    shutting_down: AtomicBool,
    reconnect_in_flight: AtomicBool,
}

/// Manages a lightweight read-only `librespot_core::Session` (for browse/search/library)
/// alongside local listening history persistence.
#[derive(Clone)]
pub struct SessionManager {
    runtime: Handle,
    inner: Arc<SessionInner>,
}

impl SessionManager {
    pub fn start(
        runtime: &Handle,
        state_directory: PathBuf,
    ) -> Result<(Self, watch::Receiver<SessionSnapshot>), String> {
        std::fs::create_dir_all(&state_directory)
            .map_err(|error| format!("could not create state directory: {error}"))?;
        let credentials_dir = state_directory.join("credentials");
        let temporary_directory = state_directory.join("tmp");
        std::fs::create_dir_all(&credentials_dir)
            .map_err(|error| format!("could not create credentials directory: {error}"))?;
        std::fs::create_dir_all(&temporary_directory)
            .map_err(|error| format!("could not create temporary directory: {error}"))?;

        let cache = Cache::new(Some(credentials_dir.clone()), None, None, None)
            .map_err(|error| format!("could not initialize credentials cache: {error}"))?;
        let credentials_file = credentials_dir.join("credentials.json");

        let history = ListeningHistory::new_deferred(state_directory);
        history.start_loading();

        let initial_state = if cache.credentials().is_some() {
            AuthState::Authenticating
        } else {
            AuthState::NeedsLogin
        };
        let initial = SessionSnapshot {
            ready: false,
            auth_state: initial_state.as_str().to_owned(),
            auth_url: String::new(),
            username: String::new(),
            is_premium: false,
            error: String::new(),
        };
        let (snapshot_tx, snapshot_rx) = watch::channel(initial);

        let inner = Arc::new(SessionInner {
            cache,
            temporary_directory,
            credentials_file,
            snapshot_tx,
            reconnect_signal: Notify::new(),
            active_session: Mutex::new(None),
            oauth_cancel: Mutex::new(None),
            history: Mutex::new(history),
            shutting_down: AtomicBool::new(false),
            reconnect_in_flight: AtomicBool::new(false),
        });

        let mgr = Self {
            runtime: runtime.clone(),
            inner,
        };
        mgr.spawn_reconnect_loop();
        Ok((mgr, snapshot_rx))
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        self.inner.snapshot_tx.borrow().clone()
    }

    /// Returns a live Spotify browse session, triggering silent credential reconnect if needed.
    pub async fn session(&self) -> Result<Session, String> {
        if let Some(session) = self.inner.active_session.lock().as_ref().cloned()
            && !session.is_invalid()
        {
            return Ok(session);
        }

        let snap = self.snapshot();
        match snap.auth_state.as_str() {
            "needs_login" => Err("Sign in to Spotify to load library and browse metadata.".to_owned()),
            _ => {
                if self.inner.cache.credentials().is_some() {
                    self.trigger_reconnect();
                }
                Err("Spotify authentication is still in progress".to_owned())
            }
        }
    }

    pub fn login(&self) {
        self.cancel_pending_oauth();

        let pending = match auth::prepare_oauth() {
            Ok(p) => p,
            Err(err) => {
                self.publish_error(AuthState::NeedsLogin, err);
                return;
            }
        };
        let listener = match auth::bind_oauth_listener() {
            Ok(l) => l,
            Err(err) => {
                self.publish_error(AuthState::NeedsLogin, err);
                return;
            }
        };

        let cancel = Arc::new(AtomicBool::new(false));
        *self.inner.oauth_cancel.lock() = Some(Arc::clone(&cancel));
        let auth_url = pending.auth_url.clone();
        self.publish(SessionSnapshot {
            ready: false,
            auth_state: AuthState::Authenticating.as_str().to_owned(),
            auth_url,
            username: String::new(),
            is_premium: false,
            error: String::new(),
        });

        let inner = Arc::clone(&self.inner);
        self.runtime.spawn(async move {
            let outcome = auth::complete_oauth(
                inner.cache.clone(),
                inner.temporary_directory.clone(),
                pending,
                listener,
                Arc::clone(&cancel),
            )
            .await;

            if cancel.load(Ordering::Acquire) || inner.shutting_down.load(Ordering::Acquire) {
                return;
            }
            match outcome {
                Ok(connected) => install_connected_session(&inner, connected),
                Err(err) => {
                    let prev_err = if err.contains("cancelled") {
                        String::new()
                    } else {
                        err
                    };
                    let _ = inner.snapshot_tx.send(SessionSnapshot {
                        ready: false,
                        auth_state: AuthState::NeedsLogin.as_str().to_owned(),
                        auth_url: String::new(),
                        username: String::new(),
                        is_premium: false,
                        error: prev_err,
                    });
                }
            }
        });
    }

    pub fn cancel_login(&self) {
        self.cancel_pending_oauth();
        self.publish(SessionSnapshot {
            ready: false,
            auth_state: AuthState::NeedsLogin.as_str().to_owned(),
            auth_url: String::new(),
            username: String::new(),
            is_premium: false,
            error: String::new(),
        });
    }

    pub fn logout(&self) {
        self.cancel_pending_oauth();
        if let Some(session) = self.inner.active_session.lock().take() {
            session.shutdown();
        }
        remove_credentials_file(&self.inner.credentials_file);
        let _ = self.inner.history.lock().finalize(false);
        self.publish(SessionSnapshot {
            ready: false,
            auth_state: AuthState::NeedsLogin.as_str().to_owned(),
            auth_url: String::new(),
            username: String::new(),
            is_premium: false,
            error: String::new(),
        });
    }

    pub fn record_play_started(&self, track: &Track) {
        if track.id.is_empty() || track.name.trim().is_empty() {
            return;
        }
        self.inner.history.lock().start_or_resume(track);
    }

    pub fn record_play_paused(&self) {
        self.inner.history.lock().pause();
    }

    pub fn record_play_finalized(&self, completed: bool) {
        let _ = self.inner.history.lock().finalize(completed);
    }

    pub fn get_history(&self, query: HistoryQuery) -> Result<HistoryPage, String> {
        let reader = self.inner.history.lock().reader();
        reader.page(&query)
    }

    pub fn clear_history(&self) -> Result<(), String> {
        self.inner.history.lock().clear()
    }

    pub fn shutdown(&self) {
        self.inner.shutting_down.store(true, Ordering::Release);
        self.cancel_pending_oauth();
        let _ = self.inner.history.lock().finalize(false);
        if let Some(session) = self.inner.active_session.lock().take() {
            session.shutdown();
        }
        self.inner.reconnect_signal.notify_waiters();
    }

    fn trigger_reconnect(&self) {
        if self.inner.reconnect_in_flight.load(Ordering::Acquire) {
            return;
        }
        if let Some(old) = self.inner.active_session.lock().take() {
            old.shutdown();
        }
        self.inner.reconnect_signal.notify_one();
    }

    fn cancel_pending_oauth(&self) {
        if let Some(cancel) = self.inner.oauth_cancel.lock().take() {
            cancel.store(true, Ordering::Release);
        }
    }

    fn publish(&self, snap: SessionSnapshot) {
        let _ = self.inner.snapshot_tx.send(snap);
    }

    fn publish_error(&self, state: AuthState, error: String) {
        self.publish(SessionSnapshot {
            ready: false,
            auth_state: state.as_str().to_owned(),
            auth_url: String::new(),
            username: String::new(),
            is_premium: false,
            error,
        });
    }

    fn spawn_reconnect_loop(&self) {
        let inner = Arc::clone(&self.inner);
        self.runtime.spawn(async move {
            let mut backoff = RECONNECT_BACKOFF_MIN;
            loop {
                if inner.shutting_down.load(Ordering::Acquire) {
                    return;
                }
                let has_live = inner
                    .active_session
                    .lock()
                    .as_ref()
                    .is_some_and(|s| !s.is_invalid());
                if !has_live && inner.cache.credentials().is_some() {
                    inner.reconnect_in_flight.store(true, Ordering::Release);
                    let prev_username = inner.snapshot_tx.borrow().username.clone();
                    let _ = inner.snapshot_tx.send(SessionSnapshot {
                        ready: false,
                        auth_state: AuthState::Authenticating.as_str().to_owned(),
                        auth_url: String::new(),
                        username: prev_username,
                        is_premium: false,
                        error: String::new(),
                    });

                    let res = auth::connect_cached(
                        inner.cache.clone(),
                        inner.temporary_directory.clone(),
                    )
                    .await;
                    inner.reconnect_in_flight.store(false, Ordering::Release);

                    if inner.shutting_down.load(Ordering::Acquire) {
                        return;
                    }
                    match res {
                        Ok(connected) => {
                            backoff = RECONNECT_BACKOFF_MIN;
                            install_connected_session(&inner, connected);
                        }
                        Err(AuthFailure::Rejected(msg)) => {
                            backoff = RECONNECT_BACKOFF_MIN;
                            remove_credentials_file(&inner.credentials_file);
                            let _ = inner.snapshot_tx.send(SessionSnapshot {
                                ready: false,
                                auth_state: AuthState::NeedsLogin.as_str().to_owned(),
                                auth_url: String::new(),
                                username: String::new(),
                                is_premium: false,
                                error: msg,
                            });
                        }
                        Err(AuthFailure::Unreachable(msg)) => {
                            log::warn!("Spotify session reconnect retrying in {:?}: {msg}", backoff);
                            let wait = backoff;
                            backoff = (backoff * 2).min(RECONNECT_BACKOFF_MAX);
                            tokio::select! {
                                _ = tokio::time::sleep(wait) => continue,
                                _ = inner.reconnect_signal.notified() => continue,
                            }
                        }
                    }
                }
                inner.reconnect_signal.notified().await;
            }
        });
    }
}

fn install_connected_session(inner: &SessionInner, connected: ConnectedSession) {
    let username = connected.session.username();
    if let Some(prev) = inner.active_session.lock().replace(connected.session) {
        prev.shutdown();
    }
    let _ = inner.snapshot_tx.send(SessionSnapshot {
        ready: true,
        auth_state: AuthState::Ready.as_str().to_owned(),
        auth_url: String::new(),
        username,
        is_premium: connected.is_premium,
        error: String::new(),
    });
}

fn remove_credentials_file(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ScratchDir(PathBuf);
    impl ScratchDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "spite_session_test_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            Self(dir)
        }
    }
    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn cold_start_without_credentials_is_needs_login_and_records_history() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let scratch = ScratchDir::new();
        let (mgr, rx) = SessionManager::start(rt.handle(), scratch.0.clone()).unwrap();
        assert_eq!(rx.borrow().auth_state, "needs_login");
        assert!(!rx.borrow().ready);

        let track = Track {
            id: "0123456789ABCDEFGHIJKL".to_owned(),
            uri: "spotify:track:0123456789ABCDEFGHIJKL".to_owned(),
            name: "Session Track".to_owned(),
            artist_names: vec!["Artist".to_owned()],
            duration_ms: 180_000,
            ..Track::default()
        };
        mgr.record_play_started(&track);
        mgr.record_play_paused();
        assert!(mgr.record_play_finalized_for_test(true));

        let page = mgr.get_history(HistoryQuery::default()).unwrap();
        assert_eq!(page.entries.len(), 1);
        assert_eq!(page.entries[0].track.name, "Session Track");
        mgr.shutdown();
    }

    impl SessionManager {
        fn record_play_finalized_for_test(&self, completed: bool) -> bool {
            self.inner.history.lock().finalize(completed)
        }
    }
}
