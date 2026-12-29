//! Official Spotify Web API PKCE OAuth flow and typed REST client aligned
//! with the Personal-tier OpenAPI specification (`open-api-schema-personal.yaml`).

pub mod auth;
pub mod client;
pub mod models;

pub use auth::{AuthStart, AuthStatus, REDIRECT_URI, SpotifyAuth, TokenError, validate_client_id};
pub use client::{
    ApiError, ConditionalResponse, SearchType, SpotifyApiClient, TimeRange,
    clamp_artist_albums_limit, clamp_search_limit, parse_retry_after, to_spotify_uri,
};
pub use models::*;

/// Applies user-configured proxy settings (`system`, `none`, `manual`) directly
/// to a `reqwest::ClientBuilder` without mutating process environment variables.
pub fn apply_proxy(
    builder: reqwest::ClientBuilder,
    mode: &str,
    url: &str,
) -> reqwest::ClientBuilder {
    match mode.trim().to_ascii_lowercase().as_str() {
        "none" => builder.no_proxy(),
        "manual" => {
            let trimmed = url.trim();
            if let Ok(proxy) = reqwest::Proxy::all(trimmed) {
                let proxy =
                    proxy.no_proxy(reqwest::NoProxy::from_string("127.0.0.1,localhost,::1"));
                builder.proxy(proxy)
            } else {
                builder
            }
        }
        _ => builder,
    }
}
