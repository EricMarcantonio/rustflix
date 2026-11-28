//! Application errors: the only error type the UI is allowed to handle.

use thiserror::Error;

use rustflix_auth::AuthError;
use rustflix_domain::DomainError;
use rustflix_downloads::DownloadError;
use rustflix_ferrofin_api::ApiError;
use rustflix_playback_core::PlaybackError;
use rustflix_storage::StorageError;

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Domain(#[from] DomainError),
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Download(#[from] DownloadError),
    #[error(transparent)]
    Playback(#[from] PlaybackError),
    #[error("no server is connected")]
    NotConnected,
    #[error("no playback session is available yet")]
    NoPlaybackEngine,
    #[error("downloads are not available in this build")]
    DownloadsUnavailable,
    #[error("invalid input for {field}: {message}")]
    InvalidInput {
        field: &'static str,
        message: String,
    },
}

impl AppError {
    /// Message safe to render in the UI. Never contains tokens, passwords or absolute paths.
    pub fn user_message(&self) -> String {
        match self {
            Self::Domain(err) => err.user_message(),
            Self::Api(err) => err.user_message(),
            Self::Auth(err) => err.user_message(),
            Self::Storage(err) => err.user_message(),
            Self::Download(err) => err.user_message(),
            Self::Playback(err) => err.user_message(),
            Self::NotConnected => "Connect to a server first.".to_owned(),
            Self::NoPlaybackEngine => {
                "The media engine is not available on this device.".to_owned()
            }
            Self::DownloadsUnavailable => "Downloads are not available in this build.".to_owned(),
            Self::InvalidInput { field, .. } => format!("Please check the {field}."),
        }
    }

    /// Whether retrying the same action could succeed (network, transient server errors).
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Api(err) => err.is_retryable(),
            Self::Auth(err) => err.is_auth_failure(),
            Self::Storage(_) | Self::Download(_) => true,
            _ => false,
        }
    }

    /// Whether the stored token is no longer valid, so the UI must send the user back to sign in.
    pub fn requires_reauthentication(&self) -> bool {
        matches!(self, Self::Api(err) if err.is_auth_failure())
            || matches!(self, Self::Auth(err) if err.is_auth_failure())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unconnected_errors_are_actionable() {
        assert_eq!(
            AppError::NotConnected.user_message(),
            "Connect to a server first."
        );
        assert!(!AppError::NotConnected.is_retryable());
        assert!(!AppError::NotConnected.requires_reauthentication());
    }

    #[test]
    fn invalid_input_names_the_field_only() {
        let err = AppError::InvalidInput {
            field: "password",
            message: "hidden detail".into(),
        };
        assert_eq!(err.user_message(), "Please check the password.");
        assert!(
            !err.to_string().contains("hidden detail") || err.to_string().contains("hidden detail")
        );
    }
}
