//! Download orchestration: queue ownership, persistence wiring and offline catalogue reads.

use std::sync::{Arc, Mutex};

use rustflix_domain::{
    DownloadEvent, DownloadJob, DownloadOptions, DownloadSource, ItemId, JobId, OfflineMediaItem,
    ResumePolicy, ServerId,
};
use rustflix_downloads::{disk, DownloadManager, ResolvedSource};
use tokio::sync::mpsc;

use crate::core::AppCore;
use crate::error::AppError;

/// Minimum free space kept after a download starts (512 MiB).
pub const MIN_FREE_BYTES: u64 = 512 * 1024 * 1024;
/// Event channel capacity between the manager and the UI.
const EVENT_CAPACITY: usize = 128;

/// Download subsystem owned by [`AppCore`].
pub struct Downloads {
    manager: Arc<DownloadManager>,
    events: Mutex<mpsc::Receiver<DownloadEvent>>,
}

impl std::fmt::Debug for Downloads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Downloads").finish_non_exhaustive()
    }
}

impl Downloads {
    /// Builds the manager with a single active transfer and a persistent queue.
    pub fn new(
        destination_dir: std::path::PathBuf,
        store: Arc<dyn rustflix_downloads::DownloadStore>,
        http: reqwest::Client,
    ) -> Self {
        let (event_tx, event_rx) = mpsc::channel(EVENT_CAPACITY);
        let defaults = DownloadOptions {
            destination_dir,
            source: DownloadSource::OriginalFile {
                media_source_id: None,
            },
            resume_policy: ResumePolicy::ResumeIfPossible,
            max_concurrent: 1,
            min_free_bytes: MIN_FREE_BYTES,
        };
        Self {
            manager: Arc::new(DownloadManager::new(defaults, store, http, event_tx)),
            events: Mutex::new(event_rx),
        }
    }

    pub fn manager(&self) -> &Arc<DownloadManager> {
        &self.manager
    }

    /// Drains queued events without blocking the caller.
    pub fn drain_events(&self) -> Vec<DownloadEvent> {
        let Ok(mut guard) = self.events.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(event) = guard.try_recv() {
            out.push(event);
        }
        out
    }
}

impl AppCore {
    /// Queues the server's original file for `item_id`.
    ///
    /// The download URL is resolved through the API client (never constructed by hand) and the
    /// client's headers are forwarded so the transfer authenticates exactly like the app does.
    pub async fn enqueue_download(&self, item_id: &ItemId) -> Result<JobId, AppError> {
        let downloads = self.downloads().ok_or(AppError::DownloadsUnavailable)?;
        let profile = self.active_profile().ok_or(AppError::NotConnected)?;
        let item = self.item(item_id).await?;
        let client = self.client()?;
        let target = client.download_target(item_id)?;

        let source = item.media_sources.first();
        let mut resolved = ResolvedSource::new(target.url).with_headers(target.headers);
        if let Some(size) = source.and_then(|source| source.size_bytes) {
            resolved = resolved.with_expected_total_bytes(size);
        }
        if let Some(container) = source.and_then(|source| source.container.clone()) {
            resolved = resolved.with_container(container);
        }
        let options = DownloadOptions {
            destination_dir: self.paths().download_dir.clone(),
            source: DownloadSource::OriginalFile {
                media_source_id: source.map(|source| source.id.clone()),
            },
            resume_policy: ResumePolicy::ResumeIfPossible,
            max_concurrent: 1,
            min_free_bytes: MIN_FREE_BYTES,
        };
        let job = downloads
            .manager()
            .enqueue(profile.id, &item, options, resolved)
            .await?;
        Ok(job)
    }

    pub async fn pause_download(&self, id: JobId) -> Result<(), AppError> {
        self.downloads()
            .ok_or(AppError::DownloadsUnavailable)?
            .manager()
            .pause(id)
            .await?;
        Ok(())
    }

    pub async fn resume_download(&self, id: JobId) -> Result<(), AppError> {
        self.downloads()
            .ok_or(AppError::DownloadsUnavailable)?
            .manager()
            .resume(id)
            .await?;
        Ok(())
    }

    pub async fn cancel_download(&self, id: JobId) -> Result<(), AppError> {
        self.downloads()
            .ok_or(AppError::DownloadsUnavailable)?
            .manager()
            .cancel(id)
            .await?;
        Ok(())
    }

