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
