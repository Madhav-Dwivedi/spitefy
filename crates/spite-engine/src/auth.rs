use std::fmt;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use librespot_core::Session;
use librespot_core::authentication::Credentials;
use librespot_core::cache::Cache;
use librespot_core::config::SessionConfig;
use oauth2::basic::BasicClient;
use oauth2::{
    AuthUrl, AuthorizationCode, ClientId, CsrfToken, EndpointNotSet, EndpointSet,
    PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope, TokenResponse, TokenUrl,
};
use url::Url;

const OAUTH_AUTHORIZE_URL: &str = "https://accounts.spotify.com/authorize";
const OAUTH_TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const OAUTH_REDIRECT_URI: &str = "http://127.0.0.1:5588/login";
const OAUTH_SCOPES: &[&str] = &["streaming", "user-read-private"];

/// Self-contained inline CSS for the loopback OAuth callback tab (matches app palette).
const OAUTH_PAGE_STYLE: &str = "\
:root{color-scheme:dark}\
html,body{height:100%}\
body{margin:0;display:grid;place-items:center;background:#080808;color:#f2f2f2;\
font-family:'Segoe UI Variable Text','Segoe UI',ui-sans-serif,system-ui,sans-serif;\
font-size:15px;line-height:1.55}\
main{box-sizing:border-box;width:min(420px,calc(100% - 48px));padding:32px;\
background:#121212;border-radius:14px}\
.rule{width:36px;height:3px;border-radius:2px}\
h1{margin:20px 0 8px;font-size:21px;font-weight:600;letter-spacing:-0.01em}\
p{margin:0;color:#a0a0a0}";
const OAUTH_SUCCESS_ACCENT: &str = "linear-gradient(90deg,#9ccfd8,#ebbcba)";
const OAUTH_FAILED_ACCENT: &str = "#eb6f92";

/// Overall deadline for an OAuth browser login attempt (allows password manager + 2FA).
const OAUTH_LISTENER_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Per-connection request-line read timeout so silent/speculative sockets cannot wedge the port.
const OAUTH_CALLBACK_READ_TIMEOUT: Duration = Duration::from_secs(10);

pub const PREMIUM_REQUIRED_MESSAGE: &str = "Spotify Premium is required for playback.";

/// Returns whether account attributes indicate Premium; defaults to `true` when absent.
pub fn account_is_premium(account_type: Option<&str>, catalogue: Option<&str>) -> bool {
    let account_type = account_type.map(str::trim).filter(|value| !value.is_empty());
    let catalogue = catalogue.map(str::trim).filter(|value| !value.is_empty());
    match (account_type, catalogue) {
        (None, None) => true,
        (t, c) => {
            t.is_some_and(|value| value.eq_ignore_ascii_case("premium"))
                || c.is_some_and(|value| value.eq_ignore_ascii_case("premium"))
        }
    }
}

pub fn session_is_premium(session: &Session) -> bool {
    account_is_premium(
        session.get_user_attribute("type").as_deref(),
        session.get_user_attribute("catalogue").as_deref(),
    )
}

pub struct ConnectedSession {
    pub session: Session,
    pub is_premium: bool,
}

#[derive(Debug)]
pub enum PlaybackError {
    NoOutputDevice(String),
}

impl PlaybackError {
    pub fn message(&self) -> &str {
        match self {
            Self::NoOutputDevice(message) => message,
        }
    }
}

impl fmt::Display for PlaybackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

pub struct PendingAuth {
    client: BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>,
    verifier: PkceCodeVerifier,
    csrf: CsrfToken,
    pub auth_url: String,
}

/// Builds a fresh PKCE + CSRF OAuth attempt and authorize URL (pure local work).
pub fn prepare_oauth() -> Result<PendingAuth, String> {
    let client = basic_client()?;
    let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
    let request_scopes: Vec<Scope> = OAUTH_SCOPES
        .iter()
        .map(|scope| Scope::new((*scope).to_owned()))
        .collect();
    let (auth_url, csrf) = client
        .authorize_url(CsrfToken::new_random)
        .add_scopes(request_scopes)
        .set_pkce_challenge(pkce_challenge)
        .url();
    Ok(PendingAuth {
        client,
        verifier: pkce_verifier,
        csrf,
        auth_url: auth_url.to_string(),
    })
}

#[derive(Debug)]
pub enum AuthFailure {
    /// Credentials were rejected; requires fresh login.
    Rejected(String),
    /// Transient transport/DNS/outage failure; credentials remain valid for retry.
    Unreachable(String),
}

