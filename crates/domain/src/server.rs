//! Server identity, discovery information and saved profiles.

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::DomainError;
use crate::ids::{ServerId, UserId};

/// Response of the server's public system-info endpoint.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub server_id: Option<String>,
    pub operating_system: Option<String>,
}

impl ServerInfo {
    /// Short `name version` label for the connection screen.
    pub fn display_label(&self) -> String {
        let name = self.name.trim();
        let version = self.version.trim();
        match (name.is_empty(), version.is_empty()) {
            (false, false) => format!("{name} {version}"),
            (false, true) => name.to_owned(),
            (true, false) => version.to_owned(),
            (true, true) => "Unknown server".to_owned(),
        }
    }
}

/// A saved server + user pairing. Secrets are deliberately absent: the access token lives in the
/// credential store, keyed by [`ServerProfile::id`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerProfile {
    pub id: ServerId,
    pub name: String,
    /// Base URL without a trailing slash.
    pub base_url: Url,
    pub user_id: Option<UserId>,
    pub user_name: Option<String>,
    /// The user explicitly accepted an unencrypted `http://` connection to this server.
    pub insecure_http_ack: bool,
    pub last_connected_unix: Option<i64>,
}

impl ServerProfile {
    /// Parses and normalises a user-entered server address.
    ///
    /// Rejects non-HTTP(S) schemes, embedded credentials, and URLs with a query or fragment.
    /// Plain HTTP requires `insecure_http_ack`, so a token can never be sent over cleartext
    /// without an explicit user decision.
    pub fn from_url_str(raw: &str, insecure_http_ack: bool) -> Result<Url, DomainError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(DomainError::Empty {
                field: "server URL",
            });
        }
        let candidate = if trimmed.contains("://") {
            trimmed.to_owned()
        } else {
            format!("http://{trimmed}")
        };
        let url = Url::parse(&candidate).map_err(|err| DomainError::InvalidServerUrl {
            reason: err.to_string(),
        })?;
        match url.scheme() {
            "https" => {}
            "http" => {
                if !insecure_http_ack {
                    return Err(DomainError::InsecureHttpNotAcknowledged);
                }
            }
            other => {
                return Err(DomainError::UnsupportedScheme {
                    scheme: other.to_owned(),
                })
            }
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(DomainError::Invalid(
                "server URLs must not embed credentials".to_owned(),
            ));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(DomainError::Invalid(
                "server URLs must not contain a query or fragment".to_owned(),
            ));
        }
        if url.host_str().is_none() {
            return Err(DomainError::InvalidServerUrl {
                reason: "missing host".to_owned(),
            });
        }
        let mut normalised = url;
        if !normalised.path().ends_with('/') {
            let path = format!("{}/", normalised.path());
            normalised.set_path(&path);
        }
        Ok(normalised)
    }

    pub fn new(
        name: impl Into<String>,
        base_url: Url,
        insecure_http_ack: bool,
    ) -> Result<Self, DomainError> {
        if base_url.scheme() == "http" && !insecure_http_ack {
            return Err(DomainError::InsecureHttpNotAcknowledged);
        }
        let name = name.into();
        let name = if name.trim().is_empty() {
            base_url.host_str().unwrap_or("Server").to_owned()
        } else {
            name.trim().to_owned()
        };
        Ok(Self {
            id: ServerId::new(),
            name,
            base_url,
            user_id: None,
            user_name: None,
            insecure_http_ack,
            last_connected_unix: None,
        })
    }

    /// Joins a relative API path onto the base URL (`/System/Info/Public` etc.).
    pub fn join(&self, path: &str) -> Result<Url, DomainError> {
        self.base_url
            .join(path.trim_start_matches('/'))
            .map_err(|err| DomainError::InvalidServerUrl {
                reason: err.to_string(),
            })
    }

    pub fn is_insecure(&self) -> bool {
        self.base_url.scheme() == "http"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_normalisation_and_validation() {
        assert!(ServerProfile::from_url_str("https://media.example.com", false).is_ok());
        assert_eq!(
            ServerProfile::from_url_str("http://192.168.1.5:8096", false).unwrap_err(),
            DomainError::InsecureHttpNotAcknowledged
        );
        let url =
            ServerProfile::from_url_str("  http://192.168.1.5:8096/jellyfin  ", true).unwrap();
        assert_eq!(url.as_str(), "http://192.168.1.5:8096/jellyfin/");
        assert!(matches!(
            ServerProfile::from_url_str("ftp://media.local", true).unwrap_err(),
            DomainError::UnsupportedScheme { .. }
        ));
        assert!(ServerProfile::from_url_str("https://user:pass@media.local", false).is_err());
        assert!(ServerProfile::from_url_str("   ", false).is_err());
    }

    #[test]
    fn profile_names_fall_back_to_host() {
        let url = ServerProfile::from_url_str("https://media.example.com", false).unwrap();
        let profile = ServerProfile::new("   ", url.clone(), false).unwrap();
        assert_eq!(profile.name, "media.example.com");
        assert!(!profile.is_insecure());
        assert_eq!(
            profile.join("/System/Info/Public").unwrap().as_str(),
            "https://media.example.com/System/Info/Public"
        );
    }

    #[test]
    fn server_info_label() {
        let info = ServerInfo {
            name: "Ferrofin".into(),
            version: "10.9.0".into(),
            ..ServerInfo::default()
        };
        assert_eq!(info.display_label(), "Ferrofin 10.9.0");
        assert_eq!(ServerInfo::default().display_label(), "Unknown server");
    }
}
