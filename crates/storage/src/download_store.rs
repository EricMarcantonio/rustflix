//! `DownloadStore` implementation backed by the SQLite download repository.
//!
//! The downloads crate owns transfer mechanics and defines the trait; storage owns SQL and
//! implements it here so there is exactly one crate executing DDL (ADR-0005). Blocking SQLite
//! work is moved onto `spawn_blocking` so the download worker's async task never blocks.

use std::sync::Arc;

use rustflix_domain::{DownloadJob, JobId, OfflineMediaItem};
use rustflix_downloads::{BoxFuture, DownloadError, DownloadStore};

use crate::download_repo::DownloadRepo;

/// Adapts [`DownloadRepo`] to the downloads crate's persistence boundary.
#[derive(Clone, Debug)]
pub struct SqliteDownloadStore {
    repo: DownloadRepo,
}

impl SqliteDownloadStore {
    pub fn new(repo: DownloadRepo) -> Self {
        Self { repo }
    }

    pub fn shared(repo: DownloadRepo) -> Arc<dyn DownloadStore> {
        Arc::new(Self::new(repo))
    }
}

fn store_error(err: crate::error::StorageError) -> DownloadError {
    DownloadError::store(err.to_string())
}

fn join_error(err: tokio::task::JoinError) -> DownloadError {
    DownloadError::store(format!("storage task failed: {err}"))
}

impl DownloadStore for SqliteDownloadStore {
    fn upsert<'a>(&'a self, job: &'a DownloadJob) -> BoxFuture<'a, Result<(), DownloadError>> {
        let repo = self.repo.clone();
        let job = job.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || repo.upsert_job(&job))
                .await
                .map_err(join_error)?
                .map_err(store_error)
        })
    }

    fn load_open<'a>(&'a self) -> BoxFuture<'a, Result<Vec<DownloadJob>, DownloadError>> {
        let repo = self.repo.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || repo.load_open_jobs())
                .await
                .map_err(join_error)?
                .map_err(store_error)
        })
    }

    fn load_all<'a>(&'a self) -> BoxFuture<'a, Result<Vec<DownloadJob>, DownloadError>> {
        let repo = self.repo.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || repo.load_all_jobs())
                .await
                .map_err(join_error)?
                .map_err(store_error)
        })
    }

    fn delete<'a>(&'a self, id: JobId) -> BoxFuture<'a, Result<(), DownloadError>> {
        let repo = self.repo.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || repo.delete_job(id))
                .await
                .map_err(join_error)?
                .map_err(store_error)?;
            Ok(())
        })
    }

    fn save_offline<'a>(
        &'a self,
        item: &'a OfflineMediaItem,
    ) -> BoxFuture<'a, Result<(), DownloadError>> {
        let repo = self.repo.clone();
        let item = item.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || repo.upsert_offline(&item))
                .await
                .map_err(join_error)?
                .map_err(store_error)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_domain::{DownloadOptions, DownloadState, ItemId, MediaKind, ServerId};
    use std::path::PathBuf;

    fn repo() -> DownloadRepo {
        DownloadRepo::new(crate::db::Database::open_in_memory().unwrap())
    }

    fn job() -> DownloadJob {
        DownloadJob::queued(
            ServerId::new(),
            ItemId::new("i1"),
            "Movie",
            MediaKind::Movie,
            DownloadOptions {
                destination_dir: PathBuf::from("/tmp/rustflix"),
                ..DownloadOptions::default()
            },
            0,
        )
    }

    #[tokio::test]
    async fn store_round_trips_jobs_and_offline_items() {
        let repo = repo();
        let store = SqliteDownloadStore::new(repo.clone());
        let mut job = job();
        store.upsert(&job).await.unwrap();
        assert_eq!(store.load_all().await.unwrap().len(), 1);
        assert_eq!(store.load_open().await.unwrap().len(), 1);

        job.state = DownloadState::Completed;
        store.upsert(&job).await.unwrap();
        assert!(store.load_open().await.unwrap().is_empty());

        let offline = OfflineMediaItem {
            item_id: ItemId::new("i1"),
            server_id: job.server_id,
            name: "Movie".into(),
            kind: MediaKind::Movie,
            series_name: None,
            season_name: None,
            index_number: None,
            parent_index_number: None,
            production_year: None,
            run_time_ticks: None,
            file_path: PathBuf::from("/tmp/rustflix/movie.mkv"),
            size_bytes: 10,
            container: Some("mkv".into()),
            downloaded_at_unix: 1,
            resume_position_ticks: 0,
        };
        store.save_offline(&offline).await.unwrap();
        assert!(repo
            .get_offline(job.server_id, &offline.item_id)
            .unwrap()
            .is_some());

        store.delete(job.id).await.unwrap();
        assert!(store.load_all().await.unwrap().is_empty());
    }
}