impl AuthFailure {
    pub fn message(&self) -> &str {
        match self {
            Self::Rejected(message) | Self::Unreachable(message) => message,
        }
    }
}

impl fmt::Display for AuthFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

fn classify_connect_error(error: &librespot_core::Error) -> AuthFailure {
    use librespot_core::error::ErrorKind;
    match error.kind {
        ErrorKind::Unauthenticated | ErrorKind::PermissionDenied => {
            AuthFailure::Rejected(format!("cached Spotify credentials were rejected: {error}"))
        }
        _ => AuthFailure::Unreachable(format!("could not reach Spotify: {error}")),
    }
}

fn new_session(temporary_directory: PathBuf, cache: &Cache) -> Session {
    let mut session_config = SessionConfig::default();
    session_config.tmp_dir = temporary_directory;
    Session::new(session_config, Some(cache.clone()))
}

/// Connects using cached credentials for read-only metadata/session browsing.
pub async fn connect_cached(
    cache: Cache,
    temporary_directory: PathBuf,
) -> Result<ConnectedSession, AuthFailure> {
    let credentials = cache.credentials().ok_or_else(|| {
        AuthFailure::Rejected("no cached Spotify credentials".to_owned())
    })?;
    let session = new_session(temporary_directory, &cache);
    if let Err(error) = session.connect(credentials, false).await {
        let failure = classify_connect_error(&error);
        eprintln!("{failure}");
        session.shutdown();
        return Err(failure);
    }
    let is_premium = session_is_premium(&session);
    Ok(ConnectedSession { session, is_premium })
}

/// Already-bound loopback socket so callers hold the redirect port before opening the browser.
#[derive(Debug)]
pub struct OauthListener {
    listener: TcpListener,
}

impl OauthListener {
    #[cfg(test)]
    pub fn address(&self) -> SocketAddr {
        self.listener.local_addr().expect("bound OAuth listener has an address")
    }
}

/// Synchronously binds the registered loopback redirect port (`127.0.0.1:5588`).
pub fn bind_oauth_listener() -> Result<OauthListener, String> {
    let address = oauth_listener_addr()?;
    let listener = TcpListener::bind(address).map_err(|error| {
        format!(
            "another program is already using port {} on this machine, and Spotify can only send \
             the sign-in back to that exact port. Close whatever is holding it (or restart the \
             computer) and try again. Details: {error}",
            address.port()
        )
    })?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("could not configure the OAuth callback listener: {error}"))?;
    Ok(OauthListener { listener })
}

/// Waits for the loopback callback on `listener`, exchanges the code, and connects the session.
pub async fn complete_oauth(
    cache: Cache,
    temporary_directory: PathBuf,
    pending: PendingAuth,
    listener: OauthListener,
    cancel: Arc<AtomicBool>,
) -> Result<ConnectedSession, String> {
    eprintln!("Browse to: {}", pending.auth_url);
    let access_token =
        tokio::task::spawn_blocking(move || run_oauth_flow(pending, listener, cancel))
            .await
            .map_err(|error| format!("Spotify OAuth worker failed: {error}"))??;

    let session = new_session(temporary_directory, &cache);
    if let Err(error) = session
        .connect(Credentials::with_access_token(access_token), true)
        .await
    {
        session.shutdown();
        return Err(format!("Spotify authentication failed: {error}"));
    }
    let is_premium = session_is_premium(&session);
    Ok(ConnectedSession { session, is_premium })
}

fn run_oauth_flow(
    pending: PendingAuth,
    listener: OauthListener,
    cancel: Arc<AtomicBool>,
) -> Result<String, String> {
    let code = wait_for_oauth_code(listener, &pending.csrf, &cancel)?;
    if cancel.load(Ordering::Acquire) {
        return Err("Spotify sign-in was cancelled".to_owned());
    }
    let http_client = reqwest::blocking::Client::new();
    let response = pending
        .client
        .exchange_code(code)
        .set_pkce_verifier(pending.verifier)
        .request(&http_client)
        .map_err(|error| format!("Spotify OAuth token exchange failed: {error}"))?;
    Ok(response.access_token().secret().to_string())
}

fn oauth_response(status: &str, accent: &str, heading: &str, message: &str) -> String {
    let page = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>spite-fy</title><style>{OAUTH_PAGE_STYLE}</style></head><body><main>\
         <div class=\"rule\" style=\"background:{accent}\"></div>\
         <h1>{heading}</h1><p>{message}</p></main></body></html>"
    );
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n{page}",
        page.len()
    )
}

