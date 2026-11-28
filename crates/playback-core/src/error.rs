//! Playback errors.

use rustflix_domain::PlaybackState;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PlaybackError {
    #[error("no playback session is active")]
    NotPlaying,
    #[error("playback cannot go from {from} to {to}")]
    IllegalTransition { from: String, to: String },
    #[error("no compatible playback mode for media source `{source_id}`")]
    NoCompatibleSource { source_id: String },
    #[error("the playback engine is unavailable: {reason}")]
    EngineUnavailable { reason: String },
    #[error("the playback engine rejected the command: {reason}")]
    CommandRejected { reason: String },
    #[error("server session reporting failed: {reason}")]
    ReportFailed { reason: String },
    #[error("invalid seek target {requested_ticks} ticks (duration {duration_ticks:?})")]
    InvalidSeek {
        requested_ticks: i64,
        duration_ticks: Option<i64>,
    },
}

impl PlaybackError {
    pub fn illegal(from: &PlaybackState, to: &PlaybackState) -> Self {
        Self::IllegalTransition {
            from: from.label().to_owned(),
            to: to.label().to_owned(),
        }
    }

    /// Message safe for the UI; contains no URLs or tokens.
    pub fn user_message(&self) -> String {
        match self {
            Self::NotPlaying => "Nothing is playing right now.".to_owned(),
            Self::IllegalTransition { .. } => {
                "That playback action is not available yet.".to_owned()
            }
            Self::NoCompatibleSource { .. } => {
                "The server did not offer a stream this device can play.".to_owned()
            }
            Self::EngineUnavailable { .. } => "The media engine could not be started.".to_owned(),
            Self::CommandRejected { .. } => "The media engine refused that action.".to_owned(),
            Self::ReportFailed { .. } => {
                "Playback progress could not be reported to the server.".to_owned()
            }
            Self::InvalidSeek { .. } => "That position is outside the media.".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_safe_and_specific() {
        let err = PlaybackError::illegal(&PlaybackState::Idle, &PlaybackState::Playing);
        assert!(err.to_string().contains("idle"));
        assert_eq!(
            err.user_message(),
            "That playback action is not available yet."
        );
        let unavailable = PlaybackError::EngineUnavailable {
            reason: "libmpv missing".into(),
        };
        assert!(!unavailable.user_message().contains("libmpv"));
    }
}
