//! Typed Jellyfin-compatible HTTP client for RustFlix.
//!
//! The client speaks the contract Ferrofin implements (the vendored Jellyfin 10.11/12 OpenAPI
//! spec — see `ENDPOINTS.md`). It is the only crate that knows the wire JSON; everything it
//! returns is a `rustflix_domain` type, converted in [`convert`].
//!
//! ```no_run
//! # async fn run() -> Result<(), rustflix_ferrofin_api::ApiError> {
//! use rustflix_ferrofin_api::{FerrofinClient, ItemsQuery, Password};
//!
//! let client = FerrofinClient::new("https://media.example.com")?;
//! let session = client.authenticate("alice", &Password::new("secret")).await?;
//! let authed = client.with_token(session.token);
//! let libraries = authed.user_views(&session.user_id).await?;
//! let page = authed
//!     .items(&session.user_id, &ItemsQuery::in_parent("lib-1").page(0, 50))
//!     .await?;
//! println!("{} libraries, {} items", libraries.len(), page.len());
//! # Ok(())
//! # }
//! ```
//!
//! Security invariants enforced here:
//!
//! * Secrets live in [`ApiToken`]/[`Password`] with redacting `Debug` impls.
//! * The token travels in the `Authorization: MediaBrowser …` header only — never in a URL,
//!   so no logged URL can contain it.
//! * Redirects stay on the configured host, capped at five hops.
//! * No `unwrap`/`expect` on I/O or JSON paths; every failure is an [`ApiError`].

#![forbid(unsafe_code)]

pub mod client;
pub mod convert;
pub mod device;
pub mod endpoints;
pub mod error;
pub mod images;
pub mod paging;
pub mod secrets;
pub mod wire;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(test)]
mod http_tests;

pub use client::{
    AuthSession, FerrofinClient, FerrofinClientBuilder, HttpRequestTarget, PlaybackInfo,
    PlaybackInfoQuery, PlaybackReport, ServerHealth, DEFAULT_CONNECT_TIMEOUT,
    DEFAULT_REQUEST_TIMEOUT,
};
pub use device::DeviceInfo;
pub use endpoints::{ItemsQuery, RouteStyle, SortOrder};
pub use error::ApiError;
pub use images::{image_url, ImageRequest};
pub use paging::ItemsPage;
pub use secrets::{ApiToken, Password};
