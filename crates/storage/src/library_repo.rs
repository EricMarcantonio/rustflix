//! Cached library views per server.

use rustflix_domain::{LibraryId, ServerId};

use crate::db::Database;
use crate::error::StorageError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryRecord {
    pub id: LibraryId,
    pub name: String,
    pub collection_type: Option<String>,
    pub image_tag: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LibraryRepo {
    db: Database,
}

impl LibraryRepo {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    /// Replaces the cached library list for a server atomically, so a partial refresh never
    /// leaves a half-updated list behind.
    pub fn replace_for_server(
        &self,
        server_id: ServerId,
        libraries: &[LibraryRecord],
        fetched_at_unix: i64,
    ) -> Result<(), StorageError> {
        let mut conn = self.db.connection()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM libraries WHERE server_id = ?1",
            [server_id.to_string()],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO libraries (server_id, id, name, collection_type, image_tag, fetched_at_unix)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for library in libraries {
                stmt.execute(rusqlite::params![
                    server_id.to_string(),
                    library.id.as_str(),
                    library.name,
                    library.collection_type,
                    library.image_tag,
                    fetched_at_unix,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list(&self, server_id: ServerId) -> Result<Vec<LibraryRecord>, StorageError> {
        let conn = self.db.connection()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, collection_type, image_tag FROM libraries
             WHERE server_id = ?1 ORDER BY name ASC",
        )?;
        let rows = stmt.query_map([server_id.to_string()], |row| {
            Ok(LibraryRecord {
                id: LibraryId::new(row.get::<_, String>(0)?),
                name: row.get(1)?,
                collection_type: row.get(2)?,
                image_tag: row.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_is_atomic_and_per_server() {
        let db = Database::open_in_memory().unwrap();
        let repo = LibraryRepo::new(db);
        let a = ServerId::new();
        let b = ServerId::new();
        let first = vec![
            LibraryRecord {
                id: LibraryId::new("1"),
                name: "Movies".into(),
                collection_type: Some("movies".into()),
                image_tag: None,
            },
            LibraryRecord {
                id: LibraryId::new("2"),
                name: "Shows".into(),
                collection_type: Some("tvshows".into()),
                image_tag: Some("abc".into()),
            },
        ];
        repo.replace_for_server(a, &first, 10).unwrap();
        repo.replace_for_server(b, &first[..1], 10).unwrap();
        assert_eq!(repo.list(a).unwrap().len(), 2);
        assert_eq!(repo.list(b).unwrap().len(), 1);

        repo.replace_for_server(a, &first[..1], 20).unwrap();
        let after = repo.list(a).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].name, "Movies");
        assert!(repo.list(ServerId::new()).unwrap().is_empty());
    }
}
