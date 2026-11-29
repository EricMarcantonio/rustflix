//! One explicit error type for every download operation.
//!
//! Rules carried over from `docs/ARCHITECTURE.md` §3.3:
//!
//! * no `unwrap` on IO/network paths,
//! * every variant keeps its cause (`#[source]` or the raw header value),
//! * [`DownloadError::user_message`] is safe to show in the UI and never contains a token or a
//!   URL query string, because URLs are redacted before they reach an error value.

use std::io;
use std::path::PathBuf;

use rustflix_domain::{DownloadState, JobId};
use thiserror::Error;

/// Failure of a single transfer, of the queue, or of the persistence boundary.
#[derive(Debug, Error)]
pub enum DownloadError {
    /// Filesystem operation failed. `path` is always a path the manager owns.
    #[error("i/o error on {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    /// The server answered with an unexpected status code.
    #[error("server returned HTTP {status} for {url}")]
    HttpStatus { status: u16, url: String },

    /// A `Content-Range` header was present but could not be trusted.
    #[error("malformed Content-Range `{value}`: {reason}")]
    MalformedRange { value: String, reason: String },

    /// The final byte count does not match the length advertised by the server or the caller.
    #[error("expected {expected} bytes but transferred {actual}")]
    SizeMismatch { expected: u64, actual: u64 },

    /// The transfer was cancelled through [`crate::cancel::CancelToken`].
    #[error("download cancelled")]
    Cancelled,

    /// Free space would fall below the configured margin.
    #[error(
        "not enough free space in {}: need {needed} bytes, {available} available, margin {margin}",
        dir.display()
    )]
    SpaceExhausted {
        dir: PathBuf,
        needed: u64,
        available: u64,
        margin: u64,
    },

    /// The peer sent more data than it announced; the local file is not extended past the
    /// advertised length.
    #[error("server sent more than the expected {expected} bytes (read {actual})")]
    TooLarge { expected: u64, actual: u64 },

    /// Requested rendition is outside MVP scope (see `docs/DOWNLOADS.md`).
    #[error("download source `{rendition}` is not supported in this milestone")]
    UnsupportedSource { rendition: String },

    /// The manager has no job with this identifier.
    #[error("unknown download job {job_id}")]
    UnknownJob { job_id: JobId },

    /// A caller asked for a state change the queue does not allow (see [`crate::state`]).
    #[error(
        "illegal download state transition: {} -> {}",
        from.as_str(),
        to.as_str()
    )]
    InvalidTransition {
        from: DownloadState,
        to: DownloadState,
    },

    /// Persistence (a [`crate::manager::DownloadStore`] implementation) failed.
    #[error("download store failure: {message}")]
    Store { message: String },

    /// Invalid manager or transfer configuration.
    #[error("invalid download configuration: {message}")]
    Configuration { message: String },

    /// Transport-level failure (connect, TLS, body read). The URL is redacted.
    #[error("request to {url} failed: {source}")]
    Http {
        url: String,
        #[source]
        source: reqwest::Error,
    },
}

impl DownloadError {
    /// Build an [`DownloadError::Io`] without losing the failing path.
    pub fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    /// Build an [`DownloadError::HttpStatus`] from a redacted URL.
    pub fn http_status(status: u16, redacted_url: impl Into<String>) -> Self {
        Self::HttpStatus {
            status,
            url: redacted_url.into(),
        }
    }

    /// Build an [`DownloadError::Store`] from a store's own message.
    pub fn store(message: impl Into<String>) -> Self {
        Self::Store {
            message: message.into(),
        }
    }

    /// Build an [`DownloadError::Configuration`].
    pub fn configuration(message: impl Into<String>) -> Self {
        Self::Configuration {
            message: message.into(),
        }
    }

