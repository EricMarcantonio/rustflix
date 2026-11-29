//! Download queue orchestration: enqueueing, transfer control and event delivery.
//!
//! Reads of the offline catalogue and download storage accounting live in [`crate::offline`].

use std::sync::{Arc, Mutex};

use rustflix_domain::{
    DownloadEvent, DownloadJob, DownloadOptions, DownloadSource, ItemId, JobId, ResumePolicy,
};
use rustflix_downloads::{DownloadManager, DownloadStore, ResolvedSource};
use tokio::sync::mpsc;

use crate::core::AppCore;
use crate::error::AppError;

/// Minimum free space kept after a download starts (512 MiB).
pub const MIN_FREE_BYTES: u64 = 512 * 1024 * 1024;
/// Event channel capacity between the manager and the UI.
const EVENT_CAPACITY: usize = 128;
/// One transfer at a time: the queue is a playlist, not a bandwidth competition.
const MAX_CONCURRENT: usize = 1;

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
        store: Arc<dyn DownloadStore>,
        http: reqwest::Client,
    ) -> Self {
        let (event_tx, event_rx) = mpsc::channel(EVENT_CAPACITY);
        Self {
            manager: Arc::new(DownloadManager::new(
                default_options(destination_dir),
                store,
                http,
                event_tx,
            )),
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

/// Baseline options for every job this app queues.
fn default_options(destination_dir: std::path::PathBuf) -> DownloadOptions {
    DownloadOptions {
        destination_dir,
        source: DownloadSource::OriginalFile {
            media_source_id: None,
        },
        resume_policy: ResumePolicy::ResumeIfPossible,
        max_concurrent: MAX_CONCURRENT,
        min_free_bytes: MIN_FREE_BYTES,
    }
}

impl AppCore {
    /// Queues the server's original file for `item_id`.
    ///
    /// The download URL is resolved through the API client (never constructed by hand) and the
    /// client's headers are forwarded so the transfer authenticates exactly like the app does.
    pub async fn enqueue_download(&self, item_id: &ItemId) -> Result<JobId, AppError> {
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
            source: DownloadSource::OriginalFile {
                media_source_id: source.map(|source| source.id.clone()),
            },
            ..default_options(self.paths().download_dir.clone())
        };
        Ok(self
            .downloads()
            .manager()
            .enqueue(profile.id, &item, options, resolved)
            .await?)
    }

    pub async fn pause_download(&self, id: JobId) -> Result<(), AppError> {
        self.downloads().manager().pause(id).await?;
        Ok(())
    }

    pub async fn resume_download(&self, id: JobId) -> Result<(), AppError> {
        self.downloads().manager().resume(id).await?;
        Ok(())
    }

    pub async fn cancel_download(&self, id: JobId) -> Result<(), AppError> {
        self.downloads().manager().cancel(id).await?;
        Ok(())
    }

    pub async fn retry_download(&self, id: JobId) -> Result<(), AppError> {
        self.downloads().manager().retry(id).await?;
        Ok(())
    }

    pub async fn remove_download(&self, id: JobId, delete_file: bool) -> Result<(), AppError> {
        self.downloads().manager().remove(id, delete_file).await?;
        Ok(())
    }

    /// Queue snapshot for the downloads screen.
    pub fn download_jobs(&self) -> Vec<DownloadJob> {
        self.downloads().manager().snapshot()
    }

    /// Drains the events the manager queued since the last call.
    pub fn drain_download_events(&self) -> Vec<DownloadEvent> {
        self.downloads().drain_events()
    }

    /// Repairs the queue after a restart and returns how many rows changed.
    pub async fn reconcile_downloads(&self) -> Result<usize, AppError> {
        let report = self.downloads().manager().reconcile().await?;
        Ok(report.repaired())
    }

    fn downloads(&self) -> &Downloads {
        self.inner_downloads()
    }
}
