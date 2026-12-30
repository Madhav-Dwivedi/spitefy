use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use parking_lot::Mutex;
use rand::RngCore;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, oneshot, watch};
use url::Url;

pub const REDIRECT_URI: &str = "http://127.0.0.1:5589/callback";
const AUTH_ENDPOINT: &str = "https://accounts.spotify.com/authorize";
const TOKEN_ENDPOINT: &str = "https://accounts.spotify.com/api/token";
const USERINFO_ENDPOINT: &str = "https://api.spotify.com/v1/me";
const VAULT_SERVICE: &str = "spitefy";
const LEGACY_VAULT_SERVICE: &str = "spite-fy";
const VAULT_USER: &str = "spotify-web-api-grant";
const AUTH_TIMEOUT: Duration = Duration::from_secs(300);

pub const DEFAULT_SCOPES: &str = "user-library-read user-library-modify \
user-follow-read user-follow-modify \
user-top-read user-read-recently-played \
playlist-read-private playlist-read-collaborative \
playlist-modify-public playlist-modify-private \
user-read-playback-state user-modify-playback-state user-read-currently-playing";

/// Validates a Spotify Developer Client ID (32 ASCII hexadecimal characters).
pub fn validate_client_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.len() != 32 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(
            "Enter a valid 32-character Spotify Developer Client ID (hexadecimal).".to_owned(),
        );
    }
    Ok(trimmed.to_ascii_lowercase())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStatus {
    pub client_id: String,
    pub connected: bool,
    pub user_id: Option<String>,
    pub display_name: Option<String>,
    pub authorization_pending: bool,
    pub authorization_url: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    #[error("{0}")]
    NotAuthenticated(String),
    #[error("{0}")]
    Transient(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStart {
    pub url: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredGrant {
    client_id: String,
    user_id: String,
    display_name: Option<String>,
    access_token: String,
    refresh_token: String,
    expires_at: u64,
    scopes: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
    #[serde(default)]
    scope: String,
    token_type: String,
}

#[derive(Deserialize)]
struct TokenFailure {
    error: Option<String>,
}

#[derive(Deserialize)]
struct MeIdentity {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
}

struct PendingAuth {
    id: u64,
    auth_url: String,
    cancel: oneshot::Sender<()>,
    listener_closed: oneshot::Receiver<()>,
}

#[derive(Default)]
struct AuthSession {
    client_id: String,
    grant: Option<StoredGrant>,
    loaded: bool,
    pending: Option<PendingAuth>,
    serial: u64,
    error: Option<String>,
}

#[derive(Clone)]
enum VaultMode {
    Keyring,
    #[cfg(test)]
    Memory(Arc<Mutex<Option<String>>>),
}

impl VaultMode {
    async fn load(&self) -> Result<Option<StoredGrant>, String> {
        match self {
            Self::Keyring => {
                vault_blocking("could not read Spotify OAuth grant", || {
                    match vault()?.get_password() {
                        Ok(raw) => serde_json::from_str(&raw).map(Some).map_err(|_| {
                            "stored Spotify OAuth grant is damaged; disconnect to clear it"
                                .to_owned()
                        }),
                        Err(keyring::Error::NoEntry) => match legacy_vault()?.get_password() {
                            Ok(raw) => {
                                let grant: StoredGrant = serde_json::from_str(&raw).map_err(|_| {
                                "stored Spotify OAuth grant is damaged; disconnect to clear it"
                                    .to_owned()
                            })?;
                                let _ = vault()
                                    .and_then(|v| v.set_password(&raw).map_err(|_| String::new()));
                                Ok(Some(grant))
                            }
                            Err(keyring::Error::NoEntry) => Ok(None),
                            Err(err) => {
                                log::warn!(
                                    "failed to read legacy Spotify OAuth grant from keyring: {err}"
                                );
                                Err("could not read Spotify OAuth grant from credential store"
                                    .to_owned())
                            }
                        },
                        Err(err) => {
                            log::warn!("failed to read Spotify OAuth grant from keyring: {err}");
                            Err("could not read Spotify OAuth grant from credential store"
                                .to_owned())
                        }
                    }
                })
                .await
            }
            #[cfg(test)]
            Self::Memory(slot) => {
                let raw = slot.lock().clone();
                match raw {
                    Some(text) => serde_json::from_str(&text)
                        .map(Some)
                        .map_err(|e| format!("corrupt test grant: {e}")),
                    None => Ok(None),
                }
            }
        }
    }

    async fn save(&self, grant: &StoredGrant) -> Result<(), String> {
        let serialized = serde_json::to_string(grant)
            .map_err(|_| "could not serialize Spotify OAuth grant".to_owned())?;
        match self {
            Self::Keyring => {
                vault_blocking("could not save Spotify OAuth grant", move || {
                    vault()?.set_password(&serialized).map_err(|err| {
                        log::warn!("failed to save Spotify OAuth grant to keyring: {err}");
                        "could not save Spotify OAuth grant to credential store".to_owned()
                    })
                })
                .await
            }
            #[cfg(test)]
            Self::Memory(slot) => {
                *slot.lock() = Some(serialized);
                Ok(())
            }
        }
    }

    async fn erase(&self) -> Result<(), String> {
        match self {
            Self::Keyring => {
                vault_blocking("could not erase Spotify OAuth grant", || {
                    if let Ok(legacy) = legacy_vault() {
                        let _ = legacy.delete_credential();
                    }
                    match vault()?.delete_credential() {
                        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                        Err(err) => {
                            log::warn!("failed to erase Spotify OAuth grant from keyring: {err}");
                            Err("could not erase Spotify OAuth grant from credential store"
                                .to_owned())
                        }
                    }
                })
                .await
            }
            #[cfg(test)]
            Self::Memory(slot) => {
                *slot.lock() = None;
                Ok(())
            }
        }
    }
}

fn vault() -> Result<keyring::Entry, String> {
    vault_for(VAULT_SERVICE)
}

fn legacy_vault() -> Result<keyring::Entry, String> {
    vault_for(LEGACY_VAULT_SERVICE)
}

fn vault_for(service: &str) -> Result<keyring::Entry, String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        keyring::Entry::new(service, VAULT_USER)
            .map_err(|_| "native credential store unavailable".to_owned())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = service;
        Err("native credential store unavailable on this platform".to_owned())
    }
}

async fn vault_blocking<T: Send + 'static>(
    join_error: &'static str,
    op: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(op)
        .await
        .map_err(|_| join_error.to_owned())?
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn random_urlsafe(bytes: usize) -> String {
    let mut data = vec![0_u8; bytes];
    rand::rng().fill_bytes(&mut data);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

pub(crate) fn pkce_challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn build_status(session: &AuthSession) -> AuthStatus {
    let matching_grant = session
        .grant
        .as_ref()
        .filter(|g| g.client_id == session.client_id && !session.client_id.is_empty());
    AuthStatus {
        client_id: session.client_id.clone(),
        connected: matching_grant.is_some(),
        user_id: matching_grant.map(|g| g.user_id.clone()),
        display_name: matching_grant.and_then(|g| g.display_name.clone()),
        authorization_pending: session.pending.is_some(),
        authorization_url: session.pending.as_ref().map(|p| p.auth_url.clone()),
        error: session.error.clone(),
    }
}

/// Manages official Spotify Web API OAuth PKCE authentication, loopback callback
/// handling, OS keyring token persistence, and concurrency-safe token refresh.
pub struct SpotifyAuth {
    http: Client,
    redirect_uri: String,
    vault: VaultMode,
    session: Mutex<AuthSession>,
    op_lock: AsyncMutex<()>,
    refresh_lock: AsyncMutex<()>,
    status_tx: watch::Sender<AuthStatus>,
}

impl SpotifyAuth {
    pub fn new(initial_client_id: impl Into<String>) -> Arc<Self> {
        Self::new_with_proxy(initial_client_id, "system", "")
    }

    pub fn new_with_proxy(
        initial_client_id: impl Into<String>,
        proxy_mode: &str,
        proxy_url: &str,
    ) -> Arc<Self> {
        let client_id = validate_client_id(&initial_client_id.into()).unwrap_or_default();
        let initial_session = AuthSession {
            client_id: client_id.clone(),
            ..AuthSession::default()
        };
        let initial_status = build_status(&initial_session);
        let (status_tx, _) = watch::channel(initial_status);
        let http = crate::apply_proxy(
            Client::builder()
                .user_agent("spitefy/0.2.0")
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(20)),
            proxy_mode,
            proxy_url,
        )
        .build()
        .unwrap_or_else(|e| {
            log::error!("SpotifyAuth HTTP client build failed ({e}); failing closed");
            let mut fc = Client::builder();
            if let Ok(p) = reqwest::Proxy::all("http://127.0.0.1:0") {
                fc = fc.proxy(p);
            }
            fc.build().expect("fail-closed reqwest client")
        });
        Arc::new(Self {
            http,
            redirect_uri: REDIRECT_URI.to_owned(),
            vault: VaultMode::Keyring,
            session: Mutex::new(initial_session),
            op_lock: AsyncMutex::new(()),
            refresh_lock: AsyncMutex::new(()),
            status_tx,
        })
    }

    #[cfg(test)]
    pub(crate) fn new_in_memory(initial_client_id: &str) -> Arc<Self> {
        let client_id = validate_client_id(initial_client_id).unwrap_or_default();
        let initial_session = AuthSession {
            client_id,
            ..AuthSession::default()
        };
        let initial_status = build_status(&initial_session);
        let (status_tx, _) = watch::channel(initial_status);
        Arc::new(Self {
            http: Client::new(),
            redirect_uri: REDIRECT_URI.to_owned(),
            vault: VaultMode::Memory(Arc::new(Mutex::new(None))),
            session: Mutex::new(initial_session),
            op_lock: AsyncMutex::new(()),
            refresh_lock: AsyncMutex::new(()),
            status_tx,
        })
    }

    #[cfg(test)]
    pub(crate) fn new_in_memory_authenticated(initial_client_id: &str, token: &str) -> Arc<Self> {
        let client_id = validate_client_id(initial_client_id).unwrap_or_default();
        let grant = StoredGrant {
            client_id: client_id.clone(),
            user_id: "test_user".to_owned(),
            display_name: Some("Test User".to_owned()),
            access_token: token.to_owned(),
            refresh_token: "test_refresh".to_owned(),
            expires_at: now_secs().saturating_add(3600),
            scopes: DEFAULT_SCOPES.to_owned(),
        };
        let initial_session = AuthSession {
            client_id,
            grant: Some(grant),
            loaded: true,
            ..AuthSession::default()
        };
        let initial_status = build_status(&initial_session);
        let (status_tx, _) = watch::channel(initial_status);
        Arc::new(Self {
            http: Client::new(),
            redirect_uri: REDIRECT_URI.to_owned(),
            vault: VaultMode::Memory(Arc::new(Mutex::new(None))),
            session: Mutex::new(initial_session),
            op_lock: AsyncMutex::new(()),
            refresh_lock: AsyncMutex::new(()),
            status_tx,
        })
    }

    pub fn status(&self) -> AuthStatus {
        self.status_tx.borrow().clone()
    }

    pub fn subscribe_status(&self) -> watch::Receiver<AuthStatus> {
        self.status_tx.subscribe()
    }

    fn publish_status(&self, session: &AuthSession) -> AuthStatus {
        let next = build_status(session);
        self.status_tx.send_if_modified(|cur| {
            if *cur == next {
                false
            } else {
                *cur = next.clone();
                true
            }
        });
        next
    }

    /// Loads any persisted grant from the OS credential store once on startup.
    pub async fn restore_session(&self) -> AuthStatus {
        let _op = self.op_lock.lock().await;
        if self.session.lock().loaded {
            return self.status();
        }
        let loaded = self.vault.load().await;
        let mut session = self.session.lock();
        session.loaded = true;
        match loaded {
            Ok(Some(grant)) => {
                if session.client_id.is_empty() {
                    session.client_id = grant.client_id.clone();
                }
                if grant.client_id == session.client_id {
                    session.grant = Some(grant);
                    session.error = None;
                } else {
                    session.grant = None;
                }
            }
            Ok(None) => {
                session.grant = None;
            }
            Err(err) => {
                session.grant = None;
                session.error = Some(err);
            }
        }
        self.publish_status(&session)
    }

    /// Sets or clears the Spotify Developer Client ID, canceling any pending OAuth
    /// flow only when the ID changes or is cleared, and invalidating mismatched stored grants.
    pub async fn configure_client_id(&self, raw_client_id: &str) -> Result<AuthStatus, String> {
        let _op = self.op_lock.lock().await;
        let trimmed = raw_client_id.trim();
        let next_id = if trimmed.is_empty() {
            String::new()
        } else {
            match validate_client_id(trimmed) {
                Ok(id) => id,
                Err(msg) => {
                    let mut session = self.session.lock();
                    session.error = Some(msg.clone());
                    self.publish_status(&session);
                    return Err(msg);
                }
            }
        };

        let needs_cancel = {
            let session = self.session.lock();
            next_id.is_empty() || session.client_id != next_id
        };
        if needs_cancel {
            let pending = self.take_pending_locked();
            await_pending_close(pending).await;
        }

        let changed_or_cleared = {
            let mut session = self.session.lock();
            let changed = session.client_id != next_id;
            session.client_id = next_id.clone();
            session.error = None;
            if next_id.is_empty() || changed {
                session.grant = None;
                true
            } else {
                false
            }
        };
        if changed_or_cleared {
            let _ = self.vault.erase().await;
        }
        let session = self.session.lock();
        Ok(self.publish_status(&session))
    }

    /// Cancels an active browser OAuth flow and waits until port `5589` is
    /// completely closed so a retry can immediately re-bind.
    pub async fn cancel_authorization(&self) -> AuthStatus {
        let _op = self.op_lock.lock().await;
        let pending = self.take_pending_locked();
        await_pending_close(pending).await;
        let mut session = self.session.lock();
        session.error = None;
        self.publish_status(&session)
    }

    /// Begins a PKCE OAuth flow on `127.0.0.1:5589`, spawning the background
    /// callback listener and returning the authorization URL to open.
    pub async fn start_authorization(self: &Arc<Self>) -> Result<AuthStart, String> {
        let _op = self.op_lock.lock().await;
        let client_id = {
            let session = self.session.lock();
            validate_client_id(&session.client_id)?
        };

        let previous = self.take_pending_locked();
        await_pending_close(previous).await;

        let listener = TcpListener::bind("127.0.0.1:5589").await.map_err(|err| {
            format!(
                "could not bind OAuth callback port 127.0.0.1:5589 ({err}); close conflicting app and retry"
            )
        })?;

        let verifier = random_urlsafe(64);
        let challenge = pkce_challenge(&verifier);
        let state = random_urlsafe(24);
        let mut url =
            Url::parse(AUTH_ENDPOINT).map_err(|_| "invalid Spotify authorize URL".to_owned())?;
        url.query_pairs_mut()
            .append_pair("client_id", &client_id)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &challenge)
            .append_pair("state", &state)
            .append_pair("scope", DEFAULT_SCOPES)
            .append_pair("show_dialog", "true");
        let auth_url = url.to_string();

        let (cancel_tx, cancel_rx) = oneshot::channel();
        let (closed_tx, closed_rx) = oneshot::channel();
        let flow_id = {
            let mut session = self.session.lock();
            session.serial = session.serial.wrapping_add(1);
            let id = session.serial;
            session.pending = Some(PendingAuth {
                id,
                auth_url: auth_url.clone(),
                cancel: cancel_tx,
                listener_closed: closed_rx,
            });
            session.error = None;
            self.publish_status(&session);
            id
        };

        let auth = Arc::clone(self);
        tokio::spawn(async move {
            auth.finish_authorization_flow(
                flow_id, client_id, verifier, state, listener, cancel_rx, closed_tx,
            )
            .await;
        });

        Ok(AuthStart { url: auth_url })
    }

    pub async fn disconnect(&self) -> Result<AuthStatus, String> {
        let _op = self.op_lock.lock().await;
        let pending = self.take_pending_locked();
        await_pending_close(pending).await;

        let erase_result = self.vault.erase().await;
        let mut session = self.session.lock();
        session.grant = None;
        session.loaded = true;
        session.error = erase_result.as_ref().err().cloned();
        let status = self.publish_status(&session);
        erase_result?;
        Ok(status)
    }

    /// Returns a valid bearer access token, refreshing transparently when within
    /// 60 seconds of expiry or when `failed_token` matches the active cached token
    /// (e.g. after 401), coalescing concurrent refreshes across tasks.
    pub async fn access_token_for_retry(
        &self,
        failed_token: Option<&str>,
    ) -> Result<String, TokenError> {
        if !self.session.lock().loaded {
            let _ = self.restore_session().await;
        }
        {
            let session = self.session.lock();
            let Some(grant) = session.grant.as_ref() else {
                return Err(TokenError::NotAuthenticated(
                    "Spotify Web API is not signed in.".to_owned(),
                ));
            };
            let matches_failed = failed_token.is_some_and(|ft| ft == grant.access_token);
            if !matches_failed && now_secs().saturating_add(60) < grant.expires_at {
                return Ok(grant.access_token.clone());
            }
        }

        let _refresh_guard = self.refresh_lock.lock().await;
        let (client_id, existing_grant) = {
            let session = self.session.lock();
            let Some(grant) = session.grant.clone() else {
                return Err(TokenError::NotAuthenticated(
                    "Spotify Web API is not signed in.".to_owned(),
                ));
            };
            let matches_failed = failed_token.is_some_and(|ft| ft == grant.access_token);
            if !matches_failed && now_secs().saturating_add(60) < grant.expires_at {
                return Ok(grant.access_token);
            }
            (grant.client_id.clone(), grant)
        };

        let mut matched_error: Option<String> = None;
        match self.refresh_grant(&client_id, &existing_grant).await {
            Ok(updated) => {
                // Hold op_lock across checking session state + vault.save so concurrent
                // disconnect()/configure_client_id()/start_authorization() cannot race
                // and have its keyring state overwritten by a stale refresh.
                let _op = self.op_lock.lock().await;
                let still_current = {
                    let session = self.session.lock();
                    session.client_id == client_id
                        && session
                            .grant
                            .as_ref()
                            .is_some_and(|g| g.refresh_token == existing_grant.refresh_token)
                };
                if !still_current {
                    return Err(TokenError::NotAuthenticated(
                        "Spotify session changed during token refresh.".to_owned(),
                    ));
                }
                if let Err(err) = self.vault.save(&updated).await {
                    log::warn!("failed to persist refreshed Spotify token: {err}");
                }
                let token = updated.access_token.clone();
                let mut session = self.session.lock();
                session.grant = Some(updated);
                session.error = None;
                self.publish_status(&session);
                Ok(token)
            }
            Err(err) => {
                if err.invalid_grant {
                    let _op = self.op_lock.lock().await;
                    let still_current = {
                        let mut session = self.session.lock();
                        let matches = session.client_id == client_id
                            && session
                                .grant
                                .as_ref()
                                .is_some_and(|g| g.refresh_token == existing_grant.refresh_token);
                        if matches {
                            session.grant = None;
                            session.error = Some(err.message.clone());
                            self.publish_status(&session);
                            matched_error = Some(err.message.clone());
                        }
                        matches
                    };
                    if still_current {
                        let _ = self.vault.erase().await;
                    }
                    let _ = matched_error;
                    Err(TokenError::NotAuthenticated(err.message))
                } else {
                    Err(TokenError::Transient(err.message))
                }
            }
        }
    }

    /// Returns a valid bearer access token, refreshing transparently when within
    /// 60 seconds of expiry or when `force_refresh` is requested (e.g. after 401).
    pub async fn access_token(&self, force_refresh: bool) -> Result<String, String> {
        let failed = if force_refresh {
            self.session
                .lock()
                .grant
                .as_ref()
                .map(|g| g.access_token.clone())
        } else {
            None
        };
        self.access_token_for_retry(failed.as_deref())
            .await
            .map_err(|e| e.to_string())
    }

    fn take_pending_locked(&self) -> Option<PendingAuth> {
        let mut session = self.session.lock();
        let pending = session.pending.take();
        if pending.is_some() {
            self.publish_status(&session);
        }
        pending
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_authorization_flow(
        &self,
        flow_id: u64,
        client_id: String,
        verifier: String,
        expected_state: String,
        listener: TcpListener,
        cancel_rx: oneshot::Receiver<()>,
        closed_tx: oneshot::Sender<()>,
    ) {
        let outcome = await_callback(listener, &expected_state, cancel_rx).await;
        let _ = closed_tx.send(());

        let code = match outcome {
            Ok(code) => code,
            Err(CallbackError::Cancelled) => return,
            Err(CallbackError::Failed(msg)) => {
                self.fail_pending_flow(flow_id, msg);
                return;
            }
        };

        let exchanged = self.exchange_code(&client_id, &verifier, &code).await;
        match exchanged {
            Ok(grant) => {
                // Serialize vault.save with disconnect()/configure_client_id()/start_authorization()
                // and verify this flow is still active before writing to the OS keyring.
                let _op = self.op_lock.lock().await;
                let still_pending = {
                    let session = self.session.lock();
                    session.pending.as_ref().is_some_and(|p| p.id == flow_id)
                };
                if !still_pending {
                    return;
                }
                if let Err(err) = self.vault.save(&grant).await {
                    self.fail_pending_flow(flow_id, err);
                    return;
                }
                let mut session = self.session.lock();
                if session.pending.as_ref().is_some_and(|p| p.id == flow_id) {
                    session.pending = None;
                    session.loaded = true;
                    session.grant = Some(grant);
                    session.error = None;
                    self.publish_status(&session);
                }
            }
            Err(err) => {
                self.fail_pending_flow(flow_id, err);
            }
        }
    }

    fn fail_pending_flow(&self, flow_id: u64, message: String) {
        let mut session = self.session.lock();
        if session.pending.as_ref().is_some_and(|p| p.id == flow_id) {
            session.pending = None;
            session.error = Some(message);
            self.publish_status(&session);
        }
    }

    async fn exchange_code(
        &self,
        client_id: &str,
        verifier: &str,
        code: &str,
    ) -> Result<StoredGrant, String> {
        let response = self
            .http
            .post(TOKEN_ENDPOINT)
            .form(&[
                ("client_id", client_id),
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", self.redirect_uri.as_str()),
                ("code_verifier", verifier),
            ])
            .send()
            .await
            .map_err(|e| format!("could not reach Spotify token endpoint: {e}"))?;
        let token = parse_token_response(response)
            .await
            .map_err(|e| e.message)?;
        let refresh_token = token
            .refresh_token
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Spotify did not return a refresh token".to_owned())?;
        let identity = self.fetch_identity(&token.access_token).await?;
        Ok(StoredGrant {
            client_id: client_id.to_owned(),
            user_id: identity.id,
            display_name: identity.display_name,
            access_token: token.access_token,
            refresh_token,
            expires_at: now_secs().saturating_add(token.expires_in),
            scopes: if token.scope.is_empty() {
                DEFAULT_SCOPES.to_owned()
            } else {
                token.scope
            },
        })
    }

    async fn refresh_grant(
        &self,
        client_id: &str,
        grant: &StoredGrant,
    ) -> Result<StoredGrant, RefreshError> {
        let response = self
            .http
            .post(TOKEN_ENDPOINT)
            .form(&[
                ("client_id", client_id),
                ("grant_type", "refresh_token"),
                ("refresh_token", grant.refresh_token.as_str()),
            ])
            .send()
            .await
            .map_err(|e| RefreshError {
                invalid_grant: false,
                message: format!("could not reach Spotify token endpoint: {e}"),
            })?;
        let token = parse_token_response(response).await?;
        Ok(StoredGrant {
            client_id: client_id.to_owned(),
            user_id: grant.user_id.clone(),
            display_name: grant.display_name.clone(),
            access_token: token.access_token,
            refresh_token: token
                .refresh_token
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| grant.refresh_token.clone()),
            expires_at: now_secs().saturating_add(token.expires_in),
            scopes: if token.scope.is_empty() {
                grant.scopes.clone()
            } else {
                token.scope
            },
        })
    }

    async fn fetch_identity(&self, access_token: &str) -> Result<MeIdentity, String> {
        let resp = self
            .http
            .get(USERINFO_ENDPOINT)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(|e| format!("could not fetch Spotify user profile: {e}"))?;
        if resp.status() == reqwest::StatusCode::FORBIDDEN {
            return Err(
                "Spotify profile request returned 403 Forbidden. Make sure this Spotify account is on your app's Dashboard User Management allowlist (Personal tier allows owner + up to 5 users) and that the app owner has Spotify Premium."
                    .to_owned(),
            );
        }
        if !resp.status().is_success() {
            return Err(format!(
                "Spotify profile request failed with HTTP {}",
                resp.status().as_u16()
            ));
        }
        resp.json::<MeIdentity>()
            .await
            .map_err(|e| format!("could not parse Spotify user profile: {e}"))
    }
}

