//! Domain-level validation errors.
//!
//! Transport, storage and playback crates have their own error enums; this one only covers
//! invariants the domain itself enforces (bad identifiers, invalid URLs, impossible state
//! transitions that the domain owns).

use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DomainError {
    #[error("invalid server URL: {reason}")]
    InvalidServerUrl { reason: String },
    #[error("server URL must use http or https, got `{scheme}`")]
    UnsupportedScheme { scheme: String },
    #[error("insecure HTTP server URLs require explicit acknowledgement")]
    InsecureHttpNotAcknowledged,
    #[error("empty value for {field}")]
    Empty { field: &'static str },
    #[error("invalid state transition: {from} -> {to}")]
    InvalidTransition {
        from: &'static str,
        to: &'static str,
    },
    #[error("{0}")]
    Invalid(String),
}

impl DomainError {
    /// Message safe to show in the UI (never contains credentials or server tokens).
    pub fn user_message(&self) -> String {
        match self {
            Self::InvalidServerUrl { .. } => {
                "That server address is not a valid URL. Include http:// or https://.".to_owned()
            }
            Self::UnsupportedScheme { .. } => {
                "Only http:// and https:// server addresses are supported.".to_owned()
            }
            Self::InsecureHttpNotAcknowledged => {
                "This server uses an unencrypted connection. Confirm that you trust it.".to_owned()
            }
            Self::Empty { .. } => "A required value is missing.".to_owned(),
            Self::InvalidTransition { .. } => "That action is not possible right now.".to_owned(),
            Self::Invalid(message) => message.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_messages_do_not_leak_internal_detail() {
        let err = DomainError::InvalidServerUrl {
            reason: "relative URL without a base".into(),
        };
        assert!(!err.user_message().contains("relative"));
        assert!(err.user_message().contains("http"));
    }
}
