//! Authentication workflows and credential storage for RustFlix.
//!
//! Two responsibilities, kept behind narrow boundaries (ADR-0006):
//!
//! * [`AuthService`] performs the login/logout workflow against a Jellyfin-compatible server
//!   through `rustflix-ferrofin-api` and hands back a [`Session`].
//! * [`CredentialStore`] is where the access token is persisted. The shipped implementation,
//!   [`FileCredentialStore`], writes one owner-only (`0600`) JSON file per server profile under
//!   `<data_dir>/credentials/`. A native keychain backend will implement the same trait.
//!
//! Nothing here ever stores, logs or formats a password: the password is used once for
//! `AuthenticateByName` and dropped.
//!
//! ```no_run
//! # async fn run() -> Result<(), rustflix_auth::AuthError> {
//! use rustflix_auth::AuthService;
//! use rustflix_ferrofin_api::{FerrofinClient, Password};
//! use rustflix_domain::ServerId;
//!
//! let client = FerrofinClient::new("https://media.example.com")
//!     .map_err(rustflix_ferrofin_api::ApiError::from)?;
//! let auth = AuthService::with_file_store(client, "/tmp/rustflix-data");
//! let profile = ServerId::new();
//! let session = auth.login(profile, "alice", &Password::new("secret")).await?;
//! println!("signed in as {}", session.user_name);
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod credential;
pub mod error;
pub mod service;

pub use credential::{CredentialStore, FileCredentialStore, StoredCredential};
pub use error::AuthError;
pub use service::{AuthService, Session};

/// Re-exported so callers only need this crate to build a login request.
pub use rustflix_ferrofin_api::{ApiToken, Password};
