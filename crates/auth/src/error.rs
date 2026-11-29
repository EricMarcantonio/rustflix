//! Authentication errors.
//!
//! Same rule as [`rustflix_ferrofin_api::ApiError`]: no variant and no message ever contains a
//! token or a password, so everything here is safe to log and to surface in the UI through
//! [`AuthError::user_message`].

use std::path::PathBuf;

use thiserror::Error;

use rustflix_domain::ServerId;
use rustflix_ferrofin_api::ApiError;

/// Failures of the login/logout/session workflow or of the credential store.
#[derive(Debug, Error)]
pub enum AuthError {
    /// The server rejected the call (bad credentials, transport failure, decode failure, …).
    #[error(transparent)]
    Api(#[from] ApiError),

    /// The credential file could not be read or written.
    #[error("credential store I/O failed at {path}")]
    Io {
        path: PathBuf,
        /// `std::io::Error` text. It names the file, never its contents.
        detail: String,
    },

    /// A credential file exists but is readable by other users, so it is refused.
    #[error("credential file {path} has insecure mode {mode:04o}")]
    InsecurePermissions { path: PathBuf, mode: u32 },

    /// The credential file is not the JSON this crate wrote.
    #[error("credential file {path} could not be read")]
    Decode { path: PathBuf, detail: String },

    /// A required input was empty.
    #[error("empty {field}")]
    InvalidInput { field: &'static str },

    /// No credential is stored for that server profile.
    #[error("no stored credential for server {server_id}")]
    MissingCredential { server_id: ServerId },

    /// An internal background task failed (it panicked).
    #[error("internal auth task failed")]
    Internal { detail: String },
}

impl AuthError {
    /// Message safe to show in the UI.
    pub fn user_message(&self) -> String {
        match self {
            Self::Api(err) => err.user_message(),
            Self::Io { .. } => {
                "Could not read or write the saved sign-in on this device. Sign in again.".to_owned()
            }
            Self::InsecurePermissions { .. } => {
                "The saved sign-in is readable by other users on this device, so it was refused. Sign in again.".to_owned()
            }
            Self::Decode { .. } => "The saved sign-in is damaged. Sign in again.".to_owned(),
            Self::InvalidInput { field } => match *field {
                "username" => "Enter a username.".to_owned(),
                "password" => "Enter a password.".to_owned(),
                _ => "A required value is missing.".to_owned(),
            },
            Self::MissingCredential { .. } => "Sign in to that server again.".to_owned(),
            Self::Internal { .. } => "Something went wrong. Try again.".to_owned(),
        }
    }

    /// True when the stored token is no longer usable and must be replaced by a new sign-in.
    pub fn is_auth_failure(&self) -> bool {
        matches!(self, Self::Api(err) if err.is_auth_failure())
            || matches!(self, Self::MissingCredential { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_and_debug_never_leak_secrets() {
        let api = AuthError::Api(ApiError::Unauthorized);
        assert!(api.is_auth_failure());
        assert_eq!(
            api.user_message(),
            "Your session has expired. Sign in again."
        );

        let store = AuthError::Io {
            path: PathBuf::from("/tmp/x"),
            detail: "permission denied".into(),
        };
        assert!(!store.is_auth_failure());
        assert!(!store.user_message().contains("permission denied"));

        let insecure = AuthError::InsecurePermissions {
            path: PathBuf::from("/tmp/x"),
            mode: 0o644,
        };
        assert!(insecure.to_string().contains("0644"));
        assert!(insecure.user_message().contains("Sign in again"));

        assert_eq!(
            AuthError::InvalidInput { field: "username" }.user_message(),
            "Enter a username."
        );
        assert_eq!(
            AuthError::InvalidInput { field: "password" }.user_message(),
            "Enter a password."
        );
        assert!(AuthError::Decode {
            path: PathBuf::from("/tmp/x"),
            detail: "expected value".into(),
        }
        .user_message()
        .contains("damaged"));
        assert!(AuthError::Internal {
            detail: "join error".into()
        }
        .user_message()
        .contains("wrong"));
        assert!(AuthError::MissingCredential {
            server_id: ServerId::new()
        }
        .is_auth_failure());
    }
}
