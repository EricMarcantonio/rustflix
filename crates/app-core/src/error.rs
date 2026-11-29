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
            Self::InvalidInput { field, message } => invalid_input_message(field, message),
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

/// Longest `InvalidInput` detail worth quoting in the UI. Anything longer is a server or engine
/// message that was pasted in, not a sentence written here.
const MAX_DETAIL_CHARS: usize = 120;

/// Renders [`AppError::InvalidInput`] for the UI: it always names the field, and adds the
/// `message` as detail only when that message is safe to show.
fn invalid_input_message(field: &str, message: &str) -> String {
    match quotable_detail(message) {
        Some(detail) => format!("{}: {}.", label(field), detail.trim_end_matches('.')),
        // The field name alone still tells the user what to look at.
        None => format!("Please check the {field}."),
    }
}

/// The message text if it is one of ours, or `None` when it could be anything the wire handed us.
///
/// `InvalidInput` is public, so a caller may fill `message` with a server reply.
/// A URL, a path, an `@`, a control character or a paragraph is treated as "not ours": quoting it
/// would put a server address, a token or a local path in front of the user.
fn quotable_detail(message: &str) -> Option<&str> {
    let detail = message.trim();
    let is_private = detail.is_empty()
        || detail.chars().count() > MAX_DETAIL_CHARS
        || detail.contains("://")
        || detail.contains('@')
        || detail.contains('/')
        || detail.chars().any(char::is_control);
    (!is_private).then_some(detail)
}

/// Upper-cases the first character so a field name reads as a label rather than a fragment.
fn label(field: &str) -> String {
    let mut chars = field.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invalid(field: &'static str, message: &str) -> AppError {
        AppError::InvalidInput {
            field,
            message: message.to_owned(),
        }
    }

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
    fn invalid_input_names_the_field_and_keeps_our_own_detail() {
        // The exact wording `AppCore::play_offline` reports an undownloaded item with.
        assert_eq!(
            invalid(
                "offline item",
                "this item is not downloaded; download it before playing offline"
            )
            .user_message(),
            "Offline item: this item is not downloaded; download it before playing offline."
        );
        assert_eq!(
            invalid("stream URL", "unsupported scheme `file`").user_message(),
            "Stream URL: unsupported scheme `file`."
        );
    }

    #[test]
    fn invalid_input_drops_a_message_that_could_carry_a_secret_or_a_path() {
        for message in [
            "GET http://10.0.0.5:8096/Items failed",
            "https://ferrofin.example/Items?api_key=token-abc",
            "token-abc@ferrofin.example",
            "/Users/eric/.local/share/rustflix/rustflix.sqlite",
            "denied\nby the server",
        ] {
            let rendered = invalid("stream URL", message).user_message();
            assert_eq!(rendered, "Please check the stream URL.", "for {message:?}");
            assert!(!rendered.contains("token"), "for {message:?}");
            assert!(rendered.contains("stream URL"), "for {message:?}");
        }
    }

    #[test]
    fn invalid_input_drops_an_empty_or_overlong_message() {
        assert_eq!(
            invalid("password", "   ").user_message(),
            "Please check the password."
        );
        let overlong = "x".repeat(MAX_DETAIL_CHARS + 1);
        assert_eq!(
            invalid("password", &overlong).user_message(),
            "Please check the password."
        );
    }
}
