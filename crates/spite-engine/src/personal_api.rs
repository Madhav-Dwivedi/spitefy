//! Optional user-owned Spotify Web API grant. Playback credentials never enter this module.
//! Tokens, including rotated refresh tokens, live only in native OS credential storage.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use parking_lot::Mutex;
use rand::RngCore;
use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, oneshot, watch};
use url::Url;

const REDIRECT: &str = "http://127.0.0.1:5589/personal-api/callback";
const CLIENT_CONFIG_FILE: &str = "personal_api_client.json";
const VAULT_SERVICE: &str = "SpiteFy.PersonalApi";
const VAULT_USER: &str = "spotify-developer-grant";
const LIBRARY_SCOPES: &str = "user-library-read user-library-modify user-follow-read user-follow-modify";
const DEVICE_SCOPES: &str = "user-read-playback-state user-modify-playback-state";
const AUTH_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Default, Serialize, Deserialize)]
struct ClientConfig {
    client_id: String,
    #[serde(default)]
    account_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Grant {
    client_id: String,
    account_id: String,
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
struct Identity {
    id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Device {
    pub id: Option<String>,
    pub is_active: bool,
    pub is_private_session: bool,
    pub is_restricted: bool,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub volume_percent: Option<u8>,
    pub supports_volume: bool,
}

#[derive(Deserialize)]
struct Devices {
    devices: Vec<Device>,
}

#[derive(Deserialize)]
pub struct PlayerState {
    pub device: Device,
    pub is_playing: bool,
    pub progress_ms: Option<u32>,
    pub item: Option<serde_json::Value>,
    pub shuffle_state: bool,
    pub repeat_state: String,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Status {
    pub client_id: String,
    pub connected: bool,
    pub account_id: Option<String>,
    pub devices_authorized: bool,
    pub authorization_pending: bool,
    pub authorization_url: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Authorization {
    pub url: String,
}

struct Pending {
    id: u64,
    account_id: String,
    auth_url: String,
    cancel: oneshot::Sender<()>,
    listener_closed: oneshot::Receiver<()>,
}

#[derive(Default)]
struct Session {
    grant: Option<Grant>,
    loaded: bool,
    pending: Option<Pending>,
    serial: u64,
    error: Option<String>,
}

/// Tauri-free manager for a user's own Spotify Developer Client ID OAuth PKCE grant.
pub struct PersonalApi {
    http: Client,
    state_dir: PathBuf,
    operation: AsyncMutex<()>,
    session: Mutex<Session>,
    active_username: Mutex<Option<String>>,
    status_tx: watch::Sender<Status>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn config_path(state_dir: &Path) -> PathBuf {
    state_dir.join(CLIENT_CONFIG_FILE)
}

fn load_client_config(state_dir: &Path) -> ClientConfig {
    std::fs::read_to_string(config_path(state_dir))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_client_config(state_dir: &Path, config: &ClientConfig) -> Result<(), String> {
    std::fs::create_dir_all(state_dir)
        .map_err(|e| format!("could not create personal API state directory: {e}"))?;
    let json = serde_json::to_string_pretty(config)
        .map_err(|e| format!("could not serialize personal API settings: {e}"))?;
    std::fs::write(config_path(state_dir), json)
        .map_err(|e| format!("could not save personal API settings: {e}"))
}

fn vault() -> Result<keyring::Entry, String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        keyring::Entry::new(VAULT_SERVICE, VAULT_USER)
            .map_err(|_| "native credential store unavailable".to_owned())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err("native credential store unavailable on this platform".to_owned())
    }
}

fn load_grant() -> Result<Option<Grant>, String> {
    match vault()?.get_password() {
        Ok(serialized) => serde_json::from_str(&serialized).map(Some).map_err(|err| {
            log::warn!("stored personal API grant deserialization failed: {err}");
            "stored Spotify grant is damaged; disconnect to clear it".to_owned()
        }),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => {
            log::warn!("failed to read personal API grant from credential store: {err}");
            Err("could not read the protected Spotify grant".to_owned())
        }
    }
}

fn save_grant(grant: &Grant) -> Result<(), String> {
    let serialized = serde_json::to_string(grant)
        .map_err(|_| "could not serialize the Spotify grant".to_owned())?;
    vault()?.set_password(&serialized).map_err(|err| {
        log::warn!("failed to save personal API grant to credential store: {err}");
        "could not save the protected Spotify grant".to_owned()
    })
}

fn erase_grant() -> Result<(), String> {
    match vault()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => {
            log::warn!("failed to erase personal API grant from credential store: {err}");
            Err("could not erase the protected Spotify grant".to_owned())
        }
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

async fn load_grant_async() -> Result<Option<Grant>, String> {
    vault_blocking("could not read the protected Spotify grant", load_grant).await
}

async fn save_grant_async(grant: Grant) -> Result<(), String> {
    vault_blocking("could not save the protected Spotify grant", move || save_grant(&grant)).await
}

async fn erase_grant_async() -> Result<(), String> {
    vault_blocking("could not erase the protected Spotify grant", erase_grant).await
}

fn scopes_contain(scopes: &str, wanted: &str) -> bool {
    wanted
        .split_ascii_whitespace()
        .all(|scope| scopes.split_ascii_whitespace().any(|held| held == scope))
}

fn build_status(session: &Session, client_id: &str, active_account: Option<&str>) -> Status {
    let grant = session.grant.as_ref().filter(|grant| {
        grant.client_id == client_id
            && active_account == Some(grant.account_id.as_str())
            && scopes_contain(&grant.scopes, LIBRARY_SCOPES)
    });
    Status {
        client_id: client_id.to_owned(),
        connected: grant.is_some(),
        account_id: grant.map(|grant| grant.account_id.clone()),
        devices_authorized: grant.is_some_and(|grant| scopes_contain(&grant.scopes, DEVICE_SCOPES)),
        authorization_pending: session.pending.is_some(),
        authorization_url: session.pending.as_ref().map(|p| p.auth_url.clone()),
        error: session.error.clone(),
    }
}

fn random_urlsafe(bytes: usize) -> String {
    let mut data = vec![0_u8; bytes];
    rand::rng().fill_bytes(&mut data);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

fn refreshed_grant(grant: Grant, token: TokenResponse) -> Grant {
    Grant {
        access_token: token.access_token,
        refresh_token: token.refresh_token.unwrap_or(grant.refresh_token),
        expires_at: now().saturating_add(token.expires_in),
        scopes: if token.scope.is_empty() {
            grant.scopes
        } else {
            token.scope
        },
        ..grant
    }
}

fn valid_client_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn validate_uris(uris: &[String]) -> Result<(), String> {
    if uris.is_empty() || uris.len() > 40 {
        return Err("provide between 1 and 40 Spotify URIs".to_owned());
    }
    for uri in uris {
        let mut parts = uri.split(':');
        let kind = parts.next();
        let category = parts.next();
        let id = parts.next();
        if kind != Some("spotify")
            || !matches!(
                category,
                Some(
                    "track"
                        | "album"
                        | "episode"
                        | "show"
                        | "audiobook"
                        | "artist"
                        | "user"
                        | "playlist"
                )
            )
            || !id.is_some_and(|id| {
                !id.is_empty()
                    && id.len() <= 128
                    && id.bytes().all(|c| {
                        c.is_ascii_alphanumeric()
                            || c == b'_'
                            || c == b'-'
                            || category == Some("user") && (c == b'.' || c == b'@')
                    })
            })
            || parts.next().is_some()
        {
            return Err("invalid Spotify URI".to_owned());
        }
    }
    Ok(())
}

const RATE_LIMITED: &str = "Spotify rate limited this operation; try again later";
const UNAVAILABLE: &str = "Spotify is temporarily unavailable; try again later";
pub const UNREACHABLE: &str = "Spotify Web API is unreachable";

pub fn spotify_error(status: StatusCode) -> String {
    match status.as_u16() {
        401 => "Spotify authorization expired; reconnect the developer app".to_owned(),
        403 => {
            "Spotify denied this operation (permission, subscription, or Developer Mode restriction)"
                .to_owned()
        }
        429 => RATE_LIMITED.to_owned(),
        500..=599 => UNAVAILABLE.to_owned(),
        code => format!("Spotify request failed (HTTP {code})"),
    }
}

pub fn is_transient(error: &str) -> bool {
    matches!(error, RATE_LIMITED | UNAVAILABLE | UNREACHABLE)
}

pub async fn read_player_response(
    response: reqwest::Response,
    method: &Method,
) -> Result<Option<serde_json::Value>, String> {
    if response.status() == StatusCode::NO_CONTENT {
        return Ok(None);
    }
    let bytes = response.bytes().await.map_err(|_| UNREACHABLE.to_owned())?;
    if method != Method::GET || bytes.is_empty() {
        return Ok(None);
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| "Spotify returned an invalid player response".to_owned())
}

pub fn api_request(
    http: &Client,
    token: &str,
    method: Method,
    url: Url,
    body: Option<serde_json::Value>,
) -> reqwest::RequestBuilder {
    let needs_length = method == Method::PUT || method == Method::POST;
    let mut request = http.request(method, url).bearer_auth(token);
    if let Some(body) = body {
        request = request.json(&body);
    } else if needs_length {
        request = request.header(reqwest::header::CONTENT_LENGTH, 0);
    }
    request
}

pub fn player_path(
    device_id: &str,
    endpoint: &str,
    query: &[(&str, String)],
) -> Result<String, String> {
    if device_id.is_empty() || device_id.len() > 256 || device_id.chars().any(char::is_control) {
        return Err("invalid Spotify device ID".to_owned());
    }
    let mut url = Url::parse("https://api.spotify.com/v1/me/player/")
        .expect("static player URL")
        .join(endpoint)
        .expect("internal player endpoint");
    url.query_pairs_mut().append_pair("device_id", device_id);
    for (key, value) in query {
        url.query_pairs_mut().append_pair(key, value);
    }
    Ok(format!("me/player/{}?{}", endpoint, url.query().unwrap_or_default()))
}

async fn request_token(
    http: &Client,
    endpoint: &str,
    params: &[(&str, &str)],
) -> Result<TokenResponse, String> {
    let response = http
        .post(endpoint)
        .form(params)
        .send()
        .await
        .map_err(|_| UNREACHABLE.to_owned())?;
    let status = response.status();
    if !status.is_success() && status != StatusCode::BAD_REQUEST {
        return Err(spotify_error(status));
    }
    let bytes = response.bytes().await.map_err(|_| UNREACHABLE.to_owned())?;
    if status == StatusCode::BAD_REQUEST {
        let failure = serde_json::from_slice::<TokenFailure>(&bytes).ok();
        return Err(
            if failure.and_then(|f| f.error).as_deref() == Some("invalid_grant") {
                "Spotify authorization expired; reconnect the developer app"
            } else {
                "Spotify rejected the developer authorization request"
            }
            .to_owned(),
        );
    }
    let token: TokenResponse = serde_json::from_slice(&bytes)
        .map_err(|_| "Spotify returned an invalid token response".to_owned())?;
    if !token.token_type.eq_ignore_ascii_case("Bearer")
        || token.access_token.is_empty()
        || token.expires_in == 0
        || token.refresh_token.as_deref() == Some("")
    {
        return Err("Spotify returned an invalid token response".to_owned());
    }
    Ok(token)
}

impl PersonalApi {
    pub fn new(state_dir: PathBuf) -> Result<Arc<Self>, String> {
        let http = Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| "could not create Spotify HTTP client".to_owned())?;
        let initial_cfg = load_client_config(&state_dir);
        let initial_status = Status {
            client_id: initial_cfg.client_id,
            ..Status::default()
        };
        let (status_tx, _) = watch::channel(initial_status);
        Ok(Arc::new(Self {
            http,
            state_dir,
            operation: AsyncMutex::new(()),
            session: Mutex::new(Session::default()),
            active_username: Mutex::new(None),
            status_tx,
        }))
    }

    pub fn subscribe(&self) -> watch::Receiver<Status> {
        self.status_tx.subscribe()
    }

    pub fn set_active_account(&self, username: Option<String>) {
        let cleaned = username.filter(|u| !u.is_empty());
        *self.active_username.lock() = cleaned;
        self.emit_current();
    }

    fn current_username(&self) -> Result<String, String> {
        self.active_username
            .lock()
            .clone()
            .ok_or_else(|| "sign in to playback before using the personal API".to_owned())
    }

    fn check_account(&self, grant: &Grant) -> Result<(), String> {
        if self.current_username()? != grant.account_id {
            return Err(
                "Spotify developer grant belongs to a different playback account; reconnect"
                    .to_owned(),
            );
        }
        Ok(())
    }

    fn current_status(&self, session: &Session, client_id: &str) -> Status {
        let active = self.active_username.lock().clone();
        build_status(session, client_id, active.as_deref())
    }

    fn emit_current(&self) {
        let cfg = load_client_config(&self.state_dir);
        let session = self.session.lock();
        let next = self.current_status(&session, &cfg.client_id);
        let _ = self.status_tx.send(next);
    }

    async fn ensure_loaded(&self) -> Result<(), String> {
        if self.session.lock().loaded {
            return Ok(());
        }
        let grant = load_grant_async().await?;
        let mut session = self.session.lock();
        if !session.loaded {
            session.grant = grant;
            session.loaded = true;
        }
        Ok(())
    }

    pub async fn status(&self) -> Result<Status, String> {
        let _operation = self.operation.lock().await;
        self.ensure_loaded().await?;
        let cfg = load_client_config(&self.state_dir);
        let status = self.current_status(&self.session.lock(), &cfg.client_id);
        let _ = self.status_tx.send(status.clone());
        Ok(status)
    }

    fn take_pending_cancel(&self, clear_error: bool) -> Option<oneshot::Receiver<()>> {
        let mut session = self.session.lock();
        let rx = session.pending.take().map(|pending| {
            let _ = pending.cancel.send(());
            pending.listener_closed
        });
        if rx.is_some() {
            session.serial = session.serial.wrapping_add(1);
        }
        if clear_error {
            session.error = None;
        }
        rx
    }

    async fn cancel_pending_locked(&self, clear_error: bool) {
        if let Some(rx) = self.take_pending_cancel(clear_error) {
            let _ = tokio::time::timeout(Duration::from_millis(500), rx).await;
        }
    }

    async fn disconnect_locked(&self) -> Result<Status, String> {
        self.cancel_pending_locked(true).await;
        erase_grant_async().await?;
        let cfg = load_client_config(&self.state_dir);
        let status = {
            let mut session = self.session.lock();
            session.grant = None;
            session.loaded = true;
            session.serial = session.serial.wrapping_add(1);
            session.error = None;
            self.current_status(&session, &cfg.client_id)
        };
        let _ = self.status_tx.send(status.clone());
        Ok(status)
    }

    pub async fn disconnect(&self) -> Result<Status, String> {
        let _operation = self.operation.lock().await;
        self.disconnect_locked().await
    }

    pub async fn cancel_authorization(&self) -> Status {
        let _operation = self.operation.lock().await;
        self.cancel_pending_locked(true).await;
        let cfg = load_client_config(&self.state_dir);
        let status = self.current_status(&self.session.lock(), &cfg.client_id);
        let _ = self.status_tx.send(status.clone());
        status
    }

    pub async fn configure(&self, client_id: String) -> Result<Status, String> {
        let client_id = client_id.trim().to_owned();
        if !client_id.is_empty() && !valid_client_id(&client_id) {
            let err = "Spotify Client ID must be 32 hexadecimal characters".to_owned();
            {
                let mut session = self.session.lock();
                session.error = Some(err.clone());
            }
            self.emit_current();
            return Err(err);
        }
        let _operation = self.operation.lock().await;
        self.cancel_pending_locked(true).await;
        let mut cfg = load_client_config(&self.state_dir);
        if cfg.client_id != client_id {
            cfg.client_id = client_id;
            cfg.account_id = None;
            save_client_config(&self.state_dir, &cfg)?;
            {
                let mut session = self.session.lock();
                session.grant = None;
                session.loaded = true;
                session.error = None;
            }
            if let Err(err) = erase_grant_async().await {
                log::warn!("could not erase previous personal API grant: {err}");
            }
        }
        let status = self.current_status(&self.session.lock(), &cfg.client_id);
        let _ = self.status_tx.send(status.clone());
        Ok(status)
    }

    pub async fn authorize(self: &Arc<Self>, enable_devices: bool) -> Result<Authorization, String> {
        let _operation = self.operation.lock().await;
        let cfg = load_client_config(&self.state_dir);
        if !valid_client_id(&cfg.client_id) {
            return Err("configure your own Spotify developer Client ID first".to_owned());
        }
        let playback_account = self.current_username()?;
        if self.session.lock().pending.is_some() {
            return Err("Spotify authorization is already in progress".to_owned());
        }
        let listener = TcpListener::bind("127.0.0.1:5589")
            .await
            .map_err(|_| "personal API callback port 5589 is unavailable".to_owned())?;
        let verifier = random_urlsafe(32);
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(verifier.as_bytes()));
        let state = random_urlsafe(32);
        let mut url =
            Url::parse("https://accounts.spotify.com/authorize").expect("static authorization URL");
        let scopes = if enable_devices {
            format!("{LIBRARY_SCOPES} {DEVICE_SCOPES}")
        } else {
            LIBRARY_SCOPES.to_owned()
        };
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &cfg.client_id)
            .append_pair("redirect_uri", REDIRECT)
            .append_pair("scope", &scopes)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &challenge)
            .append_pair("state", &state);
        let auth_url: String = url.into();
        let (cancel, receiver) = oneshot::channel();
        let (closed_tx, listener_closed) = oneshot::channel();
        let id = {
            let mut session = self.session.lock();
            session.serial = session.serial.wrapping_add(1);
            let id = session.serial;
            session.pending = Some(Pending {
                id,
                account_id: playback_account.clone(),
                auth_url: auth_url.clone(),
                cancel,
                listener_closed,
            });
            session.error = None;
            let status = self.current_status(&session, &cfg.client_id);
            let _ = self.status_tx.send(status);
            id
        };
        let api = Arc::clone(self);
        let client_id = cfg.client_id.clone();
        tokio::spawn(async move {
            let outcome: Option<Result<String, String>> = {
                let listener = listener;
                tokio::select! {
                    result = await_callback(listener, &state) => Some(result.and_then(|r| r)),
                    _ = receiver => None,
                    _ = tokio::time::sleep(AUTH_TIMEOUT) => Some(Err("Spotify authorization timed out".to_owned())),
                }
            };
            let _ = closed_tx.send(());
            let Some(result) = outcome else {
                return;
            };
            let _operation = api.operation.lock().await;
            if api.session.lock().pending.as_ref().map(|p| p.id) != Some(id) {
                return;
            }
            let result = match result {
                Ok(code) => {
                    api.complete_authorization(
                        &client_id,
                        &playback_account,
                        &verifier,
                        &code,
                        enable_devices,
                    )
                    .await
                }
                Err(error) => Err(error),
            };
            {
                let mut session = api.session.lock();
                if session.pending.as_ref().map(|p| p.id) == Some(id) {
                    session.pending = None;
                    session.error = result.err();
                }
            }
            api.emit_current();
        });
        Ok(Authorization { url: auth_url })
    }

    async fn token(&self, params: &[(&str, &str)]) -> Result<TokenResponse, String> {
        request_token(&self.http, "https://accounts.spotify.com/api/token", params).await
    }

    async fn complete_authorization(
        &self,
        client_id: &str,
        playback_account: &str,
        verifier: &str,
        code: &str,
        enable_devices: bool,
    ) -> Result<(), String> {
        let token = self
            .token(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", REDIRECT),
                ("client_id", client_id),
                ("code_verifier", verifier),
            ])
            .await?;
        let Some(refresh_token) = token.refresh_token else {
            return Err("Spotify did not issue a renewable authorization".to_owned());
        };
        let identity = self.identity(&token.access_token).await?;
        if identity.id.is_empty()
            || identity.id != playback_account
            || self.current_username()? != identity.id
        {
            return Err("developer authorization must use the current playback account".to_owned());
        }
        let mut cfg = load_client_config(&self.state_dir);
        if cfg.client_id != client_id {
            return Err("Spotify Client ID changed during authorization".to_owned());
        }
        let grant = Grant {
            client_id: client_id.to_owned(),
            account_id: identity.id.clone(),
            access_token: token.access_token,
            refresh_token,
            expires_at: now().saturating_add(token.expires_in),
            scopes: token.scope,
        };
        if !scopes_contain(&grant.scopes, LIBRARY_SCOPES) {
            return Err("Spotify did not grant the requested library permissions".to_owned());
        }
        if enable_devices && !scopes_contain(&grant.scopes, DEVICE_SCOPES) {
            return Err("Spotify did not grant the requested Connect permissions".to_owned());
        }
        save_grant_async(grant.clone()).await?;
        cfg.account_id = Some(identity.id);
        let _ = save_client_config(&self.state_dir, &cfg);
        let mut session = self.session.lock();
        session.grant = Some(grant);
        session.loaded = true;
        Ok(())
    }

    async fn identity(&self, token: &str) -> Result<Identity, String> {
        let response = self
            .http
            .get("https://api.spotify.com/v1/me")
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| "Spotify account verification is unreachable".to_owned())?;
        if !response.status().is_success() {
            return Err(spotify_error(response.status()));
        }
        response
            .json()
            .await
            .map_err(|_| "Spotify returned an invalid account profile".to_owned())
    }

    async fn access_token(
        &self,
        devices: bool,
        force_refresh: bool,
    ) -> Result<(String, bool), String> {
        self.ensure_loaded().await?;
        let cfg = load_client_config(&self.state_dir);
        let grant = {
            let session = self.session.lock();
            let grant = session
                .grant
                .as_ref()
                .filter(|grant| grant.client_id == cfg.client_id)
                .ok_or_else(|| "connect your own Spotify developer app first".to_owned())?;
            self.check_account(grant)?;
            if devices && !scopes_contain(&grant.scopes, DEVICE_SCOPES) {
                return Err("authorize Spotify Connect permissions to use devices".to_owned());
            }
            if !scopes_contain(&grant.scopes, LIBRARY_SCOPES) {
                return Err("reconnect to grant Spotify library permissions".to_owned());
            }
            if !force_refresh && grant.expires_at > now().saturating_add(30) {
                return Ok((grant.access_token.clone(), false));
            }
            grant.clone()
        };
        let token = self
            .token(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &grant.refresh_token),
                ("client_id", &grant.client_id),
            ])
            .await;
        let token = match token {
            Ok(token) => token,
            Err(error) => {
                if error.contains("authorization expired") {
                    self.disconnect_locked().await?;
                }
                return Err(error);
            }
        };
        let updated = refreshed_grant(grant, token);
        save_grant_async(updated.clone()).await?;
        self.check_account(&updated)?;
        let access_token = updated.access_token.clone();
        self.session.lock().grant = Some(updated);
        Ok((access_token, true))
    }

    fn check_active_grant(&self) -> Result<(), String> {
        self.check_account(
            self.session
                .lock()
                .grant
                .as_ref()
                .expect("access_token validated grant"),
        )
    }

    async fn request(
        &self,
        devices: bool,
        method: Method,
        path: &str,
        uris: Option<&[String]>,
        body: Option<serde_json::Value>,
    ) -> Result<reqwest::Response, String> {
        let mut url = Url::parse("https://api.spotify.com/v1/")
            .expect("static API URL")
            .join(path)
            .expect("static API route");
        if let Some(uris) = uris {
            url.query_pairs_mut().append_pair("uris", &uris.join(","));
        }
        let (token, refreshed) = self.access_token(devices, false).await?;
        self.check_active_grant()?;
        let response = send_with_refresh_retry(
            &self.http,
            &token,
            refreshed,
            method,
            url,
            body,
            || async {
                let (fresh_token, _) = self.access_token(devices, true).await?;
                self.check_active_grant()?;
                Ok(fresh_token)
            },
        )
        .await?;
        self.check_active_grant()?;
        Ok(response)
    }

    pub async fn contains(&self, uris: Vec<String>) -> Result<Vec<bool>, String> {
        validate_uris(&uris)?;
        let _operation = self.operation.lock().await;
        let result: Vec<bool> = self
            .request(false, Method::GET, "me/library/contains", Some(&uris), None)
            .await?
            .json()
            .await
            .map_err(|_| "Spotify returned an invalid membership response".to_owned())?;
        self.check_active_grant()?;
        if result.len() != uris.len() {
            return Err("Spotify returned incomplete library membership".to_owned());
        }
        Ok(result)
    }

    pub async fn set_saved(&self, uris: Vec<String>, saved: bool) -> Result<(), String> {
        validate_uris(&uris)?;
        let _operation = self.operation.lock().await;
        let method = if saved { Method::PUT } else { Method::DELETE };
        self.request(false, method, "me/library", Some(&uris), None)
            .await?;
        Ok(())
    }

    pub async fn devices(&self) -> Result<Vec<Device>, String> {
        let _operation = self.operation.lock().await;
        let devices: Devices = self
            .request(true, Method::GET, "me/player/devices", None, None)
            .await?
            .json()
            .await
            .map_err(|_| "Spotify returned an invalid devices response".to_owned())?;
        self.check_active_grant()?;
        Ok(devices.devices)
    }

    pub async fn player(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, String> {
        let _operation = self.operation.lock().await;
        let response = self.request(true, method.clone(), path, None, body).await?;
        read_player_response(response, &method).await
    }

    pub async fn account_changed(&self, username: &str) {
        self.set_active_account(Some(username.to_owned()));
        let _operation = self.operation.lock().await;
        let needs_disconnect = self.ensure_loaded().await.is_ok()
            && self
                .session
                .lock()
                .grant
                .as_ref()
                .is_some_and(|grant| grant.account_id != username);
        if needs_disconnect {
            if self.disconnect_locked().await.is_err() {
                {
                    let mut session = self.session.lock();
                    session.error =
                        Some("could not erase the previous account's protected grant".to_owned());
                }
                self.emit_current();
            }
        } else {
            let mut changed = false;
            {
                let mut session = self.session.lock();
                if session
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.account_id != username)
                {
                    if let Some(pending) = session.pending.take() {
                        let _ = pending.cancel.send(());
                    }
                    session.error =
                        Some("playback account changed during authorization".to_owned());
                    changed = true;
                }
            }
            if changed {
                self.emit_current();
            }
        }
    }
}