fn oauth_success_response() -> String {
    oauth_response(
        "200 OK",
        OAUTH_SUCCESS_ACCENT,
        "Signed in",
        "spite-fy has your Spotify session. You can close this tab and go back to the app.",
    )
}

fn oauth_failed_response() -> String {
    oauth_response(
        "400 Bad Request",
        OAUTH_FAILED_ACCENT,
        "Sign-in was not completed",
        "Spotify did not send an authorisation code back. Close this tab and click Log in again \
         in spite-fy.",
    )
}

fn wait_for_oauth_code(
    listener: OauthListener,
    expected_state: &CsrfToken,
    cancel: &AtomicBool,
) -> Result<AuthorizationCode, String> {
    wait_for_oauth_code_within(
        listener,
        expected_state,
        cancel,
        OAUTH_LISTENER_TIMEOUT,
        OAUTH_CALLBACK_READ_TIMEOUT,
    )
}

/// Accepts connections until a request arrives for the redirect path, ignoring stray/silent sockets.
fn wait_for_oauth_code_within(
    listener: OauthListener,
    expected_state: &CsrfToken,
    cancel: &AtomicBool,
    total: Duration,
    read_timeout: Duration,
) -> Result<AuthorizationCode, String> {
    let deadline = Instant::now() + total;
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Spotify sign-in was cancelled".to_owned());
        }
        if Instant::now() >= deadline {
            return Err("Spotify login timed out; click Log in to start again".to_owned());
        }
        let mut stream = match listener.listener.accept() {
            Ok((stream, _)) => stream,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::Interrupted
                        | io::ErrorKind::TimedOut
                ) =>
            {
                if cancel.load(Ordering::Acquire) {
                    return Err("Spotify sign-in was cancelled".to_owned());
                }
                if Instant::now() >= deadline {
                    return Err("Spotify login timed out; click Log in to start again".to_owned());
                }
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(error) => return Err(format!("Spotify OAuth callback failed: {error}")),
        };
        // Windows inherits nonblocking mode from the listener; reset before timed blocking read.
        stream
            .set_nonblocking(false)
            .map_err(|error| format!("could not configure the Spotify OAuth callback socket: {error}"))?;
        stream
            .set_read_timeout(Some(
                read_timeout
                    .min(deadline.saturating_duration_since(Instant::now()))
                    .max(Duration::from_millis(1)),
            ))
            .map_err(|error| format!("could not configure the Spotify OAuth callback socket: {error}"))?;
        stream
            .set_write_timeout(Some(read_timeout))
            .map_err(|error| format!("could not configure the Spotify OAuth callback socket: {error}"))?;
        let mut request_line = String::new();
        match BufReader::new(&stream).read_line(&mut request_line) {
            Ok(0) | Err(_) => continue,
            Ok(_) => {}
        }

        if cancel.load(Ordering::Acquire) {
            return Err("Spotify sign-in was cancelled".to_owned());
        }

        let Some(path) = request_line.split_whitespace().nth(1) else {
            continue;
        };
        if path.split(['?', '#']).next() != Some(oauth_callback_path()) {
            continue;
        }
        let outcome = extract_oauth_code(path, expected_state.secret());
        let response = if outcome.is_ok() {
            oauth_success_response()
        } else {
            oauth_failed_response()
        };
        if let Err(error) = stream
            .write_all(response.as_bytes())
            .and_then(|()| stream.flush())
        {
            if outcome.is_ok() {
                eprintln!("could not answer the Spotify OAuth callback tab: {error}");
            } else {
                return Err(format!(
                    "could not answer the Spotify OAuth callback: {error}"
                ));
            }
        }
        return outcome;
    }
}

fn extract_oauth_code(
    request_path: &str,
    expected_state: &str,
) -> Result<AuthorizationCode, String> {
    let redirect = format!("http://127.0.0.1{request_path}");
    let url = Url::parse(&redirect)
        .map_err(|error| format!("malformed Spotify OAuth callback: {error}"))?;
    if let Some((_, code)) = url.query_pairs().find(|(key, _)| key == "code") {
        let state = url
            .query_pairs()
            .find(|(key, _)| key == "state")
            .map(|(_, value)| value);
        if state.as_deref() != Some(expected_state) {
            return Err(
                "Spotify OAuth callback state did not match this sign-in attempt; click Log in to start again"
                    .to_owned(),
            );
        }
        return Ok(AuthorizationCode::new(code.into_owned()));
    }
    match url.query_pairs().find(|(key, _)| key == "error") {
        Some((_, reason)) if reason == "access_denied" => {
            Err("Spotify sign-in was cancelled; click Log in to start again".to_owned())
        }
        Some((_, reason)) => Err(format!("Spotify refused the sign-in: {reason}")),
        None => Err("the Spotify OAuth callback carried no authorization code".to_owned()),
    }
}