    /// Whether re-queuing the same job can plausibly succeed without user action.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Io { .. } | Self::SizeMismatch { .. } | Self::MalformedRange { .. } => true,
            Self::Http { .. } => true,
            Self::HttpStatus { status, .. } => {
                matches!(*status, 408 | 429 | 500..=599)
            }
            Self::Cancelled
            | Self::SpaceExhausted { .. }
            | Self::TooLarge { .. }
            | Self::UnsupportedSource { .. }
            | Self::UnknownJob { .. }
            | Self::InvalidTransition { .. }
            | Self::Store { .. }
            | Self::Configuration { .. } => false,
        }
    }

    /// Short, credential-free text for the UI.
    pub fn user_message(&self) -> String {
        match self {
            Self::Io { .. } => "The downloaded file could not be written to disk.".to_owned(),
            Self::HttpStatus { status, .. } => match status {
                401 | 403 => "The server refused the download. Sign in again.".to_owned(),
                404 => "The server no longer has this item.".to_owned(),
                500..=599 => "The server could not serve the download right now.".to_owned(),
                _ => "The server rejected the download request.".to_owned(),
            },
            Self::MalformedRange { .. } | Self::SizeMismatch { .. } => {
                "The download was incomplete. Try downloading again.".to_owned()
            }
            Self::Cancelled => "Download cancelled.".to_owned(),
            Self::SpaceExhausted { .. } => {
                "There is not enough free space to store this download.".to_owned()
            }
            Self::TooLarge { .. } => "The server sent more data than announced.".to_owned(),
            Self::UnsupportedSource { .. } => {
                "Only original-file downloads are supported in this version.".to_owned()
            }
            Self::UnknownJob { .. } => "That download is no longer in the queue.".to_owned(),
            Self::InvalidTransition { .. } => {
                "The download is not in a state where that is possible.".to_owned()
            }
            Self::Store { .. } => "The download state could not be saved.".to_owned(),
            Self::Configuration { .. } => "Downloads are not configured correctly.".to_owned(),
            Self::Http { source, .. } => {
                if source.is_timeout() {
                    "The download timed out. Retry when the connection is stable.".to_owned()
                } else if source.is_connect() {
                    "The server could not be reached for the download.".to_owned()
                } else {
                    "The download was interrupted. Retry to resume it.".to_owned()
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error as _;

    #[test]
    fn user_messages_leak_no_paths_or_urls() {
        let err = DownloadError::http_status(404, "https://example.test/Items/1/Download");
        assert!(!err.user_message().contains("example.test"));
        assert!(err.user_message().contains("no longer"));

        let err = DownloadError::io(
            "/private/var/x.part",
            io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        );
        assert!(!err.user_message().contains("/private"));
        assert!(!err.to_string().contains("token"));
    }

    #[test]
    fn retryability_classifies_status_codes() {
        assert!(DownloadError::http_status(503, "https://s").is_retryable());
        assert!(DownloadError::http_status(429, "https://s").is_retryable());
        assert!(!DownloadError::http_status(403, "https://s").is_retryable());
        assert!(!DownloadError::Cancelled.is_retryable());
        assert!(!DownloadError::SpaceExhausted {
            dir: PathBuf::from("/d"),
            needed: 2,
            available: 1,
            margin: 0
        }
        .is_retryable());
        assert!(DownloadError::SizeMismatch {
            expected: 2,
            actual: 1
        }
        .is_retryable());
    }

    #[test]
    fn illegal_transitions_are_permanent_failures() {
        let err = DownloadError::InvalidTransition {
            from: DownloadState::Completed,
            to: DownloadState::Downloading,
        };
        assert!(!err.is_retryable());
        assert!(err.to_string().contains("completed -> downloading"));
        assert!(!err.user_message().contains("completed"));
    }

    #[test]
    fn io_errors_keep_their_source() {
        let err = DownloadError::io("/tmp/part", io::Error::other("disk gone"));
        let source = err.source().expect("io source retained");
        assert!(source.to_string().contains("disk gone"));
    }
}
