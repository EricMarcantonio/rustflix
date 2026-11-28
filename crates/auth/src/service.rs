//! Login / logout / session workflow.
//!
//! `AuthService` owns the two pieces that must not be duplicated elsewhere: the API client and
//! the credential store. Callers (app-core) get a [`Session`] — a token plus the user it belongs
//! to — or an [`AuthError`], and never touch a raw token or a file path.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rustflix_domain::{ServerId, UserId};
use rustflix_ferrofin_api::{ApiToken, FerrofinClient, Password};

use crate::credential::{CredentialStore, FileCredentialStore, StoredCredential};
use crate::error::AuthError;

/// A usable sign-in.
///
/// `Debug` is safe to log: [`ApiToken`]'s own `Debug` prints a placeholder.
#[derive(Clone, Debug)]
pub struct Session {
    /// The client-side server profile this session belongs to.
    pub server_id: ServerId,
    pub token: ApiToken,
    pub user_id: UserId,
    pub user_name: String,
    pub created_at_unix: i64,
}

impl Session {
    fn from_stored(server_id: ServerId, stored: StoredCredential) -> Self {
        Self {
            server_id,
            token: stored.token(),
            user_id: stored.user(),
            user_name: stored.user_name.clone(),
            created_at_unix: stored.created_at_unix,
        }
    }
}

/// Runs the authentication workflow against one server.
pub struct AuthService {
    client: FerrofinClient,
    store: Arc<dyn CredentialStore>,
}

impl std::fmt::Debug for AuthService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthService")
            .field("base_url", &self.client.base_url().as_str())
            .finish_non_exhaustive()
    }
}

impl AuthService {
    /// Uses an existing client and credential store.
    pub fn new(client: FerrofinClient, store: Arc<dyn CredentialStore>) -> Self {
        Self { client, store }
    }

    /// Uses the shipped owner-only file store rooted at `data_dir`.
    pub fn with_file_store(
        client: FerrofinClient,
        data_dir: impl Into<std::path::PathBuf>,
    ) -> Self {
        Self {
            client,
            store: Arc::new(FileCredentialStore::new(data_dir)),
        }
    }

    pub fn client(&self) -> &FerrofinClient {
        &self.client
    }

    /// `POST /Users/AuthenticateByName`, then persist the token for `server_id`.
    ///
    /// The password is borrowed for the duration of the request only; it is never stored,
    /// logged or serialised anywhere in this crate.
    pub async fn login(
        &self,
        server_id: ServerId,
        username: &str,
        password: &Password,
    ) -> Result<Session, AuthError> {
        let username = username.trim();
        if username.is_empty() {
            return Err(AuthError::InvalidInput { field: "username" });
        }
        if password.is_empty() {
            return Err(AuthError::InvalidInput { field: "password" });
        }

        let auth = self.client.authenticate(username, password).await?;
        let created_at_unix = now_unix();
        let stored = StoredCredential::new(
            server_id,
            &auth.token,
            &auth.user_id,
            auth.user_name.clone(),
            auth.server_id.clone(),
            created_at_unix,
        );

        let store = Arc::clone(&self.store);
        let to_write = stored.clone();
        tokio::task::spawn_blocking(move || store.save(&to_write))
            .await
            .map_err(join_error)??;

        Ok(Session {
            server_id,
            token: auth.token,
            user_id: auth.user_id,
            user_name: auth.user_name,
            created_at_unix,
        })
    }

    /// Loads the stored session for `server_id`, if any. Does not contact the server, so an
    /// expired token is only discovered on the first authenticated call.
    pub async fn session(&self, server_id: ServerId) -> Result<Option<Session>, AuthError> {
        let store = Arc::clone(&self.store);
        let loaded = tokio::task::spawn_blocking(move || store.load(server_id))
            .await
            .map_err(join_error)??;
        Ok(loaded.map(|credential| Session::from_stored(server_id, credential)))
    }

    /// Like [`Self::session`] but reports a missing credential as an error.
    pub async fn require_session(&self, server_id: ServerId) -> Result<Session, AuthError> {
        self.session(server_id)
            .await?
            .ok_or(AuthError::MissingCredential { server_id })
    }

    /// Deletes the stored token for `server_id`. Returns `true` when a file was removed, so the
    /// caller can tell "signed out" from "was already signed out".
    pub async fn logout(&self, server_id: ServerId) -> Result<bool, AuthError> {
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || store.remove(server_id))
            .await
            .map_err(join_error)?
    }

    /// A client for the server this service points at, carrying the stored token.
    ///
    /// `Ok(None)` means "no stored session"; the caller should show the sign-in screen.
    pub async fn authenticated_client(
        &self,
        server_id: ServerId,
    ) -> Result<Option<FerrofinClient>, AuthError> {
        Ok(self
            .session(server_id)
            .await?
            .map(|session| self.client.with_token(session.token)))
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

fn join_error(err: tokio::task::JoinError) -> AuthError {
    AuthError::Internal {
        detail: err.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_debug_is_redacted() {
        let session = Session {
            server_id: ServerId::new(),
            token: ApiToken::new("token-abc"),
            user_id: UserId::new("user-1"),
            user_name: "alice".to_owned(),
            created_at_unix: 1,
        };
        let rendered = format!("{session:?}");
        assert!(!rendered.contains("token-abc"));
        assert!(rendered.contains("alice"));
    }

    #[test]
    fn now_unix_is_after_the_epoch() {
        assert!(now_unix() > 1_600_000_000);
    }
}
