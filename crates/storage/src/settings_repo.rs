//! Typed key/value settings.

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::db::Database;
use crate::error::StorageError;

/// Well-known setting keys. Unknown keys are allowed for forward compatibility.
pub mod keys {
    pub const PLAYBACK_AUTO_PLAY_NEXT: &str = "playback.auto_play_next";
    pub const PLAYBACK_PREFERRED_AUDIO_LANGUAGE: &str = "playback.audio_language";
    pub const PLAYBACK_PREFERRED_SUBTITLE_LANGUAGE: &str = "playback.subtitle_language";
    pub const PLAYBACK_SUBTITLE_MODE: &str = "playback.subtitle_mode";
    pub const APPEARANCE_THEME: &str = "appearance.theme";
    pub const APPEARANCE_REDUCED_MOTION: &str = "appearance.reduced_motion";
    pub const STORAGE_DOWNLOAD_DIR: &str = "storage.download_dir";
    pub const STORAGE_MAX_CACHE_BYTES: &str = "storage.max_cache_bytes";
    pub const STORAGE_MAX_ARTWORK_BYTES: &str = "storage.max_artwork_bytes";
    pub const BEHAVIOUR_SKIP_INTRO: &str = "behaviour.skip_intro";
}

#[derive(Clone, Debug)]
pub struct SettingsRepo {
    db: Database,
}

impl SettingsRepo {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn set<T: Serialize>(&self, key: &str, value: &T) -> Result<(), StorageError> {
        let encoded = serde_json::to_string(value).map_err(|err| StorageError::Invalid {
            field: "setting",
            message: err.to_string(),
        })?;
        let conn = self.db.connection()?;
        conn.execute(
            "INSERT INTO user_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![key, encoded],
        )?;
        Ok(())
    }

    /// Returns `Ok(None)` when unset. A stored value that no longer decodes is reported as
    /// `Invalid` so the caller can fall back explicitly rather than silently.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, StorageError> {
        let raw: Option<String> = {
            let conn = self.db.connection()?;
            let mut stmt = conn.prepare("SELECT value FROM user_settings WHERE key = ?1")?;
            let mut rows = stmt.query([key])?;
            match rows.next()? {
                Some(row) => Some(row.get(0)?),
                None => None,
            }
        };
        match raw {
            None => Ok(None),
            Some(raw) => {
                serde_json::from_str(&raw)
                    .map(Some)
                    .map_err(|err| StorageError::Invalid {
                        field: "setting",
                        message: err.to_string(),
                    })
            }
        }
    }

    pub fn get_or<T: DeserializeOwned>(&self, key: &str, default: T) -> Result<T, StorageError> {
        Ok(self.get(key)?.unwrap_or(default))
    }

    pub fn remove(&self, key: &str) -> Result<bool, StorageError> {
        let conn = self.db.connection()?;
        Ok(conn.execute("DELETE FROM user_settings WHERE key = ?1", [key])? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_overwrite() {
        let db = Database::open_in_memory().unwrap();
        let repo = SettingsRepo::new(db);
        assert_eq!(
            repo.get::<bool>(keys::APPEARANCE_REDUCED_MOTION).unwrap(),
            None
        );
        assert!(!repo.get_or(keys::APPEARANCE_REDUCED_MOTION, false).unwrap());

        repo.set(keys::APPEARANCE_REDUCED_MOTION, &true).unwrap();
        assert_eq!(
            repo.get::<bool>(keys::APPEARANCE_REDUCED_MOTION).unwrap(),
            Some(true)
        );
        repo.set(keys::APPEARANCE_REDUCED_MOTION, &false).unwrap();
        assert_eq!(
            repo.get::<bool>(keys::APPEARANCE_REDUCED_MOTION).unwrap(),
            Some(false)
        );

        repo.set(keys::STORAGE_MAX_CACHE_BYTES, &(8_u64 * 1024 * 1024))
            .unwrap();
        assert_eq!(
            repo.get::<u64>(keys::STORAGE_MAX_CACHE_BYTES).unwrap(),
            Some(8 * 1024 * 1024)
        );
        assert!(repo.remove(keys::STORAGE_MAX_CACHE_BYTES).unwrap());
        assert!(!repo.remove(keys::STORAGE_MAX_CACHE_BYTES).unwrap());
    }

    #[test]
    fn type_mismatch_is_reported_not_guessed() {
        let db = Database::open_in_memory().unwrap();
        let repo = SettingsRepo::new(db);
        repo.set(keys::PLAYBACK_AUTO_PLAY_NEXT, &"not-a-bool")
            .unwrap();
        assert!(matches!(
            repo.get::<bool>(keys::PLAYBACK_AUTO_PLAY_NEXT),
            Err(StorageError::Invalid { .. })
        ));
    }
}
