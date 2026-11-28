//! Transport and protocol errors for the Jellyfin-compatible client.
//!
//! Every variant is deliberately free of secrets: messages are built from status codes,
//! operation names and sanitised server text. No variant ever carries an `Authorization`
//! header, a token or a password, so the whole enum is safe to log and to show in the UI
//! through [`ApiError::user_message`].

use thiserror::Error;

/// Maximum number of characters of a server-supplied message that is kept in an error. Server
/// bodies can be arbitrarily large HTML; keeping a short snippet is enough to debug a failing
/// integration and small enough not to flood a log line.
const MAX_DETAIL_CHARS: usize = 200;

/// Errors produced by [`crate::FerrofinClient`].
#[derive(Debug, Error)]
pub enum ApiError {
    /// The configured base URL cannot be used as an API root.
    #[error("invalid server base URL: {reason}")]
    InvalidBaseUrl { reason: String },

    /// The request did not finish inside the configured timeout.
    #[error("request timed out during {operation}")]
    Timeout { operation: &'static str },

    /// The server could not be reached at all (DNS, TCP, TLS).
    #[error("could not reach the server during {operation}")]
    Connectivity {
        operation: &'static str,
        detail: String,
    },

    /// `401`/`403`: the token is missing, expired or not allowed to do this. Ferrofin answers
    /// `403` for items in libraries the user may not open, so both map here.
    #[error("authentication failed or the access token is no longer valid")]
    Unauthorized,

    /// `404`: the endpoint or the item does not exist on this server.
    #[error("server has no such resource: {path}")]
    NotFound { path: String },

    /// `5xx`: the server accepted the request and failed while handling it.
    #[error("server error {status}: {message}")]
    ServerError { status: u16, message: String },

    /// The response body was not the JSON the contract promises.
    #[error("could not decode {context}")]
    Decode {
        context: &'static str,
        detail: String,
    },

    /// Any other unexpected status code.
    #[error("unexpected HTTP status {status}")]
    Http { status: u16, detail: String },
}

impl ApiError {
    /// Status-coded error for a non-success response.
    ///
    /// `body` is the raw response text; only a short, control-character-free snippet is kept.
    pub(crate) fn from_status(status: u16, path: &str, body: &str) -> Self {
        match status {
            401 | 403 => Self::Unauthorized,
            404 => Self::NotFound {
                path: path.to_owned(),
            },
            // 5xx (and any other status Ferrofin/Jellyfin uses for a handled failure).
            _ if status >= 500 => Self::ServerError {
                status,
                message: sanitise(body),
            },
            _ => Self::Http {
                status,
                detail: sanitise(body),
            },
        }
    }

    pub(crate) fn decode(context: &'static str, detail: String) -> Self {
        Self::Decode {
            context,
            detail: sanitise(&detail),
        }
    }

    /// True when the caller should drop its cached token and ask the user to sign in again.
    pub fn is_auth_failure(&self) -> bool {
        matches!(self, Self::Unauthorized)
    }

    /// True when retrying the same request later has a realistic chance of working.
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::Timeout { .. } | Self::Connectivity { .. } | Self::ServerError { .. }
        )
    }

    /// Message safe to show in the UI: short, actionable, never containing credentials.
    pub fn user_message(&self) -> String {
        match self {
            Self::InvalidBaseUrl { .. } => {
                "That server address cannot be used. Check the URL and try again.".to_owned()
            }
            Self::Timeout { .. } => "The server took too long to answer. Try again.".to_owned(),
            Self::Connectivity { .. } => {
                "Could not reach the server. Check the address and your network.".to_owned()
            }
            Self::Unauthorized => "Your session has expired. Sign in again.".to_owned(),
            Self::NotFound { .. } => "The server does not have that item any more.".to_owned(),
            Self::ServerError { .. } => {
                "The server reported an error. Try again in a moment.".to_owned()
            }
            Self::Decode { .. } => {
                "The server sent an unexpected response. It may not be a compatible server."
                    .to_owned()
            }
            Self::Http { .. } => "The server rejected that request.".to_owned(),
        }
    }
}

/// Collapses a server body (or a transport error's description) into one short line without
/// control characters.
pub(crate) fn sanitise(raw: &str) -> String {
    let collapsed: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = collapsed.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.chars().count() <= MAX_DETAIL_CHARS {
        return trimmed;
    }
    let mut short: String = trimmed.chars().take(MAX_DETAIL_CHARS).collect();
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_mapping_covers_the_contract() {
        assert!(matches!(
            ApiError::from_status(401, "/Items", ""),
            ApiError::Unauthorized
        ));
        assert!(matches!(
            ApiError::from_status(403, "/Items", ""),
            ApiError::Unauthorized
        ));
        match ApiError::from_status(404, "/Items/abc", "") {
            ApiError::NotFound { path } => assert_eq!(path, "/Items/abc"),
            other => panic!("unexpected: {other:?}"),
        }
        match ApiError::from_status(500, "/Items", "  boom\n\tdetails ") {
            ApiError::ServerError { status, message } => {
                assert_eq!(status, 500);
                assert_eq!(message, "boom details");
            }
            other => panic!("unexpected: {other:?}"),
        }
        match ApiError::from_status(418, "/Items", "teapot") {
            ApiError::Http { status, detail } => {
                assert_eq!(status, 418);
                assert_eq!(detail, "teapot");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn long_server_bodies_are_truncated() {
        let body = "x".repeat(MAX_DETAIL_CHARS * 3);
        match ApiError::from_status(503, "/Items", &body) {
            ApiError::ServerError { message, .. } => {
                assert_eq!(message.chars().count(), MAX_DETAIL_CHARS + 1);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn classification_and_user_messages_are_safe() {
        let unauthorized = ApiError::Unauthorized;
        assert!(unauthorized.is_auth_failure());
        assert!(!unauthorized.is_retryable());
        assert!(ApiError::Timeout { operation: "items" }.is_retryable());

        let decode = ApiError::decode("items", "expected value at line 1".to_owned());
        assert!(matches!(decode, ApiError::Decode { .. }));
        assert!(!decode.to_string().contains("expected value at line 1"));

        let messages = [
            ApiError::InvalidBaseUrl {
                reason: "ftp".into(),
            }
            .user_message(),
            ApiError::Connectivity {
                operation: "items",
                detail: "connection refused".into(),
            }
            .user_message(),
            ApiError::NotFound {
                path: "/Items/1".into(),
            }
            .user_message(),
            ApiError::Http {
                status: 418,
                detail: "teapot".into(),
            }
            .user_message(),
        ];
        for message in messages {
            assert!(!message.is_empty());
            assert!(!message.contains("connection refused"));
            assert!(!message.contains("teapot"));
        }
    }

    #[test]
    fn invalid_base_url_messages_never_echo_raw_input() {
        let err = ApiError::InvalidBaseUrl {
            reason: "missing host".into(),
        };
        let rendered = format!("{err} {err:?}");
        assert!(!rendered.contains("token"));
        assert_eq!(
            err.user_message(),
            "That server address cannot be used. Check the URL and try again."
        );
    }
}
