//! Persistence for download jobs and the offline catalogue.
//!
//! Job rows keep their full domain payload as JSON so the domain's job shape can evolve without a
//! migration, while the columns used for querying (`state`, ids) stay first-class.

use rustflix_domain::{DownloadJob, DownloadState, ItemId, JobId, OfflineMediaItem, ServerId};

use crate::db::Database;
use crate::error::StorageError;

#[derive(Clone, Debug)]
pub struct DownloadRepo {
    db: Database,
}

impl DownloadRepo {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn upsert_job(&self, job: &DownloadJob) -> Result<(), StorageError> {
        let payload = serde_json::to_string(job).map_err(|err| StorageError::Invalid {
            field: "download job",
            message: err.to_string(),
        })?;
        let conn = self.db.connection()?;
        conn.execute(
            "INSERT INTO download_jobs
                (id, server_id, item_id, item_name, state, payload, created_at_unix, updated_at_unix)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                state = excluded.state,
                item_name = excluded.item_name,
                payload = excluded.payload,
                updated_at_unix = excluded.updated_at_unix",
            rusqlite::params![
                job.id.to_string(),
                job.server_id.to_string(),
                job.item_id.as_str(),
                job.item_name,
                job.state.as_str(),
                payload,
                job.created_at_unix,
                job.updated_at_unix,
            ],
        )?;
        Ok(())
    }

    pub fn get_job(&self, id: JobId) -> Result<Option<DownloadJob>, StorageError> {
        let row: Option<(String, String)> = {
            let conn = self.db.connection()?;
            let mut stmt =
                conn.prepare("SELECT state, payload FROM download_jobs WHERE id = ?1")?;
            let mut rows = stmt.query([id.to_string()])?;
            match rows.next()? {
                Some(row) => Some((row.get(0)?, row.get(1)?)),
                None => None,
            }
        };
        match row {
            None => Ok(None),
            Some((state, payload)) => decode_job(id, &state, &payload).map(Some),
        }
    }

    /// Jobs that still owe work: queued, downloading, paused, failed (retryable).
    pub fn load_open_jobs(&self) -> Result<Vec<DownloadJob>, StorageError> {
        self.query_jobs(
            "SELECT id, state, payload FROM download_jobs
             WHERE state IN ('queued','downloading','paused','failed')
             ORDER BY created_at_unix ASC",
        )
    }

    pub fn load_all_jobs(&self) -> Result<Vec<DownloadJob>, StorageError> {
        self.query_jobs("SELECT id, state, payload FROM download_jobs ORDER BY created_at_unix ASC")
    }

    pub fn delete_job(&self, id: JobId) -> Result<bool, StorageError> {
        let conn = self.db.connection()?;
        Ok(conn.execute("DELETE FROM download_jobs WHERE id = ?1", [id.to_string()])? > 0)
    }

    pub fn count_by_state(&self, state: DownloadState) -> Result<u64, StorageError> {
        let conn = self.db.connection()?;
        let count: i64 = conn.query_row(
            "SELECT count(*) FROM download_jobs WHERE state = ?1",
            [state.as_str()],
            |row| row.get(0),
        )?;
        Ok(count.max(0) as u64)
    }

    pub fn upsert_offline(&self, item: &OfflineMediaItem) -> Result<(), StorageError> {
        let payload = serde_json::to_string(item).map_err(|err| StorageError::Invalid {
            field: "offline media",
            message: err.to_string(),
        })?;
        let conn = self.db.connection()?;
        conn.execute(
            "INSERT INTO offline_media
                (server_id, item_id, name, file_path, size_bytes, payload, downloaded_at_unix)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(server_id, item_id) DO UPDATE SET
                name = excluded.name,
                file_path = excluded.file_path,
                size_bytes = excluded.size_bytes,
                payload = excluded.payload,
                downloaded_at_unix = excluded.downloaded_at_unix",
            rusqlite::params![
                item.server_id.to_string(),
                item.item_id.as_str(),
                item.name,
                item.file_path.to_string_lossy(),
                item.size_bytes as i64,
                payload,
                item.downloaded_at_unix,
            ],
        )?;
        Ok(())
    }