struct RefreshError {
    invalid_grant: bool,
    message: String,
}

async fn parse_token_response(response: reqwest::Response) -> Result<TokenResponse, RefreshError> {
    let status = response.status();
    if status.is_success() {
        let token: TokenResponse = response.json().await.map_err(|e| RefreshError {
            invalid_grant: false,
            message: format!("unexpected Spotify token response: {e}"),
        })?;
        if !token.token_type.eq_ignore_ascii_case("Bearer") || token.access_token.is_empty() {
            return Err(RefreshError {
                invalid_grant: false,
                message: "Spotify returned an unsupported token type".to_owned(),
            });
        }
        return Ok(token);
    }
    let body = response.text().await.unwrap_or_default();
    let error_code = serde_json::from_str::<TokenFailure>(&body)
        .ok()
        .and_then(|f| f.error)
        .unwrap_or_default();
    let invalid_grant = error_code == "invalid_grant";
    let message = if invalid_grant {
        "Spotify authorization expired or was revoked. Please sign in again.".to_owned()
    } else if !error_code.is_empty() {
        format!("Spotify token request failed: {error_code}")
    } else {
        format!("Spotify token request failed (HTTP {})", status.as_u16())
    };
    Err(RefreshError {
        invalid_grant,
        message,
    })
}