async fn send_with_refresh_retry<F, Fut>(
    http: &Client,
    token: &str,
    already_refreshed: bool,
    method: Method,
    url: Url,
    body: Option<serde_json::Value>,
    refresh: F,
) -> Result<reqwest::Response, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    let mut response = api_request(http, token, method.clone(), url.clone(), body.clone())
        .send()
        .await
        .map_err(|_| UNREACHABLE.to_owned())?;
    if response.status() == StatusCode::UNAUTHORIZED && !already_refreshed {
        let fresh_token = refresh().await?;
        response = api_request(http, &fresh_token, method, url, body)
            .send()
            .await
            .map_err(|_| UNREACHABLE.to_owned())?;
    }
    if !response.status().is_success() {
        return Err(spotify_error(response.status()));
    }
    Ok(response)
}

async fn answer(stream: &mut TcpStream, success: bool) {
    let (status, body) = if success {
        (
            "200 OK",
            "Spotify authorization received. You can return to spite-fy.",
        )
    } else {
        (
            "400 Bad Request",
            "Spotify authorization was not accepted. Return to spite-fy and try again.",
        )
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
}

async fn await_callback(
    listener: TcpListener,
    expected_state: &str,
) -> Result<Result<String, String>, String> {
    loop {
        let (mut stream, _) = listener
            .accept()
            .await
            .map_err(|_| "personal API callback listener failed".to_owned())?;
        let request_line = tokio::time::timeout(Duration::from_secs(5), async {
            let mut bytes = [0_u8; 4096];
            let mut length = 0;
            while length < bytes.len() {
                let read = stream.read(&mut bytes[length..]).await.ok()?;
                if read == 0 {
                    return None;
                }
                length += read;
                if let Some(end) = bytes[..length].iter().position(|&byte| byte == b'\n') {
                    return std::str::from_utf8(&bytes[..end]).ok().map(str::to_owned);
                }
            }
            None
        })
        .await
        .ok()
        .flatten();
        let target = request_line
            .as_deref()
            .and_then(|line| line.strip_prefix("GET "))
            .and_then(|line| line.split_whitespace().next())
            .filter(|target| target.starts_with("/personal-api/callback?"));
        let url = target.and_then(|target| {
            Url::parse(&format!("http://127.0.0.1:5589{target}")).ok()
        });
        let Some(url) = url.filter(|url| {
            url.host_str() == Some("127.0.0.1")
                && url.port() == Some(5589)
                && url.path() == "/personal-api/callback"
        }) else {
            answer(&mut stream, false).await;
            continue;
        };
        let matches_state = url
            .query_pairs()
            .any(|(name, value)| name == "state" && value == expected_state);
        if !matches_state {
            answer(&mut stream, false).await;
            continue;
        }
        let code = url
            .query_pairs()
            .find(|(name, _)| name == "code")
            .map(|(_, value)| value.into_owned());
        let failure = url.query_pairs().any(|(name, _)| name == "error");
        answer(&mut stream, code.is_some() && !failure).await;
        return Ok(if failure {
            Err("Spotify authorization was declined".to_owned())
        } else {
            code.filter(|code| !code.is_empty())
                .ok_or_else(|| "Spotify authorization response had no code".to_owned())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_excludes_other_accounts_clients_and_incomplete_library_grants() {
        let mut client_id = "owned-app";
        let mut session = Session {
            grant: Some(Grant {
                client_id: client_id.into(),
                account_id: "account-a".into(),
                access_token: "local-access".into(),
                refresh_token: "local-refresh".into(),
                expires_at: now() + 3600,
                scopes: LIBRARY_SCOPES.into(),
            }),
            ..Session::default()
        };
        let connected = build_status(&session, client_id, Some("account-a"));
        assert!(connected.connected);
        assert!(!connected.devices_authorized);
        for account in [Some("account-b"), None] {
            let disconnected = build_status(&session, client_id, account);
            assert!(!disconnected.connected);
            assert!(disconnected.account_id.is_none());
            assert!(!disconnected.devices_authorized);
        }
        client_id = "other-app";
        assert!(!build_status(&session, client_id, Some("account-a")).connected);
        client_id = "owned-app";
        session.grant.as_mut().unwrap().scopes = "user-library-read".into();
        assert!(!build_status(&session, client_id, Some("account-a")).connected);
        session.grant.as_mut().unwrap().scopes = format!("{LIBRARY_SCOPES} {DEVICE_SCOPES}");
        let authorized = build_status(&session, client_id, Some("account-a"));
        assert!(authorized.connected);
        assert!(authorized.devices_authorized);
    }

    #[test]
    fn uri_validation_rejects_malformed_and_oversized_batches() {
        assert!(validate_uris(&[
            "spotify:artist:abc123".into(),
            "spotify:user:person_2".into()
        ])
        .is_ok());
        assert!(validate_uris(&["spotify:track:a?uris=spotify:track:b".into()]).is_err());
        assert!(validate_uris(&vec!["spotify:track:abc".into(); 41]).is_err());
        assert!(validate_uris(&[]).is_err());
    }

    #[tokio::test]
    async fn cancel_authorization_and_configure_reset_pending_flow() {
        let dir = std::env::temp_dir().join(format!(
            "spite_personal_api_test_{}_{}",
            std::process::id(),
            now()
        ));
        let api = PersonalApi::new(dir.clone()).expect("create personal api");
        api.set_active_account(Some("tester".to_owned()));

        // Invalid client ID sets error and persists nothing.
        assert!(api.configure("bad-id".to_owned()).await.is_err());
        let st_err = api.status().await.unwrap();
        assert!(st_err.error.is_some());
        assert!(st_err.client_id.is_empty());

        // Valid client ID clears error and persists.
        let valid_id = "0123456789abcdef0123456789abcdef".to_owned();
        let st_ok = api.configure(format!("  {valid_id}  ")).await.unwrap();
        assert_eq!(st_ok.client_id, valid_id);
        assert!(st_ok.error.is_none());

        // Start auth -> pending + authorization_url populated -> cancel frees port 5589 immediately.
        let auth = api.authorize(true).await.unwrap();
        assert!(auth.url.contains(&valid_id));
        let st_pending = api.status().await.unwrap();
        assert!(st_pending.authorization_pending);
        assert_eq!(st_pending.authorization_url.as_deref(), Some(auth.url.as_str()));

        let st_cancelled = api.cancel_authorization().await;
        assert!(!st_cancelled.authorization_pending);
        assert!(st_cancelled.authorization_url.is_none());

        // Port 5589 must be immediately reusable, and configure with same client_id cancels pending auth.
        let auth2 = api.authorize(false).await.unwrap();
        assert!(auth2.url.contains(&valid_id));
        let st_reconfigured = api.configure(valid_id.clone()).await.unwrap();
        assert!(!st_reconfigured.authorization_pending);
        assert!(st_reconfigured.authorization_url.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
