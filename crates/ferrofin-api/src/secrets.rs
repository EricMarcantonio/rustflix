//! Secret newtypes.
//!
//! Two rules hold for everything in this module and are enforced by tests:
//!
//! * `Debug` never prints the secret. `{:?}` of a `ApiToken` or a `Password` shows a fixed
//!   placeholder, so a secret cannot reach a log through an accidental `{:?}`, including when
//!   it is nested inside a struct that derives `Debug`.
//! * The secret is only obtainable through [`ApiToken::expose_secret`] /
//!   [`Password::expose_secret`], which makes every place that touches the raw value
//!   greppable for review.
//!
//! Neither type implements `Serialize`: secrets are only serialised by the credential store,
//! which does so explicitly (see `rustflix-auth`).

use std::fmt;

const REDACTED: &str = "<redacted>";

/// A server access token returned by `POST /Users/AuthenticateByName`.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiToken(String);

impl ApiToken {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The raw token, for the one place that builds an `Authorization` header.
    pub fn expose_secret(&self) -> &str {
        &self.0
    }

    /// True when the token is empty, which is never a usable credential.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for ApiToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ApiToken({REDACTED})")
    }
}

impl From<String> for ApiToken {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for ApiToken {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// A password used exactly once for `POST /Users/AuthenticateByName`.
///
/// It is never persisted, never logged and never included in `Debug` output (ADR-0006). It is
/// dropped as soon as the login request has been built; Rust gives no zeroisation guarantee, so
/// the value may survive in freed memory — the mitigation is that it is never written to disk.
#[derive(Clone, PartialEq, Eq)]
pub struct Password(String);

impl Password {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose_secret(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Password({REDACTED})")
    }
}

impl From<String> for Password {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for Password {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_prints_the_secret() {
        let token = ApiToken::new("super-secret-token");
        let password = Password::new("hunter2");
        let rendered = format!("{token:?} {password:?}");
        assert!(!rendered.contains("super-secret-token"));
        assert!(!rendered.contains("hunter2"));
        assert_eq!(rendered, "ApiToken(<redacted>) Password(<redacted>)");
        assert_eq!(token.expose_secret(), "super-secret-token");
        assert_eq!(password.expose_secret(), "hunter2");
    }

    #[test]
    fn secrets_nested_in_debug_structs_stay_hidden() {
        #[derive(Debug)]
        struct Session {
            token: ApiToken,
            password: Password,
        }
        let session = Session {
            token: ApiToken::from("abc123"),
            password: Password::from("pw"),
        };
        let rendered = format!("{session:?}");
        assert!(!rendered.contains("abc123"));
        assert!(!rendered.contains("pw"));
        // The fields remain reachable through the explicit accessor.
        assert_eq!(session.token.expose_secret(), "abc123");
        assert_eq!(session.password.expose_secret(), "pw");
    }

    #[test]
    fn emptiness_is_detectable_without_exposing_the_value() {
        assert!(ApiToken::new("").is_empty());
        assert!(!ApiToken::new("t").is_empty());
        assert!(Password::new("").is_empty());
        assert!(!Password::new("p").is_empty());
    }
}
