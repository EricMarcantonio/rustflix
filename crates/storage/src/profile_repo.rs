//! Saved server profiles.

use rustflix_domain::{ServerId, ServerProfile, UserId};
use url::Url;

use crate::db::Database;
use crate::error::StorageError;
use crate::rows;

#[derive(Clone, Debug)]
pub struct ServerProfileRepo {
    db: Database,
}

impl ServerProfileRepo {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn upsert(&self, profile: &ServerProfile) -> Result<(), StorageError> {
        let conn = self.db.connection()?;
        conn.execute(
            "INSERT INTO server_profiles
                (id, name, base_url, user_id, user_name, insecure_http_ack, last_connected_unix, created_at_unix)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                base_url = excluded.base_url,
                user_id = excluded.user_id,
                user_name = excluded.user_name,
                insecure_http_ack = excluded.insecure_http_ack,
                last_connected_unix = excluded.last_connected_unix",
            rusqlite::params![
                profile.id.to_string(),
                profile.name,
                profile.base_url.as_str(),
                profile.user_id.as_ref().map(UserId::as_str),
                profile.user_name,
                i64::from(profile.insecure_http_ack),
                profile.last_connected_unix,
                now_unix(),
            ],
        )?;
        Ok(())
    }

    pub fn get(&self, id: ServerId) -> Result<Option<ServerProfile>, StorageError> {
        let conn = self.db.connection()?;
        rows::query_optional(
            &conn,
            "SELECT id, name, base_url, user_id, user_name, insecure_http_ack, last_connected_unix
             FROM server_profiles WHERE id = ?1",
            [id.to_string()],
            read_profile,
        )
    }

    pub fn list(&self) -> Result<Vec<ServerProfile>, StorageError> {
        let conn = self.db.connection()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, base_url, user_id, user_name, insecure_http_ack, last_connected_unix
             FROM server_profiles ORDER BY COALESCE(last_connected_unix, 0) DESC, name ASC",
        )?;
        let profiles = stmt.query_map([], read_profile)?;
        Ok(profiles.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn touch(&self, id: ServerId, now: i64) -> Result<(), StorageError> {
        let conn = self.db.connection()?;
        let changed = conn.execute(
            "UPDATE server_profiles SET last_connected_unix = ?2 WHERE id = ?1",
            rusqlite::params![id.to_string(), now],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound {
                entity: "server profile",
                id: id.to_string(),
            });
        }
        Ok(())
    }

    pub fn delete(&self, id: ServerId) -> Result<bool, StorageError> {
        let conn = self.db.connection()?;
        let id = id.to_string();
        let changed = conn.execute("DELETE FROM server_profiles WHERE id = ?1", [&id])?;
        if changed > 0 {
            conn.execute("DELETE FROM libraries WHERE server_id = ?1", [&id])?;
            conn.execute("DELETE FROM media_items WHERE server_id = ?1", [&id])?;
        }
        Ok(changed > 0)
    }
}

fn read_profile(row: &rusqlite::Row<'_>) -> Result<ServerProfile, rusqlite::Error> {
    // Read the columns in index order so the mapping is checkable against the SELECT above.
    let id: String = row.get(0)?;
    let name = row.get(1)?;
    let base_url: String = row.get(2)?;
    let user_id: Option<String> = row.get(3)?;
    let user_name = row.get(4)?;
    let insecure: i64 = row.get(5)?;
    let last_connected_unix = row.get(6)?;
    Ok(ServerProfile {
        // Profile ids are always written by `upsert` from a UUID; a corrupt value surfaces as a
        // decoding error rather than a panic.
        id: ServerId(uuid::Uuid::parse_str(&id).map_err(|err| text_conversion_error(0, err))?),
        name,
        base_url: Url::parse(&base_url).map_err(|err| text_conversion_error(2, err))?,
        user_id: user_id.map(UserId::new),
        user_name,
        insecure_http_ack: insecure != 0,
        last_connected_unix,
    })
}

/// Reports a stored text value that does not decode as a corrupt row instead of swallowing it.
fn text_conversion_error(
    index: usize,
    err: impl std::error::Error + Send + Sync + 'static,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(err))
}

pub(crate) fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(name: &str) -> ServerProfile {
        let url = ServerProfile::from_url_str("https://media.example.com", false).unwrap();
        let mut profile = ServerProfile::new(name, url, false).unwrap();
        profile.user_name = Some("eric".into());
        profile.user_id = Some(UserId::new("u1"));
        profile
    }

    #[test]
    fn profiles_round_trip_and_update() {
        let db = Database::open_in_memory().unwrap();
        let repo = ServerProfileRepo::new(db);
        let mut saved = profile("Home");
        repo.upsert(&saved).unwrap();

        let loaded = repo.get(saved.id).unwrap().unwrap();
        assert_eq!(loaded, saved);
        assert!(repo.get(ServerId::new()).unwrap().is_none());

        saved.name = "Living room".into();
        saved.last_connected_unix = Some(42);
        repo.upsert(&saved).unwrap();
        assert_eq!(repo.list().unwrap().len(), 1);
        assert_eq!(repo.get(saved.id).unwrap().unwrap().name, "Living room");

        repo.touch(saved.id, 100).unwrap();
        assert_eq!(
            repo.get(saved.id).unwrap().unwrap().last_connected_unix,
            Some(100)
        );
        assert!(repo.touch(ServerId::new(), 1).is_err());
    }

    #[test]
    fn deleting_a_profile_clears_its_cache_rows() {
        let db = Database::open_in_memory().unwrap();
        let repo = ServerProfileRepo::new(db.clone());
        let profile = profile("Home");
        repo.upsert(&profile).unwrap();
        {
            let conn = db.connection().unwrap();
            conn.execute(
                "INSERT INTO libraries (server_id, id, name, fetched_at_unix) VALUES (?1, 'lib', 'Movies', 0)",
                [profile.id.to_string()],
            )
            .unwrap();
        }
        assert!(repo.delete(profile.id).unwrap());
        assert!(!repo.delete(profile.id).unwrap());
        let conn = db.connection().unwrap();
        let rows: i64 = conn
            .query_row("SELECT count(*) FROM libraries", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }
}
