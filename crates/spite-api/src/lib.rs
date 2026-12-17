//! Official Spotify Web API PKCE OAuth flow and typed REST client tailored
//! for post-February 2026 Development Mode endpoints.

pub mod auth;
pub mod client;
pub mod models;

pub use auth::{AuthStart, AuthStatus, REDIRECT_URI, SpotifyAuth, validate_client_id};
pub use client::{
    ApiError, ConditionalResponse, SearchType, SpotifyApiClient, TimeRange, clamp_search_limit,
    parse_retry_after,
};
pub use models::*;