async fn await_pending_close(pending: Option<PendingAuth>) {
    if let Some(pending) = pending {
        let _ = pending.cancel.send(());
        let _ = pending.listener_closed.await;
    }
}

enum CallbackError {
    Cancelled,
    Failed(String),
}

async fn await_callback(
    listener: TcpListener,
    expected_state: &str,
    mut cancel_rx: oneshot::Receiver<()>,
) -> Result<String, CallbackError> {
    let deadline = tokio::time::sleep(AUTH_TIMEOUT);
    tokio::pin!(deadline);
    let (tx, mut rx) = tokio::sync::mpsc::channel::<CallbackOutcome>(8);
    loop {
        tokio::select! {
            biased;
            _ = &mut cancel_rx => {
                drop(listener);
                return Err(CallbackError::Cancelled);
            }
            _ = &mut deadline => {
                drop(listener);
                return Err(CallbackError::Failed("Spotify sign-in timed out after 5 minutes.".to_owned()));
            }
            outcome = rx.recv() => {
                match outcome {
                    Some(CallbackOutcome::Code(code)) => {
                        drop(listener);
                        return Ok(code);
                    }
                    Some(CallbackOutcome::Rejected(msg)) => {
                        drop(listener);
                        return Err(CallbackError::Failed(msg));
                    }
                    Some(CallbackOutcome::Ignore) | Some(CallbackOutcome::StaleState(_)) | None => {}
                }
            }
            accepted = listener.accept() => {
                let Ok((mut stream, _)) = accepted else {
                    return Err(CallbackError::Failed("OAuth callback listener closed unexpectedly.".to_owned()));
                };
                let expected = expected_state.to_owned();
                let tx = tx.clone();
                tokio::spawn(async move {
                    let outcome = read_callback_request(&mut stream, &expected).await;
                    match &outcome {
                        CallbackOutcome::StaleState(msg) => {
                            let _ = write_callback_html(&mut stream, false, msg).await;
                        }
                        CallbackOutcome::Code(_) => {
                            let _ = write_callback_html(&mut stream, true, "Signed in to spitefy. You can close this tab.").await;
                        }
                        CallbackOutcome::Rejected(msg) => {
                            let _ = write_callback_html(&mut stream, false, msg).await;
                        }
                        CallbackOutcome::Ignore => {}
                    }
                    let _ = tx.send(outcome).await;
                });
            }
        }
    }
}