/// Serializes unit tests binding the fixed OAuth callback port (`127.0.0.1:5588`).
#[cfg(test)]
pub(crate) fn lock_oauth_port() -> std::sync::MutexGuard<'static, ()> {
    static GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GUARD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn oauth_listener_addr() -> Result<SocketAddr, String> {
    let url = Url::parse(OAUTH_REDIRECT_URI)
        .map_err(|error| format!("invalid OAuth redirect URI: {error}"))?;
    url.socket_addrs(|| None)
        .ok()
        .and_then(|mut addresses| addresses.pop())
        .ok_or_else(|| format!("OAuth redirect URI has no listenable socket: {OAUTH_REDIRECT_URI}"))
}

fn oauth_callback_path() -> &'static str {
    static PATH: LazyLock<String> = LazyLock::new(|| {
        Url::parse(OAUTH_REDIRECT_URI)
            .map(|url| url.path().to_owned())
            .unwrap_or_else(|_| "/login".to_owned())
    });
    PATH.as_str()
}

fn basic_client() -> Result<
    BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>,
    String,
> {
    let client_id = SessionConfig::default().client_id;
    Ok(BasicClient::new(ClientId::new(client_id))
        .set_auth_uri(
            AuthUrl::new(OAUTH_AUTHORIZE_URL.to_owned())
                .map_err(|_| "invalid Spotify OAuth authorize URL".to_owned())?,
        )
        .set_token_uri(
            TokenUrl::new(OAUTH_TOKEN_URL.to_owned())
                .map_err(|_| "invalid Spotify OAuth token URL".to_owned())?,
        )
        .set_redirect_uri(
            RedirectUrl::new(OAUTH_REDIRECT_URI.to_owned())
                .map_err(|_| "invalid Spotify OAuth redirect URI".to_owned())?,
        ))
}

#[cfg(test)]
mod tests {
    use super::{
        CsrfToken, OAUTH_REDIRECT_URI, account_is_premium, bind_oauth_listener,
        extract_oauth_code, lock_oauth_port, oauth_callback_path, oauth_failed_response,
        oauth_listener_addr, oauth_success_response, prepare_oauth, wait_for_oauth_code_within,
    };
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    #[test]
    fn prepared_oauth_attempt_and_regeneration() {
        let params = |url: &str| -> std::collections::HashMap<String, String> {
            url::Url::parse(url)
                .unwrap()
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect()
        };
        let first = prepare_oauth().expect("oauth attempt prepares without network");
        let second = prepare_oauth().expect("second attempt");
        let url = url::Url::parse(&first.auth_url).unwrap();
        assert_eq!(url.origin().ascii_serialization(), "https://accounts.spotify.com");
        assert_eq!(url.path(), "/authorize");
        let p1 = params(&first.auth_url);
        let p2 = params(&second.auth_url);
        assert_eq!(p1.get("redirect_uri").map(String::as_str), Some(OAUTH_REDIRECT_URI));
        assert_eq!(p1.get("code_challenge_method").map(String::as_str), Some("S256"));
        assert!(p1["scope"].split_whitespace().any(|scope| scope == "streaming"));
        assert_ne!(p1["state"], p2["state"]);
        assert_ne!(p1["code_challenge"], p2["code_challenge"]);
    }

    #[test]
    fn oauth_listener_addr_and_callback_code_extraction() {
        let address = oauth_listener_addr().expect("redirect URI has a socket");
        assert_eq!(address.to_string(), "127.0.0.1:5588");
        assert!(OAUTH_REDIRECT_URI.contains("127.0.0.1:5588"));
        assert_eq!(oauth_callback_path(), "/login");

        let code = extract_oauth_code("/login?code=abc123&state=xyz", "xyz").unwrap();
        assert_eq!(code.secret(), "abc123");
        let wrong_state = extract_oauth_code("/login?code=abc123&state=other", "xyz").unwrap_err();
        assert!(wrong_state.contains("state"), "unexpected state error: {wrong_state}");
        assert!(extract_oauth_code("/login?code=abc123", "xyz").is_err());
        assert!(extract_oauth_code("/login?error=access_denied&state=xyz", "xyz").is_err());
        let refused = extract_oauth_code("/login?error=server_error", "xyz").unwrap_err();
        assert!(refused.contains("server_error"), "unexpected refusal message: {refused}");
        assert!(extract_oauth_code("/login", "xyz").is_err());
        assert!(extract_oauth_code("not a path", "xyz").is_err());
    }