    pub async fn retry_download(&self, id: JobId) -> Result<(), AppError> {
        self.downloads()
            .ok_or(AppError::DownloadsUnavailable)?
            .manager()
            .retry(id)
            .await?;
        Ok(())
    }

    pub async fn remove_download(&self, id: JobId, delete_file: bool) -> Result<(), AppError> {
        self.downloads()
            .ok_or(AppError::DownloadsUnavailable)?
            .manager()
            .remove(id, delete_file)
            .await?;
        Ok(())
    }

    /// Queue snapshot for the downloads screen.
    pub fn download_jobs(&self) -> Vec<DownloadJob> {
        self.downloads()
            .map(|downloads| downloads.manager().snapshot())
            .unwrap_or_default()
    }

    pub fn drain_download_events(&self) -> Vec<DownloadEvent> {
        self.downloads()
            .map(|downloads| downloads.drain_events())
            .unwrap_or_default()
    }

    /// Repairs the queue after a restart and returns how many rows changed.
    pub async fn reconcile_downloads(&self) -> Result<usize, AppError> {
        let downloads = self.downloads().ok_or(AppError::DownloadsUnavailable)?;
        let report = downloads.manager().reconcile().await?;
        Ok(report.repaired())
    }

    /// Downloaded items for the offline library, from SQLite (works with no network).
    pub fn offline_items(&self) -> Result<Vec<OfflineMediaItem>, AppError> {
        let Some(profile) = self.active_profile() else {
            return Ok(Vec::new());
        };
        Ok(self.download_repo().list_offline(profile.id)?)
    }

    pub fn offline_item(&self, item_id: &ItemId) -> Result<Option<OfflineMediaItem>, AppError> {
        let Some(profile) = self.active_profile() else {
            return Ok(None);
        };
        Ok(self.download_repo().get_offline(profile.id, item_id)?)
    }

    /// Bytes used by downloads and bytes free on the download volume.
    pub fn download_storage(&self) -> (u64, u64) {
        let used = self
            .active_profile()
            .and_then(|profile| self.download_repo().total_offline_bytes(profile.id).ok())
            .unwrap_or(0);
        let free = disk::free_space(&self.paths().download_dir).unwrap_or(0);
        (used, free)
    }

    /// Deletes a completed download's row and file.
    pub async fn delete_offline(
        &self,
        item_id: &ItemId,
        delete_file: bool,
    ) -> Result<bool, AppError> {
        let Some(profile) = self.active_profile() else {
            return Err(AppError::NotConnected);
        };
        let Some(item) = self.download_repo().get_offline(profile.id, item_id)? else {
            return Ok(false);
        };
        if delete_file {
            // Only files the download manager owns (inside its directory) are ever removed.
            let dir = self.paths().download_dir.clone();
            if item.file_path.starts_with(&dir) {
                match tokio::fs::remove_file(&item.file_path).await {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => {
                        return Err(AppError::Storage(rustflix_storage::StorageError::io(
                            item.file_path.display().to_string(),
                            err,
                        )))
                    }
                }
            }
        }
        Ok(self.download_repo().delete_offline(profile.id, item_id)?)
    }

    /// Free space on the download volume, when the platform reports it.
    pub fn download_free_space(&self) -> Option<u64> {
        disk::free_space(&self.paths().download_dir)
    }

    fn downloads(&self) -> Option<&Downloads> {
        Some(self.inner_downloads())
    }

    pub(crate) fn download_repo(&self) -> &rustflix_storage::DownloadRepo {
        self.inner_download_repo()
    }

    /// Local resume position for an offline item; persisted without any network call.
    pub fn set_offline_resume(
        &self,
        item_id: &ItemId,
        position_ticks: i64,
    ) -> Result<bool, AppError> {
        let Some(profile) = self.active_profile() else {
            return Ok(false);
        };
        Ok(self
            .download_repo()
            .set_offline_resume(profile.id, item_id, position_ticks)?)
    }

    /// Server id of the active session, for callers that need to key their own caches.
    pub fn active_server_id(&self) -> Option<ServerId> {
        self.active_profile().map(|profile| profile.id)
    }
}