    pub fn list_offline(&self, server_id: ServerId) -> Result<Vec<OfflineMediaItem>, StorageError> {
        let rows: Vec<(String, String)> = {
            let conn = self.db.connection()?;
            let mut stmt = conn.prepare(
                "SELECT item_id, payload FROM offline_media
                 WHERE server_id = ?1 ORDER BY downloaded_at_unix DESC",
            )?;
            let mut out = Vec::new();
            let mut rows = stmt.query([server_id.to_string()])?;
            while let Some(row) = rows.next()? {
                out.push((row.get(0)?, row.get(1)?));
            }
            out
        };
        rows.into_iter()
            .map(|(item_id, payload)| {
                serde_json::from_str::<OfflineMediaItem>(&payload).map_err(|err| {
                    StorageError::Corrupt {
                        entity: "offline media",
                        message: format!("item {item_id}: {err}"),
                    }
                })
            })
            .collect()
    }

    pub fn get_offline(
        &self,
        server_id: ServerId,
        item_id: &ItemId,
    ) -> Result<Option<OfflineMediaItem>, StorageError> {
        let payload: Option<String> = {
            let conn = self.db.connection()?;
            let mut stmt = conn.prepare(
                "SELECT payload FROM offline_media WHERE server_id = ?1 AND item_id = ?2",
            )?;
            let mut rows =
                stmt.query(rusqlite::params![server_id.to_string(), item_id.as_str()])?;
            match rows.next()? {
                Some(row) => Some(row.get(0)?),
                None => None,
            }
        };
        match payload {
            None => Ok(None),
            Some(payload) => {
                serde_json::from_str(&payload)
                    .map(Some)
                    .map_err(|err| StorageError::Corrupt {
                        entity: "offline media",
                        message: err.to_string(),
                    })
            }
        }
    }

    pub fn delete_offline(
        &self,
        server_id: ServerId,
        item_id: &ItemId,
    ) -> Result<bool, StorageError> {
        let conn = self.db.connection()?;
        Ok(conn.execute(
            "DELETE FROM offline_media WHERE server_id = ?1 AND item_id = ?2",
            rusqlite::params![server_id.to_string(), item_id.as_str()],
        )? > 0)
    }

    pub fn total_offline_bytes(&self, server_id: ServerId) -> Result<u64, StorageError> {
        let conn = self.db.connection()?;
        let total: i64 = conn.query_row(
            "SELECT COALESCE(SUM(size_bytes), 0) FROM offline_media WHERE server_id = ?1",
            [server_id.to_string()],
            |row| row.get(0),
        )?;
        Ok(total.max(0) as u64)
    }

    /// Updates the locally tracked resume position used when offline.
    pub fn set_offline_resume(
        &self,
        server_id: ServerId,
        item_id: &ItemId,
        position_ticks: i64,
    ) -> Result<bool, StorageError> {
        let mut item = match self.get_offline(server_id, item_id)? {
            Some(item) => item,
            None => return Ok(false),
        };
        item.resume_position_ticks = position_ticks;
        self.upsert_offline(&item)?;
        Ok(true)
    }

    fn query_jobs(&self, sql: &str) -> Result<Vec<DownloadJob>, StorageError> {
        let rows: Vec<(String, String, String)> = {
            let conn = self.db.connection()?;
            let mut stmt = conn.prepare(sql)?;
            let mut out = Vec::new();
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                out.push((row.get(0)?, row.get(1)?, row.get(2)?));
            }
            out
        };
        rows.into_iter()
            .map(|(id, state, payload)| {
                let id = uuid::Uuid::parse_str(&id).map_err(|err| StorageError::Corrupt {
                    entity: "download job",
                    message: err.to_string(),
                })?;
                decode_job(JobId(id), &state, &payload)
            })
            .collect()
    }
}

