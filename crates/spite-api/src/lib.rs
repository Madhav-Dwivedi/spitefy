//! Official Spotify Web API PKCE OAuth flow and typed REST client aligned
//! with the Personal-tier OpenAPI specification (`open-api-schema-personal.yaml`).

pub mod auth;
pub mod client;
pub mod models;

pub use auth::{AuthStart, AuthStatus, REDIRECT_URI, SpotifyAuth, TokenError, validate_client_id};
pub use client::{
    ApiError, ConditionalResponse, SearchType, SpotifyApiClient, TimeRange,
    clamp_artist_albums_limit, clamp_search_limit, is_valid_spotify_id, parse_retry_after,
    to_spotify_uri,
};
pub use models::*;

/// Applies user-configured proxy settings (`system`, `none`, `manual`) directly
/// to a `reqwest::ClientBuilder` without mutating process environment variables.
/// Fails closed when `mode == "manual"` has an empty or invalid proxy URL.
pub fn try_apply_proxy(
    builder: reqwest::ClientBuilder,
    mode: &str,
    url: &str,
) -> Result<reqwest::ClientBuilder, String> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "none" => Ok(builder.no_proxy()),
        "manual" => {
            let trimmed = url.trim();
            if trimmed.is_empty() {
                return Err("Manual proxy mode is enabled but proxy URL is empty.".to_owned());
            }
            let proxy = reqwest::Proxy::all(trimmed)
                .map_err(|e| format!("Invalid manual proxy URL '{trimmed}': {e}"))?
                .no_proxy(reqwest::NoProxy::from_string("127.0.0.1,localhost,::1"));
            Ok(builder.proxy(proxy))
        }
        _ => Ok(builder),
    }
}

/// Builds a `reqwest::Client` applying proxy settings strictly (failing closed
/// when `mode == "manual"` cannot be configured).
pub fn build_http_client(
    builder: reqwest::ClientBuilder,
    mode: &str,
    url: &str,
) -> Result<reqwest::Client, String> {
    try_apply_proxy(builder, mode, url)?
        .build()
        .map_err(|e| format!("Could not build HTTP client: {e}"))
}

/// Convenience wrapper for callers that construct a `ClientBuilder`.
/// When `mode == "manual"` has an invalid proxy URL, this routes through a
/// non-routable loopback proxy so traffic fails closed instead of leaking directly.
pub fn apply_proxy(
    builder: reqwest::ClientBuilder,
    mode: &str,
    url: &str,
) -> reqwest::ClientBuilder {
    match try_apply_proxy(builder, mode, url) {
        Ok(b) => b,
        Err(err) => {
            log::error!("{err}; refusing to fall back to direct connections");
            let mut fail_closed = reqwest::Client::builder();
            if let Ok(p) = reqwest::Proxy::all("http://127.0.0.1:0") {
                fail_closed = fail_closed.proxy(p);
            }
            fail_closed
        }
    }
}