    #[test]
    fn account_is_premium_identifies_free_accounts_without_rejecting_unknown_sessions() {
        for (account_type, catalogue, expected) in [
            (None, None, true),
            (Some("premium"), Some("premium"), true),
            (Some("PREMIUM"), None, true),
            (None, Some("premium"), true),
            (Some("family"), Some("premium"), true),
            (Some("free"), Some("free"), false),
            (Some("open"), Some("shuffle"), false),
            (Some("free"), None, false),
            (None, Some("ad-supported"), false),
        ] {
            assert_eq!(account_is_premium(account_type, catalogue), expected);
        }
    }

    #[test]
    fn taken_callback_port_fails_and_frees_on_drop() {
        let _serialized = lock_oauth_port();
        let address = oauth_listener_addr().unwrap();
        let squatter = TcpListener::bind(address).unwrap();
        let error = bind_oauth_listener().unwrap_err();
        assert!(error.contains("5588"), "the port must be named: {error}");
        drop(squatter);

        let listener = bind_oauth_listener().unwrap();
        assert_eq!(listener.address().to_string(), "127.0.0.1:5588");
        TcpStream::connect("127.0.0.1:5588").expect("port accepts immediately after bind");
    }

    #[test]
    fn stray_or_silent_connections_do_not_end_sign_in() {
        let _serialized = lock_oauth_port();
        let listener = bind_oauth_listener().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let flow_cancel = Arc::clone(&cancel);
        let flow = std::thread::spawn(move || {
            let expected = CsrfToken::new("xyz".to_owned());
            wait_for_oauth_code_within(
                listener,
                &expected,
                &flow_cancel,
                Duration::from_secs(10),
                Duration::from_millis(150),
            )
        });

        let silent = TcpStream::connect("127.0.0.1:5588").unwrap();
        let mut stray = TcpStream::connect("127.0.0.1:5588").unwrap();
        let _ = stray.write_all(b"GET /favicon.ico HTTP/1.1\r\nhost: 127.0.0.1\r\n\r\n");

        let mut callback = TcpStream::connect("127.0.0.1:5588").unwrap();
        callback
            .write_all(b"GET /login?code=abc123&state=xyz HTTP/1.1\r\nhost: 127.0.0.1\r\n\r\n")
            .unwrap();
        let mut response = String::new();
        callback.read_to_string(&mut response).unwrap();

        let code = flow.join().unwrap().unwrap();
        assert_eq!(code.secret(), "abc123");
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        drop(silent);
    }

    #[test]
    fn cancelling_oauth_listener_releases_port_promptly() {
        let _serialized = lock_oauth_port();
        let listener = bind_oauth_listener().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let flow_cancel = Arc::clone(&cancel);
        let flow = std::thread::spawn(move || {
            let expected = CsrfToken::new("xyz".to_owned());
            wait_for_oauth_code_within(
                listener,
                &expected,
                &flow_cancel,
                Duration::from_secs(60),
                Duration::from_secs(5),
            )
        });
        cancel.store(true, Ordering::Release);
        let error = flow.join().unwrap().unwrap_err();
        assert!(error.contains("cancelled"), "unexpected error: {error}");
        bind_oauth_listener().expect("port 5588 is immediately re-bindable after cancel");
    }

    #[test]
    fn callback_tab_responses() {
        for (response, status) in [
            (oauth_success_response(), "200 OK"),
            (oauth_failed_response(), "400 Bad Request"),
        ] {
            let (head, body) = response.split_once("\r\n\r\n").unwrap();
            assert!(head.starts_with(&format!("HTTP/1.1 {status}\r\n")), "{head}");
            assert!(head.contains("content-type: text/html; charset=utf-8\r\n"), "{head}");
            assert!(head.contains(&format!("content-length: {}\r\n", body.len())), "{head}");
            assert!(body.starts_with("<!doctype html>"), "{body}");
        }
    }
}
