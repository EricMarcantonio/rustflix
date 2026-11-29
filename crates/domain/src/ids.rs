//! Server-side identifier newtypes.
//!
//! These are transparent wrappers so a `UserId` can never be passed where an `ItemId` is
//! expected, while serialising as the plain string the API uses.

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Wraps a server identifier (no validation: ids are opaque to the client).
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }

            pub fn into_inner(self) -> String {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

string_id! {
    /// Identifier of a library view (`/Users/{userId}/Views`).
    ItemId
}
string_id! {
    /// Identifier of a user's library view.
    LibraryId
}
string_id! {
    /// Server user identifier.
    UserId
}

/// Identifier of a saved server profile (client-generated).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ServerId(pub Uuid);

impl ServerId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for ServerId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ServerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl From<Uuid> for ServerId {
    fn from(value: Uuid) -> Self {
        Self(value)
    }
}

/// Identifier of a download job (client-generated, also used as the file-name prefix).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(pub Uuid);

impl JobId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }

    pub fn as_uuid(&self) -> Uuid {
        self.0
    }
}

impl Default for JobId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl From<Uuid> for JobId {
    fn from(value: Uuid) -> Self {
        Self(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_ids_are_transparent_in_json() {
        let id = ItemId::new("abc");
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"abc\"");
        let back: ItemId = serde_json::from_str("\"abc\"").unwrap();
        assert_eq!(back, id);
        assert_eq!(id.to_string(), "abc");
    }

    #[test]
    fn uuid_ids_round_trip() {
        let server = ServerId::new();
        let json = serde_json::to_string(&server).unwrap();
        assert_eq!(serde_json::from_str::<ServerId>(&json).unwrap(), server);
        assert_ne!(JobId::new(), JobId::new());
    }

    #[test]
    fn ids_expose_their_inner_value_and_defaults() {
        let id = LibraryId::from("lib");
        assert_eq!(id.as_str(), "lib");
        assert_eq!(id.as_ref(), "lib");
        assert_eq!(id.clone().into_inner(), "lib");
        assert_eq!(LibraryId::from(String::from("lib")), id);

        let job = JobId::default();
        assert_eq!(JobId::from(job.as_uuid()), job);

        let server = ServerId::new();
        assert_eq!(ServerId::from(server.0), server);
        assert_eq!(server.to_string(), server.0.to_string());
    }
}