enum CallbackOutcome {
    Ignore,
    StaleState(String),
    Code(String),
    Rejected(String),
}

async fn read_callback_request(stream: &mut TcpStream, expected_state: &str) -> CallbackOutcome {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 1024];
    let read_res = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match stream.read(&mut chunk).await {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.windows(2).any(|w| w == b"\r\n") || buf.len() >= 8192 {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    })
    .await;
    if (read_res.is_err() && buf.is_empty()) || buf.is_empty() {
        return CallbackOutcome::Ignore;
    }
    let req = String::from_utf8_lossy(&buf[..buf.len().min(8192)]);
    let first_line = req.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let Some(method) = parts.next() else {
        return CallbackOutcome::Ignore;
    };
    if !method.eq_ignore_ascii_case("GET") {
        let _ = stream
            .write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return CallbackOutcome::Ignore;
    }
    let Some(target) = parts.next() else {
        return CallbackOutcome::Ignore;
    };
    if target.starts_with("/favicon.ico") {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return CallbackOutcome::Ignore;
    }
    let Ok(url) = Url::parse(&format!("http://127.0.0.1:5589{target}")) else {
        let _ = stream
            .write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await;
        return CallbackOutcome::Ignore;
    };
    if url.path() != "/callback" {
        return CallbackOutcome::Ignore;
    }
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            _ => {}
        }
    }
    if state.as_deref() != Some(expected_state) {
        return CallbackOutcome::StaleState(
            "Stale or mismatched OAuth state. Complete sign-in in the newest browser tab."
                .to_owned(),
        );
    }
    if let Some(err) = error {
        return CallbackOutcome::Rejected(format!("Spotify authorization declined: {err}"));
    }
    match code {
        Some(c) if !c.is_empty() => CallbackOutcome::Code(c),
        _ => CallbackOutcome::Rejected("Spotify did not return an authorization code.".to_owned()),
    }
}