fn decode_job(id: JobId, state: &str, payload: &str) -> Result<DownloadJob, StorageError> {
    let job: DownloadJob = serde_json::from_str(payload).map_err(|err| StorageError::Corrupt {
        entity: "download job",
        message: format!("{}: {err}", id.as_uuid()),
    })?;
    if job.id != id {
        return Err(StorageError::Corrupt {
            entity: "download job",
            message: format!(
                "row id {} does not match payload id {}",
                id.as_uuid(),
                job.id.as_uuid()
            ),
        });
    }
    match DownloadState::parse(state) {
        Some(parsed) if parsed == job.state => Ok(job),
        Some(parsed) => Ok(DownloadJob {
            state: parsed,
            ..job
        }),
        None => Err(StorageError::Corrupt {
            entity: "download job",
            message: format!("unknown state `{state}` for {}", id.as_uuid()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_domain::{DownloadOptions, MediaKind};
    use std::path::PathBuf;

    fn job(server: ServerId, item: &str) -> DownloadJob {
        DownloadJob::queued(
            server,
            ItemId::new(item),
            "Some Movie",
            MediaKind::Movie,
            DownloadOptions {
                destination_dir: PathBuf::from("/tmp/rustflix"),
                ..DownloadOptions::default()
            },
            100,
        )
    }

    #[test]
    fn jobs_round_trip_and_filter_by_open_state() {
        let db = Database::open_in_memory().unwrap();
        let repo = DownloadRepo::new(db);
        let server = ServerId::new();
        let mut queued = job(server, "a");
        let mut done = job(server, "b");
        done.state = DownloadState::Completed;
        queued.state = DownloadState::Downloading;
        repo.upsert_job(&queued).unwrap();
        repo.upsert_job(&done).unwrap();

        assert_eq!(repo.get_job(queued.id).unwrap().as_ref(), Some(&queued));
        let open = repo.load_open_jobs().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, queued.id);
        assert_eq!(repo.load_all_jobs().unwrap().len(), 2);
        assert_eq!(repo.count_by_state(DownloadState::Completed).unwrap(), 1);

        let mut paused = queued.clone();
        paused.state = DownloadState::Paused;
        repo.upsert_job(&paused).unwrap();
        assert_eq!(
            repo.get_job(queued.id).unwrap().unwrap().state,
            DownloadState::Paused
        );
        assert!(repo.delete_job(queued.id).unwrap());
        assert!(!repo.delete_job(queued.id).unwrap());
    }

    #[test]
    fn corrupt_job_rows_are_reported() {
        let db = Database::open_in_memory().unwrap();
        let repo = DownloadRepo::new(db.clone());
        let id = JobId::new();
        {
            let conn = db.connection().unwrap();
            conn.execute(
                "INSERT INTO download_jobs (id, server_id, item_id, item_name, state, payload, created_at_unix, updated_at_unix)
                 VALUES (?1, 's', 'i', 'n', 'queued', '{broken', 0, 0)",
                [id.to_string()],
            )
            .unwrap();
        }
        assert!(matches!(
            repo.get_job(id),
            Err(StorageError::Corrupt { .. })
        ));
    }

    #[test]
    fn offline_catalogue_tracks_size_and_resume() {
        let db = Database::open_in_memory().unwrap();
        let repo = DownloadRepo::new(db);
        let server = ServerId::new();
        let other = ServerId::new();
        let mut item = OfflineMediaItem {
            item_id: ItemId::new("e1"),
            server_id: server,
            name: "Pilot".into(),
            kind: MediaKind::Episode,
            series_name: Some("Show".into()),
            season_name: None,
            index_number: Some(1),
            parent_index_number: Some(1),
            production_year: Some(2020),
            run_time_ticks: Some(1),
            file_path: PathBuf::from("/tmp/rustflix/e1.mkv"),
            size_bytes: 1024,
            container: Some("mkv".into()),
            downloaded_at_unix: 10,
            resume_position_ticks: 0,
        };
        repo.upsert_offline(&item).unwrap();
        assert_eq!(repo.list_offline(server).unwrap(), vec![item.clone()]);
        assert!(repo.list_offline(other).unwrap().is_empty());
        assert_eq!(repo.total_offline_bytes(server).unwrap(), 1024);
        assert!(repo.set_offline_resume(server, &item.item_id, 500).unwrap());
        assert_eq!(
            repo.get_offline(server, &item.item_id)
                .unwrap()
                .unwrap()
                .resume_position_ticks,
            500
        );
        assert!(!repo
            .set_offline_resume(server, &ItemId::new("nope"), 1)
            .unwrap());
        assert!(repo.delete_offline(server, &item.item_id).unwrap());
        item.size_bytes = 2048;
        repo.upsert_offline(&item).unwrap();
        assert_eq!(repo.total_offline_bytes(server).unwrap(), 2048);
    }
}
