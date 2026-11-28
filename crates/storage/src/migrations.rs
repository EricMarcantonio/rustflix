//! Forward-only, numbered schema migrations tracked with `PRAGMA user_version`.

use crate::error::StorageError;

/// One migration. `version` is 1-based and must be applied in order.
pub struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

/// Ordered migration list. Append only; never edit an applied migration.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "initial schema",
        sql: include_str!("../migrations/0001_initial.sql"),
    },
    Migration {
        version: 2,
        name: "artwork cache index",
        sql: include_str!("../migrations/0002_artwork_cache.sql"),
    },
];

pub fn latest_version() -> u32 {
    MIGRATIONS.last().map(|m| m.version).unwrap_or(0)
}

/// Applies every migration newer than the database's `user_version`, inside one transaction per
/// migration so a failure leaves the previous version intact.
pub fn apply(conn: &mut rusqlite::Connection) -> Result<u32, StorageError> {
    let current: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    for migration in MIGRATIONS.iter().filter(|m| m.version > current) {
        let tx = conn.transaction()?;
        tx.execute_batch(migration.sql)
            .map_err(|err| StorageError::Migration {
                version: migration.version,
                message: err.to_string(),
            })?;
        // `PRAGMA` does not accept bound parameters; the version is a constant from our own table.
        tx.pragma_update(None, "user_version", migration.version)?;
        tx.commit()?;
    }
    let now: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    Ok(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_unique_and_increasing() {
        let mut last = 0;
        for migration in MIGRATIONS {
            assert!(migration.version > last, "migrations must ascend");
            assert!(!migration.sql.trim().is_empty());
            last = migration.version;
        }
        assert_eq!(latest_version(), last);
    }
}