async fn write_callback_html(
    stream: &mut TcpStream,
    ok: bool,
    message: &str,
) -> std::io::Result<()> {
    let status = if ok { "200 OK" } else { "400 Bad Request" };
    let title = if ok {
        "spitefy Signed In"
    } else {
        "spitefy Sign-In Failed"
    };
    let safe_msg = message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>body{{font-family:system-ui,sans-serif;background:#111;color:#eee;\
         display:flex;align-items:center;justify-content:center;height:100vh;margin:0;}}\
         .card{{background:#1c1c1e;padding:28px 34px;border-radius:14px;max-width:420px;\
         text-align:center;box-shadow:0 12px 32px rgba(0,0,0,.45);}}</style></head>\
         <body><div class=\"card\"><h2>{title}</h2><p>{safe_msg}</p></div></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_32_hex_client_id() {
        assert!(validate_client_id("").is_err());
        assert!(validate_client_id("too_short").is_err());
        assert!(validate_client_id("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz").is_err());
        assert_eq!(
            validate_client_id("  0123456789ABCDEF0123456789abcdef ").unwrap(),
            "0123456789abcdef0123456789abcdef"
        );
    }

    #[test]
    fn pkce_challenge_matches_rfc7636_vector() {
        // RFC 7636 Appendix B test vector
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            pkce_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    static PORT_5589_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test]
    async fn start_and_cancel_releases_callback_port_immediately() {
        let _guard = PORT_5589_TEST_LOCK.lock().await;
        let auth = SpotifyAuth::new_in_memory("0123456789abcdef0123456789abcdef");
        let started = auth.start_authorization().await.unwrap();
        assert!(started.url.contains("code_challenge_method=S256"));
        assert!(auth.status().authorization_pending);

        let after_cancel = auth.cancel_authorization().await;
        assert!(!after_cancel.authorization_pending);

        // Immediately binding the same callback port must succeed with zero delay.
        let probe = TcpListener::bind("127.0.0.1:5589").await;
        assert!(
            probe.is_ok(),
            "callback port 5589 was still occupied after cancel"
        );
    }

    #[tokio::test]
    async fn configure_client_id_sets_error_on_invalid_and_preserves_pending_when_unchanged() {
        let _guard = PORT_5589_TEST_LOCK.lock().await;
        let valid_id = "0123456789abcdef0123456789abcdef";
        let auth = SpotifyAuth::new_in_memory(valid_id);

        let err = auth.configure_client_id("not-a-valid-id").await;
        assert!(err.is_err());
        assert!(auth.status().error.is_some());

        let _started = auth.start_authorization().await.unwrap();
        assert!(auth.status().authorization_pending);
        assert!(auth.status().error.is_none());

        // Re-configuring with the exact same valid ID must NOT cancel the pending listener.
        let same = auth.configure_client_id(valid_id).await.unwrap();
        assert!(same.authorization_pending);
        assert!(TcpListener::bind("127.0.0.1:5589").await.is_err());

        // Cancel cleanly releases port 5589.
        let after_cancel = auth.cancel_authorization().await;
        assert!(!after_cancel.authorization_pending);
        assert!(TcpListener::bind("127.0.0.1:5589").await.is_ok());
    }
}
