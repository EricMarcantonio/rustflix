//! Database handle: one connection, migrated on open, WAL mode for concurrent readers.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::Connection;

use crate::error::StorageError;
use crate::migrations;

/// `rusqlite::Error` from `Connection::open` wraps an IO failure; keep it inspectable as IO.
fn io_error(err: rusqlite::Error) -> std::io::Error {
    match err {
        rusqlite::Error::SqliteFailure(_, message) => {
            std::io::Error::other(message.unwrap_or_else(|| "cannot open database".to_owned()))
        }
        other => std::io::Error::other(other.to_string()),
    }
}

/// A migrated SQLite database. Cloneable handle; the connection is behind a mutex because
/// `rusqlite` connections are not `Sync`. Callers keep transactions short.
#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    location: String,
}

impl std::fmt::Debug for Database {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Database")
            .field("location", &self.location)
            .finish_non_exhaustive()
    }
}

impl Database {
    /// Opens (creating parent directories) and migrates the database at `path`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| StorageError::io(parent.display().to_string(), err))?;
        }
        let conn = Connection::open(path)
            .map_err(|err| StorageError::io(path.display().to_string(), io_error(err)))?;
        let db = Self::from_connection(conn, path.display().to_string())?;
        Ok(db)
    }

    /// In-memory database for tests.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn, ":memory:".to_owned())
    }

    fn from_connection(mut conn: Connection, location: String) -> Result<Self, StorageError> {
        conn.pragma_update(None, "journal_mode", "WAL").ok();
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrations::apply(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            location,
        })
    }

    /// Locks the connection. A poisoned mutex is reported instead of panicking.
    pub fn connection(&self) -> Result<MutexGuard<'_, Connection>, StorageError> {
        self.conn.lock().map_err(|_| StorageError::Corrupt {
            entity: "database",
            message: "connection mutex poisoned".to_owned(),
        })
    }

    pub fn location(&self) -> &str {
        &self.location
    }

    pub fn schema_version(&self) -> Result<u32, StorageError> {
        let conn = self.connection()?;
        Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_migrates_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nsted/app.sqlite");
        let db = Database::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), migrations::latest_version());
        drop(db);

        // Reopening an existing database must not re-run migrations.
        let db = Database::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), migrations::latest_version());
        let conn = db.connection().unwrap();
        let tables: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name IN
                 ('server_profiles','libraries','media_items','download_jobs','offline_media','user_settings','artwork_cache')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tables, 7);
    }

    #[test]
    fn wal_mode_is_enabled_for_file_databases() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path().join("app.sqlite")).unwrap();
        let conn = db.connection().unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
    }
}
