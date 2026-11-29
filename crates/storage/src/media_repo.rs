//! Metadata cache for media items (JSON payloads keyed by server + item id).
//!
//! The cache is a convenience, never a source of truth: a decode failure drops the row so the
//! next request refetches instead of breaking the screen.

use rustflix_domain::{ItemId, MediaItem, ServerId};

use crate::db::Database;
use crate::error::StorageError;
use crate::rows;

#[derive(Clone, Debug)]
pub struct MediaCacheRepo {
    db: Database,
}

impl MediaCacheRepo {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn put(
        &self,
        server_id: ServerId,
        item: &MediaItem,
        fetched_at_unix: i64,
    ) -> Result<(), StorageError> {
        self.put_many(server_id, std::slice::from_ref(item), fetched_at_unix)
    }

    pub fn put_many(
        &self,
        server_id: ServerId,
        items: &[MediaItem],
        fetched_at_unix: i64,
    ) -> Result<(), StorageError> {
        let mut conn = self.db.connection()?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO media_items (server_id, item_id, payload, fetched_at_unix)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(server_id, item_id) DO UPDATE SET
                    payload = excluded.payload,
                    fetched_at_unix = excluded.fetched_at_unix",
            )?;
            for item in items {
                let payload = serde_json::to_string(item).map_err(|err| StorageError::Invalid {
                    field: "media item",
                    message: err.to_string(),
                })?;
                stmt.execute(rusqlite::params![
                    server_id.to_string(),
                    item.id.as_str(),
                    payload,
                    fetched_at_unix,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get(
        &self,
        server_id: ServerId,
        item_id: &ItemId,
    ) -> Result<Option<MediaItem>, StorageError> {
        // The connection guard is released before `drop_entry` takes it again: the mutex is not
        // reentrant, so reading and evicting must not overlap.
        let payload = {
            let conn = self.db.connection()?;
            rows::query_optional(
                &conn,
                "SELECT payload FROM media_items WHERE server_id = ?1 AND item_id = ?2",
                rusqlite::params![server_id.to_string(), item_id.as_str()],
                |row| row.get::<_, String>(0),
            )?
        };
        let Some(payload) = payload else {
            return Ok(None);
        };
        match serde_json::from_str::<MediaItem>(&payload) {
            Ok(item) => Ok(Some(item)),
            Err(_) => {
                self.drop_entry(server_id, item_id)?;
                Ok(None)
            }
        }
    }

    /// Returns cached items in the requested order, skipping misses.
    pub fn get_many(
        &self,
        server_id: ServerId,
        item_ids: &[ItemId],
    ) -> Result<Vec<MediaItem>, StorageError> {
        let mut out = Vec::with_capacity(item_ids.len());
        for id in item_ids {
            if let Some(item) = self.get(server_id, id)? {
                out.push(item);
            }
        }
        Ok(out)
    }

    /// Drops rows older than `max_age_secs` and returns how many were removed.
    pub fn evict_older_than(
        &self,
        server_id: ServerId,
        now_unix: i64,
        max_age_secs: i64,
    ) -> Result<usize, StorageError> {
        let cutoff = now_unix.saturating_sub(max_age_secs.max(0));
        let conn = self.db.connection()?;
        let removed = conn.execute(
            "DELETE FROM media_items WHERE server_id = ?1 AND fetched_at_unix < ?2",
            rusqlite::params![server_id.to_string(), cutoff],
        )?;
        Ok(removed)
    }

    pub fn clear(&self, server_id: ServerId) -> Result<usize, StorageError> {
        let conn = self.db.connection()?;
        Ok(conn.execute(
            "DELETE FROM media_items WHERE server_id = ?1",
            [server_id.to_string()],
        )?)
    }

    fn drop_entry(&self, server_id: ServerId, item_id: &ItemId) -> Result<(), StorageError> {
        let conn = self.db.connection()?;
        conn.execute(
            "DELETE FROM media_items WHERE server_id = ?1 AND item_id = ?2",
            rusqlite::params![server_id.to_string(), item_id.as_str()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_domain::MediaKind;

    fn item(id: &str, name: &str) -> MediaItem {
        MediaItem::new(id, name, MediaKind::Movie)
    }

    #[test]
    fn put_get_and_order_preserving_get_many() {
        let db = Database::open_in_memory().unwrap();
        let repo = MediaCacheRepo::new(db);
        let server = ServerId::new();
        let a = item("a", "Alpha");
        let b = item("b", "Beta");
        repo.put_many(server, &[a.clone(), b.clone()], 100).unwrap();

        assert_eq!(repo.get(server, &a.id).unwrap(), Some(a.clone()));
        let many = repo
            .get_many(
                server,
                &[b.id.clone(), ItemId::new("missing"), a.id.clone()],
            )
            .unwrap();
        assert_eq!(many, vec![b, a.clone()]);
        assert!(repo.get(ServerId::new(), &a.id).unwrap().is_none());
    }

    #[test]
    fn corrupt_payloads_are_dropped_instead_of_failing() {
        let db = Database::open_in_memory().unwrap();
        let repo = MediaCacheRepo::new(db.clone());
        let server = ServerId::new();
        {
            let conn = db.connection().unwrap();
            conn.execute(
                "INSERT INTO media_items (server_id, item_id, payload, fetched_at_unix)
                 VALUES (?1, 'broken', '{not json', 1)",
                [server.to_string()],
            )
            .unwrap();
        }
        assert!(repo.get(server, &ItemId::new("broken")).unwrap().is_none());
        let conn = db.connection().unwrap();
        let left: i64 = conn
            .query_row("SELECT count(*) FROM media_items", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn eviction_uses_age_and_clear_is_server_scoped() {
        let db = Database::open_in_memory().unwrap();
        let repo = MediaCacheRepo::new(db);
        let server = ServerId::new();
        let other = ServerId::new();
        repo.put(server, &item("old", "Old"), 0).unwrap();
        repo.put(server, &item("new", "New"), 900).unwrap();
        repo.put(other, &item("other", "Other"), 0).unwrap();

        assert_eq!(repo.evict_older_than(server, 1000, 500).unwrap(), 1);
        assert!(repo.get(server, &ItemId::new("old")).unwrap().is_none());
        assert!(repo.get(server, &ItemId::new("new")).unwrap().is_some());

        assert_eq!(repo.clear(server).unwrap(), 1);
        assert_eq!(repo.clear(other).unwrap(), 1);
    }
}
