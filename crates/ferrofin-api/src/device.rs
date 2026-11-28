//! Client identity sent on every request.
//!
//! Jellyfin-compatible servers identify a client through the `Authorization` header using the
//! `MediaBrowser` scheme:
//!
//! ```text
//! Authorization: MediaBrowser Client="RustFlix", Device="MacBook", DeviceId="uuid", Version="0.1.0", Token="…"
//! ```
//!
//! Ferrofin (and Jellyfin 12) only accept this header form and the `ApiKey` query parameter by
//! default; the Emby-era `X-Emby-Authorization` header and bare `X-Emby-Token` are refused
//! unless the server opts into `EnableLegacyAuthorization`. Sources are recorded in
//! `crates/ferrofin-api/ENDPOINTS.md`.

use std::fmt;

use crate::secrets::ApiToken;

/// Stable per-installation client identity. The `device_id` must survive restarts: the server
/// uses it to tie sessions to a device, so a new uuid on every launch litters the server's
/// session list.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub client: String,
    pub device_name: String,
    pub device_id: String,
    pub version: String,
}

impl DeviceInfo {
    pub fn new(
        client: impl Into<String>,
        device_name: impl Into<String>,
        device_id: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            client: client.into(),
            device_name: device_name.into(),
            device_id: device_id.into(),
            version: version.into(),
        }
    }

    /// Builds the `Authorization` header value, optionally with a token.
    ///
    /// Header-unsafe characters are stripped from the identity fields so a device name cannot
    /// break the header or inject another field.
    pub fn authorization_header(&self, token: Option<&ApiToken>) -> String {
        let mut value = format!(
            "MediaBrowser Client=\"{}\", Device=\"{}\", DeviceId=\"{}\", Version=\"{}\"",
            escape(&self.client),
            escape(&self.device_name),
            escape(&self.device_id),
            escape(&self.version),
        );
        if let Some(token) = token {
            value.push_str(", Token=\"");
            value.push_str(&escape(token.expose_secret()));
            value.push('"');
        }
        value
    }

    /// `User-Agent` value: `RustFlix/0.1.0 (Device)`.
    pub fn user_agent(&self) -> String {
        let mut agent = format!("{}/{}", self.client, self.version);
        if !self.device_name.trim().is_empty() {
            agent.push_str(" (");
            agent.push_str(self.device_name.trim());
            agent.push(')');
        }
        agent
    }
}

impl fmt::Debug for DeviceInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceInfo")
            .field("client", &self.client)
            .field("device_name", &self.device_name)
            .field("device_id", &self.device_id)
            .field("version", &self.version)
            .finish()
    }
}

impl Default for DeviceInfo {
    fn default() -> Self {
        Self::new("RustFlix", "Desktop", "rustflix-unknown-device", "0.1.0")
    }
}

/// Drops characters that would terminate the header value or start a new field.
fn escape(value: &str) -> String {
    value
        .chars()
        .filter(|c| !matches!(c, '"' | '\\' | ',' | '\r' | '\n'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_carries_identity_and_optional_token() {
        let device = DeviceInfo::new("RustFlix", "MacBook", "device-1", "0.1.0");
        assert_eq!(
            device.authorization_header(None),
            "MediaBrowser Client=\"RustFlix\", Device=\"MacBook\", DeviceId=\"device-1\", Version=\"0.1.0\""
        );
        let with_token = device.authorization_header(Some(&ApiToken::new("tok")));
        assert!(with_token.ends_with(", Token=\"tok\""));
        assert_eq!(device.user_agent(), "RustFlix/0.1.0 (MacBook)");
    }

    #[test]
    fn header_injection_attempts_are_stripped() {
        let device = DeviceInfo::new(
            "Bad\"Client, Token=\"evil",
            "Dev\r\nX-Injected: 1",
            "id",
            "1",
        );
        let header = device.authorization_header(Some(&ApiToken::new("tok")));
        // Exactly one `Token="…"` field survives: the one this client adds.
        assert_eq!(header.matches("Token=\"").count(), 1);
        // No CR/LF can survive, so nothing can start a second header line.
        assert!(!header.contains('\r'));
        assert!(!header.contains('\n'));
        // Quotes are stripped, so the five fields stay five quoted values and the injected
        // `, Token="evil` ends up inside the `Device` value instead of becoming a field.
        assert_eq!(header.matches('"').count(), 10);
        assert_eq!(header.split(", ").count(), 5);
    }

    #[test]
    fn default_device_identity_is_stable() {
        let device = DeviceInfo::default();
        assert_eq!(device.client, "RustFlix");
        assert_eq!(device.user_agent(), "RustFlix/0.1.0 (Desktop)");
        assert!(!format!("{device:?}").is_empty());
    }
}
