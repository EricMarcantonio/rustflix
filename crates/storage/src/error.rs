//! Storage errors. Every variant keeps the underlying cause accessible.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("filesystem error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("schema migration {version} failed: {message}")]
    Migration { version: u32, message: String },
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },
    #[error("stored data is corrupt for {entity}: {message}")]
    Corrupt {
        entity: &'static str,
        message: String,
    },
    #[error("invalid value for {field}: {message}")]
    Invalid {
        field: &'static str,
        message: String,
    },
}

impl StorageError {
    pub fn io(path: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    /// Message safe to render in the UI; carries no file paths or SQL text.
    pub fn user_message(&self) -> String {
        match self {
            Self::Sqlite(_) | Self::Migration { .. } | Self::Corrupt { .. } => {
                "The local library database could not be read. Try clearing the app cache."
                    .to_owned()
            }
            Self::Io { .. } => "The app could not write to its data directory.".to_owned(),
            Self::NotFound { .. } => "That item is no longer available locally.".to_owned(),
            Self::Invalid { .. } => "A stored setting is invalid.".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_messages_do_not_leak_paths() {
        let err = StorageError::io(
            "/Users/secret/place/db.sqlite",
            std::io::Error::other("boom"),
        );
        assert!(!err.user_message().contains("secret"));
        assert!(err.to_string().contains("db.sqlite"));
    }
}
