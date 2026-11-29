//! The download queue: bounded concurrency, persistence boundary, startup reconciliation.
//!
//! Design notes
//!
//! * **Storage is a trait, not an implementation.** [`DownloadStore`] is implemented by
//!   `crates/storage` (SQLite) and by [`InMemoryStore`] (tests). The methods return
//!   [`BoxFuture`]s instead of using `async fn` in the trait: an `async fn` trait method is not
//!   dyn-compatible as of Rust 1.99, and the manager must hold `Arc<dyn DownloadStore>` so the
//!   queue is not generic over the database.
//! * **One worker per running job, one scheduler pass at a time.** The scheduler pass (`pump`)
//!   reserves a slot (increments the active counter, moves the job to `Downloading`) before it
//!   spawns, so a second pass can never double-start the same job.
//! * **Every state move goes through [`crate::state::transition`].** Illegal requests are
//!   rejected with [`DownloadError::InvalidTransition`] instead of corrupting the queue.
//! * **Events are best-effort for progress and awaited for state.** A full event channel may drop
//!   a [`DownloadEvent::Progress`] sample, but a state change is always delivered before the
//!   worker moves on. The closure the transfer calls is synchronous, which is why progress is
//!   sent with `try_send`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Client;
use rustflix_domain::{
    DownloadEvent, DownloadJob, DownloadOptions, DownloadProgress, DownloadSource, DownloadState,
    JobId, MediaItem, OfflineMediaItem, ServerId, Ticks,
};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use url::Url;

use crate::cancel::CancelToken;
use crate::disk::disk_check;
use crate::error::DownloadError;
use crate::path;
use crate::redact;
use crate::state::transition;
use crate::transfer::{
    CancelBehaviour, DownloadRequest, Transfer, TransferEvent, TransferOutcome, TransferTarget,
};

/// `last_error` value written when reconciliation finds a completed job whose file vanished.
pub const MISSING_FILE_REASON: &str = "MissingFile";

/// How long [`DownloadManager::remove`] and [`DownloadManager::shutdown`] wait for a worker to
/// finish before giving up on the join handle. Cancellation is observed between chunks, so this
/// is a safety net, not the normal path.
pub const WORKER_GRACE: Duration = Duration::from_secs(5);

/// Boxed future returned by every [`DownloadStore`] method.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Persistence boundary for the queue and the offline catalogue.
///
/// Implemented by `crates/storage`; [`InMemoryStore`] exists for tests and for a
/// persistence-free run. Methods are boxed rather than `async fn` so the manager can hold an
/// `Arc<dyn DownloadStore>` (see the module docs).
pub trait DownloadStore: Send + Sync {
    /// Inserts or replaces one job row.
    fn upsert<'a>(&'a self, job: &'a DownloadJob) -> BoxFuture<'a, Result<(), DownloadError>>;
    /// Jobs that still need work: every state except `Completed` and `Cancelled`.
    fn load_open<'a>(&'a self) -> BoxFuture<'a, Result<Vec<DownloadJob>, DownloadError>>;
    /// Every job row, including finished ones.
    fn load_all<'a>(&'a self) -> BoxFuture<'a, Result<Vec<DownloadJob>, DownloadError>>;
    /// Deletes one job row (the offline item row, if any, is left to the caller).
    fn delete<'a>(&'a self, id: JobId) -> BoxFuture<'a, Result<(), DownloadError>>;
    /// Inserts or replaces one offline-catalogue row.
    fn save_offline<'a>(
        &'a self,
        item: &'a OfflineMediaItem,
    ) -> BoxFuture<'a, Result<(), DownloadError>>;
}

/// Volatile [`DownloadStore`] used by tests and by a run without persistence.
#[derive(Debug, Default)]
pub struct InMemoryStore {
    jobs: tokio::sync::Mutex<Vec<DownloadJob>>,
    offline: tokio::sync::Mutex<Vec<OfflineMediaItem>>,
}

impl InMemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Snapshot of the offline catalogue (test and display helper).
    pub async fn offline_items(&self) -> Vec<OfflineMediaItem> {
        self.offline.lock().await.clone()
    }
}

impl DownloadStore for InMemoryStore {
    fn upsert<'a>(&'a self, job: &'a DownloadJob) -> BoxFuture<'a, Result<(), DownloadError>> {
        Box::pin(async move {
            let mut jobs = self.jobs.lock().await;
            match jobs.iter_mut().find(|existing| existing.id == job.id) {
                Some(slot) => *slot = job.clone(),
                None => jobs.push(job.clone()),
            }
            Ok(())
        })
    }

    fn load_open<'a>(&'a self) -> BoxFuture<'a, Result<Vec<DownloadJob>, DownloadError>> {
        Box::pin(async move {
            let jobs = self.jobs.lock().await;
            Ok(jobs
                .iter()
                .filter(|job| {
                    !matches!(
                        job.state,
                        DownloadState::Completed | DownloadState::Cancelled
                    )
                })
                .cloned()
                .collect())
        })
    }

    fn load_all<'a>(&'a self) -> BoxFuture<'a, Result<Vec<DownloadJob>, DownloadError>> {
        Box::pin(async move { Ok(self.jobs.lock().await.clone()) })
    }

    fn delete<'a>(&'a self, id: JobId) -> BoxFuture<'a, Result<(), DownloadError>> {
        Box::pin(async move {
            self.jobs.lock().await.retain(|job| job.id != id);
            Ok(())
        })
    }

    fn save_offline<'a>(
        &'a self,
        item: &'a OfflineMediaItem,
    ) -> BoxFuture<'a, Result<(), DownloadError>> {
        Box::pin(async move {
            let mut offline = self.offline.lock().await;
            match offline
                .iter_mut()
                .find(|existing| existing.item_id == item.item_id)
            {
                Some(slot) => *slot = item.clone(),
                None => offline.push(item.clone()),
            }
            Ok(())
        })
    }
}

/// The resolved transfer target for one job, produced by `app-core`/`ferrofin-api`.
///
/// Kept in memory only: after a restart the caller re-resolves the URL and calls
/// [`DownloadManager::set_source`] before resuming a paused job.
#[derive(Clone)]
pub struct ResolvedSource {
    pub url: Url,
    pub bearer_token: Option<String>,
    pub headers: Vec<(String, String)>,
    /// Length the server advertised for the whole file, when known.
    pub expected_total_bytes: Option<u64>,
    /// Container of the file (`mkv`, `mp4`, …) used for the final extension.
    pub container: Option<String>,
}

impl ResolvedSource {
    pub fn new(url: Url) -> Self {
        Self {
            url,
            bearer_token: None,
            headers: Vec::new(),
            expected_total_bytes: None,
            container: None,
        }
    }

    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.bearer_token = Some(token.into());
        self
    }

    pub fn with_headers(mut self, headers: Vec<(String, String)>) -> Self {
        self.headers = headers;
        self
    }

    pub fn with_expected_total_bytes(mut self, total: u64) -> Self {
        self.expected_total_bytes = Some(total);
        self
    }

    pub fn with_container(mut self, container: impl Into<String>) -> Self {
        self.container = Some(container.into());
        self
    }
}

impl fmt::Debug for ResolvedSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedSource")
            .field("url", &redact::url(&self.url))
            .field(
                "bearer_token",
                &self.bearer_token.as_ref().map(|_| redact::REDACTED),
            )
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            )
            .field("expected_total_bytes", &self.expected_total_bytes)
            .field("container", &self.container)
            .finish()
    }
}

/// Cancellation handle of a running job: the intent to apply when the transfer stops, plus the
/// token that stops it.
type CancelHandle = (Arc<Mutex<CancelIntent>>, CancelToken);

/// What the caller asked for when it cancelled a running transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CancelIntent {
    /// Keep the `.part` file and move the job to `Paused`.
    Pause,
    /// Discard the `.part` file and move the job to `Cancelled`.
    Cancel,
    /// Discard both; [`DownloadManager::remove`] deletes the rows and the files.
    Remove,
    /// Same as `Pause`, for a clean app exit.
    Shutdown,
}

/// Summary of one [`DownloadManager::reconcile`] pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Job rows read from the store.
    pub jobs_loaded: usize,
    /// `Queued`/`Downloading` jobs demoted to `Paused`.
    pub repaused: usize,
    /// `Completed` jobs whose file disappeared, demoted to `Failed`.
    pub missing_files: usize,
    /// Orphan `*.part` files deleted.
    pub orphans_deleted: usize,
}

impl ReconcileReport {
    pub fn repaired(&self) -> usize {
        self.repaused + self.missing_files
    }
}

/// Queue front-end owned by `app-core`.
pub struct DownloadManager {
    inner: Arc<Inner>,
}

impl fmt::Debug for DownloadManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DownloadManager")
            .field("jobs", &self.snapshot().len())
            .field("active", &self.inner.table().active)
            .finish()
    }
}

struct Inner {
    defaults: DownloadOptions,
    store: Arc<dyn DownloadStore>,
    http: Client,
    out: mpsc::Sender<DownloadEvent>,
    table: Mutex<JobTable>,
}

#[derive(Default)]
struct JobTable {
    entries: HashMap<JobId, JobEntry>,
    /// Insertion order, so the queue is first-in-first-out and tests are deterministic.
    order: Vec<JobId>,
    /// Jobs currently holding a concurrency slot.
    active: usize,
}

struct JobEntry {
    job: DownloadJob,
    /// Rich metadata for the offline catalogue; `None` for a job restored from the store.
    metadata: Option<MediaItem>,
    source: Option<ResolvedSource>,
    control: Option<Control>,
    final_path: Option<PathBuf>,
}

struct Control {
    cancel: CancelToken,
    intent: Arc<Mutex<CancelIntent>>,
    handle: Option<JoinHandle<()>>,
}

/// One reserved concurrency slot, handed to a worker task.
struct Reservation {
    job: DownloadJob,
    cancel: CancelToken,
    intent: Arc<Mutex<CancelIntent>>,
}

impl DownloadManager {
    /// Builds a manager. `out_tx` receives every [`DownloadEvent`]; the queue is empty until
    /// [`Self::reconcile`] loads the persisted rows (call it once at startup).
    pub fn new(
        defaults: DownloadOptions,
        store: Arc<dyn DownloadStore>,
        http: Client,
        out_tx: mpsc::Sender<DownloadEvent>,
    ) -> Self {
        let mut defaults = defaults;
        defaults.max_concurrent = defaults.max_concurrent.max(1);
        Self {
            inner: Arc::new(Inner {
                defaults,
                store,
                http,
                out: out_tx,
                table: Mutex::new(JobTable::default()),
            }),
        }
    }

    /// Queues `item` for download.
    ///
    /// De-duplicates against active, queued, paused and completed jobs with the same
    /// [`DownloadJob::dedupe_key`] and returns the existing job id in that case, without
    /// emitting an event. [`DownloadSource::Transcoded`] is rejected with
    /// [`DownloadError::UnsupportedSource`].
    pub async fn enqueue(
        &self,
        server_id: ServerId,
        item: &MediaItem,
        options: DownloadOptions,
        resolved: ResolvedSource,
    ) -> Result<JobId, DownloadError> {
        let options = self.effective_options(options)?;
        let job = DownloadJob::queued(
            server_id,
            item.id.clone(),
            item.name.clone(),
            item.kind,
            options,
            now_unix(),
        );

        if let Some(existing) = self.duplicate_of(&job) {
            return Ok(existing);
        }

        self.insert_new_job(&job, item, resolved).await?;
        self.inner
            .emit(DownloadEvent::Queued {
                job_id: job.id,
                item_id: job.item_id.clone(),
                item_name: job.item_name.clone(),
            })
            .await;
        self.pump().await;
        Ok(job.id)
    }

    /// Validates the caller's options against the manager defaults.
    ///
    /// Rejects a rendition outside MVP scope, inherits the default destination directory when
    /// the caller left it empty, and clamps `max_concurrent` to at least 1.
    fn effective_options(
        &self,
        options: DownloadOptions,
    ) -> Result<DownloadOptions, DownloadError> {
        if let DownloadSource::Transcoded { profile_id } = &options.source {
            return Err(DownloadError::UnsupportedSource {
                rendition: format!("transcode:{profile_id}"),
            });
        }

        let mut options = options;
        if options.destination_dir.as_os_str().is_empty() {
            options.destination_dir = self.inner.defaults.destination_dir.clone();
        }
        if options.destination_dir.as_os_str().is_empty() {
            return Err(DownloadError::configuration(
                "a download needs a destination directory",
            ));
        }
        options.max_concurrent = options.max_concurrent.max(1);
        Ok(options)
    }

    /// Persists a new job and puts it at the end of the queue.
    async fn insert_new_job(
        &self,
        job: &DownloadJob,
        item: &MediaItem,
        resolved: ResolvedSource,
    ) -> Result<(), DownloadError> {
        self.inner.store.upsert(job).await?;
        let mut table = self.inner.table();
        table.order.push(job.id);
        table.entries.insert(
            job.id,
            JobEntry {
                job: job.clone(),
                metadata: Some(item.clone()),
                source: Some(resolved),
                control: None,
                final_path: None,
            },
        );
        Ok(())
    }

    /// Replaces the resolved target of a job (used after a restart, before resuming).
    pub async fn set_source(&self, id: JobId, source: ResolvedSource) -> Result<(), DownloadError> {
        let mut table = self.inner.table();
        let entry = table
            .entries
            .get_mut(&id)
            .ok_or(DownloadError::UnknownJob { job_id: id })?;
        entry.source = Some(source);
        Ok(())
    }

    /// Pauses a queued or running job. A running transfer keeps its `.part` file.
    pub async fn pause(&self, id: JobId) -> Result<(), DownloadError> {
        let (state, control) = self.state_and_control(id)?;
        match state {
            DownloadState::Paused => Ok(()),
            DownloadState::Queued => {
                let partial = self.partial_path_if_present(id).await;
                let job = self
                    .inner
                    .apply(id, DownloadState::Paused, |job| {
                        job.partial_path = partial;
                    })?
                    .ok_or(DownloadError::UnknownJob { job_id: id })?;
                self.inner.persist(&job).await;
                self.inner
                    .emit(DownloadEvent::StateChanged {
                        job_id: id,
                        state: DownloadState::Paused,
                    })
                    .await;
                Ok(())
            }
            DownloadState::Downloading => {
                if let Some((intent, cancel)) = control {
                    set_intent(&intent, CancelIntent::Pause);
                    cancel.cancel();
                }
                Ok(())
            }
            other => Err(DownloadError::InvalidTransition {
                from: other,
                to: DownloadState::Paused,
            }),
        }
    }

    /// Re-queues a paused job. The caller must have a resolved source (see [`Self::set_source`]).
    pub async fn resume(&self, id: JobId) -> Result<(), DownloadError> {
        match self.state_and_source(id)? {
            (DownloadState::Queued | DownloadState::Downloading, _) => Ok(()),
            (DownloadState::Paused, false) => Err(DownloadError::configuration(
                "the download URL must be resolved again before resuming",
            )),
            (DownloadState::Paused, true) => self.requeue(id, |_job| {}).await,
            (other, _) => Err(DownloadError::InvalidTransition {
                from: other,
                to: DownloadState::Queued,
            }),
        }
    }

    /// Cancels a job and discards its `.part` file. A completed file is left alone
    /// (`remove` deletes it).
    pub async fn cancel(&self, id: JobId) -> Result<(), DownloadError> {
        let (state, control) = self.state_and_control(id)?;
        match state {
            DownloadState::Cancelled => Ok(()),
            DownloadState::Downloading => {
                if let Some((intent, cancel)) = control {
                    set_intent(&intent, CancelIntent::Cancel);
                    cancel.cancel();
                }
                Ok(())
            }
            DownloadState::Completed => Err(DownloadError::InvalidTransition {
                from: state,
                to: DownloadState::Cancelled,
            }),
            _ => {
                self.discard_part_file(id).await;
                let job = self
                    .inner
                    .apply(id, DownloadState::Cancelled, |job| {
                        job.partial_path = None;
                        job.last_error = None;
                    })?
                    .ok_or(DownloadError::UnknownJob { job_id: id })?;
                self.inner.persist(&job).await;
                self.inner
                    .emit(DownloadEvent::StateChanged {
                        job_id: id,
                        state: DownloadState::Cancelled,
                    })
                    .await;
                Ok(())
            }
        }
    }

    /// Re-queues a failed job.
    pub async fn retry(&self, id: JobId) -> Result<(), DownloadError> {
        let (state, has_source) = self.state_and_source(id)?;
        if state != DownloadState::Failed {
            return Err(DownloadError::InvalidTransition {
                from: state,
                to: DownloadState::Queued,
            });
        }
        if !has_source {
            return Err(DownloadError::configuration(
                "the download URL must be resolved again before retrying",
            ));
        }
        self.requeue(id, |job| job.last_error = None).await
    }

    /// Drops the job from the queue.
    ///
    /// The `.part` file always goes away — nothing owns it any more and reconciliation would
    /// delete it as an orphan. `delete_file` additionally deletes the completed media file;
    /// [`DownloadEvent::Removed::file_deleted`] reports whether that happened.
    pub async fn remove(&self, id: JobId, delete_file: bool) -> Result<(), DownloadError> {
        let (part, final_path, control) = {
            let mut table = self.inner.table();
            let entry = table
                .entries
                .remove(&id)
                .ok_or(DownloadError::UnknownJob { job_id: id })?;
            table.order.retain(|queued| *queued != id);
            let part = path::part_path(&entry.job.options.destination_dir, id);
            let final_path = entry.final_path.clone();
            (part, final_path, entry.control)
        };

        if let Some(control) = control {
            set_intent(&control.intent, CancelIntent::Remove);
            control.cancel.cancel();
            if let Some(handle) = control.handle {
                let _ = tokio::time::timeout(WORKER_GRACE, handle).await;
            }
        }

        remove_file_if_present(&part).await;
        let mut file_deleted = false;
        if delete_file {
            let target = match final_path {
                Some(path) => Some(path),
                None => self.find_completed_file(id).await,
            };
            if let Some(path) = target {
                file_deleted = remove_file_if_present(&path).await;
            }
        }

        self.inner.store.delete(id).await?;
        self.inner
            .emit(DownloadEvent::Removed {
                job_id: id,
                file_deleted,
            })
            .await;
        self.pump().await;
        Ok(())
    }

    /// Current queue state, in insertion order.
    pub fn snapshot(&self) -> Vec<DownloadJob> {
        let table = self.inner.table();
        table
            .order
            .iter()
            .filter_map(|id| table.entries.get(id))
            .map(|entry| entry.job.clone())
            .collect()
    }

    /// Loads the persisted queue and applies the startup rules from `docs/DOWNLOADS.md`.
    pub async fn reconcile(&self) -> Result<ReconcileReport, DownloadError> {
        let stored = self.inner.store.load_all().await?;
        let mut report = ReconcileReport {
            jobs_loaded: stored.len(),
            ..ReconcileReport::default()
        };

        self.adopt_stored_jobs(stored);
        report.repaused = self.repair_open_jobs().await?;
        report.missing_files = self.repair_completed_jobs().await?;
        report.orphans_deleted = self.delete_orphan_parts().await;

        Ok(report)
    }

    /// Puts every persisted row the queue does not know about into the job table.
    fn adopt_stored_jobs(&self, stored: Vec<DownloadJob>) {
        let mut table = self.inner.table();
        for job in stored {
            if table.entries.contains_key(&job.id) {
                continue;
            }
            table.order.push(job.id);
            table.entries.insert(
                job.id,
                JobEntry {
                    job,
                    metadata: None,
                    source: None,
                    control: None,
                    final_path: None,
                },
            );
        }
    }

    /// Demotes `Queued`/`Downloading` rows to `Paused`, re-reading each `.part` size into
    /// progress, and returns how many rows were repaired.
    async fn repair_open_jobs(&self) -> Result<usize, DownloadError> {
        let mut repaired = 0;
        for job in self.jobs_in_states(&[DownloadState::Queued, DownloadState::Downloading]) {
            let part = path::part_path(&job.options.destination_dir, job.id);
            let size = tokio::fs::metadata(&part).await.map(|meta| meta.len()).ok();
            let Some(updated) = self.inner.apply(job.id, DownloadState::Paused, |job| {
                job.progress.downloaded_bytes = size.unwrap_or(0);
                job.partial_path = size.map(|_| part.clone());
            })?
            else {
                continue;
            };
            self.inner.persist(&updated).await;
            self.inner
                .emit(DownloadEvent::StateChanged {
                    job_id: job.id,
                    state: DownloadState::Paused,
                })
                .await;
            repaired += 1;
        }
        Ok(repaired)
    }

    /// Remembers the file of every `Completed` row that still has one, and demotes the rows whose
    /// file vanished to `Failed(MissingFile)`. Returns how many rows were demoted.
    async fn repair_completed_jobs(&self) -> Result<usize, DownloadError> {
        let mut demoted = 0;
        for job in self.jobs_in_states(&[DownloadState::Completed]) {
            match self.find_completed_file(job.id).await {
                Some(file) => self.remember_final_path(job.id, file),
                None => {
                    if self.record_missing_file(job.id).await? {
                        demoted += 1;
                    }
                }
            }
        }
        Ok(demoted)
    }

    fn remember_final_path(&self, id: JobId, file: PathBuf) {
        self.inner.remember_final_path(id, file);
    }

    /// Demotes one completed job whose file vanished and announces the failure once.
    /// Returns `false` when the job was removed while reconciliation was running.
    async fn record_missing_file(&self, id: JobId) -> Result<bool, DownloadError> {
        let Some(updated) = self.inner.apply(id, DownloadState::Failed, |job| {
            job.last_error = Some(MISSING_FILE_REASON.to_owned());
            job.partial_path = None;
            job.progress.downloaded_bytes = 0;
        })?
        else {
            return Ok(false);
        };
        self.inner.persist(&updated).await;
        self.inner
            .emit(DownloadEvent::StateChanged {
                job_id: id,
                state: DownloadState::Failed,
            })
            .await;
        self.inner
            .emit(DownloadEvent::Failed {
                job_id: id,
                reason: MISSING_FILE_REASON.to_owned(),
                retryable: false,
            })
            .await;
        Ok(true)
    }

    /// Deletes `*.part` files that belong to no known job, in every directory the queue uses.
    async fn delete_orphan_parts(&self) -> usize {
        let (dirs, known) = self.orphan_scan_scope();
        let mut deleted = 0;
        for dir in dirs {
            deleted += delete_orphan_parts(&dir, &known).await;
        }
        deleted
    }

    /// Directories a `.part` file can live in, plus the job ids allowed to own one.
    fn orphan_scan_scope(&self) -> (BTreeSet<PathBuf>, HashSet<JobId>) {
        let table = self.inner.table();
        let mut dirs = BTreeSet::new();
        if !self.inner.defaults.destination_dir.as_os_str().is_empty() {
            dirs.insert(self.inner.defaults.destination_dir.clone());
        }
        for entry in table.entries.values() {
            dirs.insert(entry.job.options.destination_dir.clone());
        }
        let known: HashSet<JobId> = table.entries.keys().copied().collect();
        (dirs, known)
    }

    /// Cancels every running transfer (`Paused` semantics: the `.part` file is kept) and waits
    /// for the workers to stop.
    pub async fn shutdown(&self) {
        let handles: Vec<JoinHandle<()>> = {
            let mut table = self.inner.table();
            let mut handles = Vec::new();
            for entry in table.entries.values_mut() {
                let Some(control) = entry.control.as_mut() else {
                    continue;
                };
                set_intent(&control.intent, CancelIntent::Shutdown);
                control.cancel.cancel();
                if let Some(handle) = control.handle.take() {
                    handles.push(handle);
                }
            }
            handles
        };
        for handle in handles {
            let _ = tokio::time::timeout(WORKER_GRACE, handle).await;
        }
    }

    fn duplicate_of(&self, candidate: &DownloadJob) -> Option<JobId> {
        let key = candidate.dedupe_key();
        let table = self.inner.table();
        table
            .entries
            .values()
            .find(|entry| blocks_duplicates(entry.job.state) && entry.job.dedupe_key() == key)
            .map(|entry| entry.job.id)
    }

    /// Current state of `id`, plus whether a resolved source is available for it.
    fn state_and_source(&self, id: JobId) -> Result<(DownloadState, bool), DownloadError> {
        let table = self.inner.table();
        let entry = table
            .entries
            .get(&id)
            .ok_or(DownloadError::UnknownJob { job_id: id })?;
        Ok((entry.job.state, entry.source.is_some()))
    }

    /// Moves a validated job back to `Queued`, persists it, announces it and pumps the queue.
    async fn requeue<F>(&self, id: JobId, change: F) -> Result<(), DownloadError>
    where
        F: FnOnce(&mut DownloadJob),
    {
        let job = self
            .inner
            .apply(id, DownloadState::Queued, change)?
            .ok_or(DownloadError::UnknownJob { job_id: id })?;
        self.inner.persist(&job).await;
        self.inner
            .emit(DownloadEvent::StateChanged {
                job_id: id,
                state: DownloadState::Queued,
            })
            .await;
        self.pump().await;
        Ok(())
    }

    fn state_and_control(
        &self,
        id: JobId,
    ) -> Result<(DownloadState, Option<CancelHandle>), DownloadError> {
        let table = self.inner.table();
        let entry = table
            .entries
            .get(&id)
            .ok_or(DownloadError::UnknownJob { job_id: id })?;
        let control = entry
            .control
            .as_ref()
            .map(|control| (Arc::clone(&control.intent), control.cancel.clone()));
        Ok((entry.job.state, control))
    }

    fn jobs_in_states(&self, states: &[DownloadState]) -> Vec<DownloadJob> {
        let table = self.inner.table();
        table
            .order
            .iter()
            .filter_map(|id| table.entries.get(id))
            .filter(|entry| states.contains(&entry.job.state))
            .map(|entry| entry.job.clone())
            .collect()
    }

    async fn partial_path_if_present(&self, id: JobId) -> Option<PathBuf> {
        let dir = {
            let table = self.inner.table();
            table.entries.get(&id)?.job.options.destination_dir.clone()
        };
        let part = path::part_path(&dir, id);
        tokio::fs::metadata(&part).await.ok().map(|_| part)
    }

    async fn discard_part_file(&self, id: JobId) {
        let dir = {
            let table = self.inner.table();
            match table.entries.get(&id) {
                Some(entry) => entry.job.options.destination_dir.clone(),
                None => return,
            }
        };
        remove_file_if_present(&path::part_path(&dir, id)).await;
    }

    /// Finds the completed file for `job_id`: the remembered path when known, otherwise a scan
    /// for `<job uuid>-*` inside the job's destination directory.
    async fn find_completed_file(&self, id: JobId) -> Option<PathBuf> {
        let dir = {
            let table = self.inner.table();
            let entry = table.entries.get(&id)?;
            if let Some(path) = &entry.final_path {
                return Some(path.clone());
            }
            entry.job.options.destination_dir.clone()
        };
        let mut entries = tokio::fs::read_dir(&dir).await.ok()?;
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            if path::is_job_file_name(&name, id) {
                return Some(entry.path());
            }
        }
        None
    }

    /// Starts every queued job that fits the concurrency bound.
    async fn pump(&self) {
        self.inner.pump().await;
    }
}

impl Inner {
    fn table(&self) -> MutexGuard<'_, JobTable> {
        self.table
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    async fn emit(&self, event: DownloadEvent) {
        if self.out.send(event).await.is_err() {
            tracing::debug!("download event dropped: the consumer is gone");
        }
    }

    /// Persists a job, downgrading a store failure to a warning: the transfer state in memory is
    /// still authoritative for this session, and a failed write must not abort a download.
    async fn persist(&self, job: &DownloadJob) {
        if let Err(error) = self.store.upsert(job).await {
            tracing::warn!(%error, job_id = %job.id, "could not persist the download job");
        }
    }

    /// Validates and applies `next`, then runs `change` on the job.
    ///
    /// Returns `Ok(None)` when the job is gone (removed while the worker was running).
    fn apply<F>(
        &self,
        id: JobId,
        next: DownloadState,
        change: F,
    ) -> Result<Option<DownloadJob>, DownloadError>
    where
        F: FnOnce(&mut DownloadJob),
    {
        let mut table = self.table();
        let Some(entry) = table.entries.get_mut(&id) else {
            return Ok(None);
        };
        transition(&mut entry.job, next, now_unix())?;
        change(&mut entry.job);
        entry.job.updated_at_unix = now_unix();
        Ok(Some(entry.job.clone()))
    }

    /// The resolved target of `id`, or a configuration error when it was never set.
    fn source_for(&self, id: JobId) -> Result<ResolvedSource, DownloadError> {
        let table = self.table();
        table
            .entries
            .get(&id)
            .and_then(|entry| entry.source.clone())
            .ok_or_else(|| DownloadError::configuration("the download URL was never resolved"))
    }

    /// Remembers where a completed file was promoted to, so `remove` and later scans agree.
    fn remember_final_path(&self, id: JobId, file: PathBuf) {
        if let Some(entry) = self.table().entries.get_mut(&id) {
            entry.final_path = Some(file);
        }
    }

    /// Validates, applies and persists one state change.
    ///
    /// Returns `None` when the job is gone (removed while the worker ran) or when the state
    /// machine rejected the move; both cases mean the caller must stop working on this job.
    async fn commit<F>(&self, id: JobId, next: DownloadState, change: F) -> Option<DownloadJob>
    where
        F: FnOnce(&mut DownloadJob),
    {
        match self.apply(id, next, change) {
            Ok(Some(job)) => {
                self.persist(&job).await;
                Some(job)
            }
            Ok(None) => None,
            Err(error) => {
                tracing::warn!(%error, job_id = %id, "could not record the new download state");
                None
            }
        }
    }

    /// One scheduler pass: reserve a slot per startable job and spawn its worker.
    ///
    /// No lock is held across the awaits: [`Self::reserve_next`] performs the whole
    /// check-and-reserve under the table mutex, so overlapping passes cannot double-start a job.
    async fn pump(self: &Arc<Self>) {
        while let Some(reservation) = self.reserve_next() {
            let id = reservation.job.id;
            let job = reservation.job.clone();
            self.emit(DownloadEvent::StateChanged {
                job_id: id,
                state: DownloadState::Downloading,
            })
            .await;
            self.persist(&job).await;

            let handle = tokio::spawn(run_job(Arc::clone(self), reservation));
            if let Some(entry) = self.table().entries.get_mut(&id) {
                if let Some(control) = entry.control.as_mut() {
                    control.handle = Some(handle);
                }
            }
        }
    }

    /// Picks the first queued job with spare capacity and reserves a slot for it.
    fn reserve_next(&self) -> Option<Reservation> {
        let mut table = self.table();
        let active = table.active;

        let candidate = table.order.iter().copied().find(|id| {
            let Some(entry) = table.entries.get(id) else {
                return false;
            };
            entry.job.state == DownloadState::Queued
                && entry.source.is_some()
                && entry.job.options.max_concurrent.max(1) > active
        })?;

        let entry = table.entries.get_mut(&candidate)?;
        // The state was `Queued` a moment ago; a rejected transition means someone else already
        // took it, so skipping the slot is the right answer.
        transition(&mut entry.job, DownloadState::Downloading, now_unix()).ok()?;
        let cancel = CancelToken::new();
        let intent = Arc::new(Mutex::new(CancelIntent::Pause));
        entry.control = Some(Control {
            cancel: cancel.clone(),
            intent: Arc::clone(&intent),
            handle: None,
        });
        let job = entry.job.clone();
        table.active += 1;
        Some(Reservation {
            job,
            cancel,
            intent,
        })
    }
}

/// A worker future, boxed so the compiler can prove it is `Send`.
///
/// The worker calls [`Inner::pump`], which spawns workers: without the explicit box that
/// recursion makes the `Send` requirement circular.
type WorkerFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

fn run_job(inner: Arc<Inner>, reservation: Reservation) -> WorkerFuture {
    Box::pin(async move {
        let job = reservation.job;
        let id = job.id;
        let result = execute(&inner, &job, &reservation.cancel).await;
        finish(&inner, &job, result, &reservation.intent).await;

        {
            let mut table = inner.table();
            table.active = table.active.saturating_sub(1);
            if let Some(entry) = table.entries.get_mut(&id) {
                entry.control = None;
            }
        }
        inner.pump().await;
    })
}

/// Runs one transfer. The manager always keeps the `.part` file here and applies the cancel
/// intent in [`finish`], because the pause/cancel decision is only known when the cancel fires.
async fn execute(
    inner: &Arc<Inner>,
    job: &DownloadJob,
    cancel: &CancelToken,
) -> Result<TransferOutcome, DownloadError> {
    let source = inner.source_for(job.id)?;

    let dir = job.options.destination_dir.clone();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|error| DownloadError::io(&dir, error))?;

    let part_path = path::part_path(&dir, job.id);
    let final_path =
        path::destination_for(&dir, job.id, &job.item_name, source.container.as_deref());
    disk_check(
        &dir,
        bytes_still_needed(job, &source),
        job.options.min_free_bytes,
    )?;

    let request = transfer_request(&source);
    let outcome = Transfer::new(
        &inner.http,
        &request,
        TransferTarget::new(&part_path, &final_path).resuming(job.options.resume_policy),
        cancel,
    )
    .with_cancel_behaviour(CancelBehaviour::KeepPart)
    .run(progress_callback(inner, job.id))
    .await?;

    inner.remember_final_path(job.id, outcome.file_path.clone());
    Ok(outcome)
}

/// How many bytes this attempt still has to write, for the free-space preflight.
fn bytes_still_needed(job: &DownloadJob, source: &ResolvedSource) -> u64 {
    source
        .expected_total_bytes
        .map(|total| total.saturating_sub(job.progress.downloaded_bytes))
        .unwrap_or(0)
}

fn transfer_request(source: &ResolvedSource) -> DownloadRequest {
    DownloadRequest {
        url: source.url.clone(),
        bearer_token: source.bearer_token.clone(),
        expected_total_bytes: source.expected_total_bytes,
        headers: source.headers.clone(),
    }
}

/// Bridges transfer events to the job table and the UI, without blocking the worker.
fn progress_callback(
    inner: &Arc<Inner>,
    job_id: JobId,
) -> impl FnMut(TransferEvent) + Send + 'static {
    let sink = ProgressSink {
        inner: Arc::clone(inner),
        job_id,
    };
    move |event: TransferEvent| match event {
        TransferEvent::Progress(progress) => sink.record(progress),
        other => tracing::trace!(job_id = %job_id, "transfer event {other:?}"),
    }
}

/// Writes progress into the job table and forwards it to the UI without ever blocking a worker.
struct ProgressSink {
    inner: Arc<Inner>,
    job_id: JobId,
}

impl ProgressSink {
    fn record(&self, progress: DownloadProgress) {
        {
            let mut table = self.inner.table();
            if let Some(entry) = table.entries.get_mut(&self.job_id) {
                entry.job.progress = progress;
                entry.job.updated_at_unix = now_unix();
            }
        }
        let event = DownloadEvent::Progress {
            job_id: self.job_id,
            progress,
        };
        if self.inner.out.try_send(event).is_err() {
            // A full channel drops this sample; the next one (or the terminal state event, which
            // is sent with back-pressure) still reaches the UI.
            tracing::trace!(job_id = %self.job_id, "progress sample dropped: channel full");
        }
    }
}

/// Records the terminal outcome of one worker: completed, paused/cancelled, or failed.
async fn finish(
    inner: &Arc<Inner>,
    job: &DownloadJob,
    result: Result<TransferOutcome, DownloadError>,
    intent: &Arc<Mutex<CancelIntent>>,
) {
    match result {
        Ok(outcome) => record_completed(inner, job, outcome).await,
        Err(DownloadError::Cancelled) => record_cancelled(inner, job, intent).await,
        Err(error) => record_failed(inner, job, error).await,
    }
}

/// Promotes the job to `Completed` and publishes it to the offline catalogue.
async fn record_completed(inner: &Arc<Inner>, job: &DownloadJob, outcome: TransferOutcome) {
    let metadata = {
        let table = inner.table();
        table
            .entries
            .get(&job.id)
            .and_then(|entry| entry.metadata.clone())
    };
    let offline = offline_item(job, metadata.as_ref(), &outcome);
    if inner
        .commit(job.id, DownloadState::Completed, |job| {
            job.progress.downloaded_bytes = outcome.bytes_written;
            job.progress.total_bytes = Some(outcome.bytes_written);
            job.progress.bytes_per_second = None;
            job.partial_path = None;
            job.last_error = None;
        })
        .await
        .is_none()
    {
        return;
    }
    if let Err(error) = inner.store.save_offline(&offline).await {
        tracing::warn!(%error, job_id = %job.id, "could not save the offline item");
    }
    inner
        .emit(DownloadEvent::StateChanged {
            job_id: job.id,
            state: DownloadState::Completed,
        })
        .await;
    inner
        .emit(DownloadEvent::Completed {
            job_id: job.id,
            offline: Box::new(offline),
        })
        .await;
}

/// Turns a cancelled transfer into the state the caller asked for: `Paused` keeps the `.part`
/// file, `Cancelled` (and `Remove`) discards it.
async fn record_cancelled(
    inner: &Arc<Inner>,
    job: &DownloadJob,
    intent: &Arc<Mutex<CancelIntent>>,
) {
    let part = path::part_path(&job.options.destination_dir, job.id);
    let next = match *lock(intent) {
        CancelIntent::Pause | CancelIntent::Shutdown => DownloadState::Paused,
        CancelIntent::Cancel | CancelIntent::Remove => DownloadState::Cancelled,
    };
    if matches!(next, DownloadState::Cancelled) {
        remove_file_if_present(&part).await;
    }
    let partial = match next {
        DownloadState::Paused => Some(part),
        _ => None,
    };
    if inner
        .commit(job.id, next, |job| {
            job.partial_path = partial;
        })
        .await
        .is_none()
    {
        return;
    }
    inner
        .emit(DownloadEvent::StateChanged {
            job_id: job.id,
            state: next,
        })
        .await;
}

/// Marks the job `Failed`, keeping the `.part` file so a retry can resume it.
async fn record_failed(inner: &Arc<Inner>, job: &DownloadJob, error: DownloadError) {
    let part = path::part_path(&job.options.destination_dir, job.id);
    let reason = error.user_message();
    let retryable = error.is_retryable();
    tracing::warn!(%error, job_id = %job.id, "download failed");
    if inner
        .commit(job.id, DownloadState::Failed, |job| {
            job.last_error = Some(reason.clone());
            job.attempts = job.attempts.saturating_add(1);
            job.partial_path = Some(part);
        })
        .await
        .is_none()
    {
        return;
    }
    inner
        .emit(DownloadEvent::StateChanged {
            job_id: job.id,
            state: DownloadState::Failed,
        })
        .await;
    inner
        .emit(DownloadEvent::Failed {
            job_id: job.id,
            reason,
            retryable,
        })
        .await;
}

fn offline_item(
    job: &DownloadJob,
    metadata: Option<&MediaItem>,
    outcome: &TransferOutcome,
) -> OfflineMediaItem {
    OfflineMediaItem {
        item_id: job.item_id.clone(),
        server_id: job.server_id,
        name: job.item_name.clone(),
        kind: job.kind,
        series_name: metadata.and_then(|item| item.series_name.clone()),
        season_name: metadata.and_then(|item| item.season_name.clone()),
        index_number: metadata.and_then(|item| item.index_number),
        parent_index_number: metadata.and_then(|item| item.parent_index_number),
        production_year: metadata.and_then(|item| item.production_year),
        run_time_ticks: metadata.and_then(|item| item.run_time_ticks),
        file_path: outcome.file_path.clone(),
        size_bytes: outcome.bytes_written,
        container: None,
        downloaded_at_unix: now_unix(),
        resume_position_ticks: Ticks::default(),
    }
}

/// States that block a second job for the same server/item/rendition.
fn blocks_duplicates(state: DownloadState) -> bool {
    matches!(
        state,
        DownloadState::Queued
            | DownloadState::Downloading
            | DownloadState::Paused
            | DownloadState::Completed
    )
}

async fn delete_orphan_parts(dir: &Path, known: &HashSet<JobId>) -> usize {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return 0;
    };
    let mut deleted = 0;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(owner) = path::job_id_from_part_name(&name) else {
            continue;
        };
        if known.contains(&owner) {
            continue;
        }
        match tokio::fs::remove_file(entry.path()).await {
            Ok(()) => {
                tracing::debug!(file = %name, "deleted an orphan partial download");
                deleted += 1;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(file = %name, %error, "could not delete an orphan partial download");
            }
        }
    }
    deleted
}

async fn remove_file_if_present(path: &Path) -> bool {
    match tokio::fs::remove_file(path).await {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "could not delete a download file");
            false
        }
    }
}

fn set_intent(intent: &Arc<Mutex<CancelIntent>>, next: CancelIntent) {
    *lock(intent) = next;
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock_server::{MockResponse, MockServer};
    use rustflix_domain::{ItemId, MediaKind};
    use std::time::Duration;
    use tempfile::TempDir;
    use tokio::sync::mpsc;

    const TIMEOUT: Duration = Duration::from_secs(10);

    struct Harness {
        manager: DownloadManager,
        store: Arc<InMemoryStore>,
        server: MockServer,
        rx: mpsc::Receiver<DownloadEvent>,
        dir: TempDir,
        server_id: ServerId,
    }

    impl Harness {
        async fn new(script: Vec<MockResponse>) -> Self {
            Self::with_concurrency(script, 1).await
        }

        async fn with_concurrency(script: Vec<MockResponse>, max_concurrent: usize) -> Self {
            let server = MockServer::start(script).await;
            let store = Arc::new(InMemoryStore::new());
            let (tx, rx) = mpsc::channel(64);
            let dir = TempDir::new().expect("temp dir");
            let manager = DownloadManager::new(
                DownloadOptions {
                    destination_dir: dir.path().to_path_buf(),
                    max_concurrent,
                    min_free_bytes: 0,
                    ..DownloadOptions::default()
                },
                Arc::clone(&store) as Arc<dyn DownloadStore>,
                Client::new(),
                tx,
            );
            Self {
                manager,
                store,
                server,
                rx,
                dir,
                server_id: ServerId::new(),
            }
        }

        fn item(&self, id: &str, name: &str) -> MediaItem {
            MediaItem::new(ItemId::new(id), name, MediaKind::Movie)
        }

        fn options(&self, max_concurrent: usize) -> DownloadOptions {
            DownloadOptions {
                destination_dir: self.dir.path().to_path_buf(),
                max_concurrent,
                min_free_bytes: 0,
                ..DownloadOptions::default()
            }
        }

        fn resolved(&self) -> ResolvedSource {
            ResolvedSource::new(self.server.url("/Items/abc/Download"))
                .with_token("secret-token")
                .with_container("mkv")
        }

        async fn enqueue(&self, id: &str, name: &str, max_concurrent: usize) -> JobId {
            self.manager
                .enqueue(
                    self.server_id,
                    &self.item(id, name),
                    self.options(max_concurrent),
                    self.resolved(),
                )
                .await
                .expect("enqueue")
        }

        async fn next_event(&mut self) -> DownloadEvent {
            tokio::time::timeout(TIMEOUT, self.rx.recv())
                .await
                .expect("event within the timeout")
                .expect("channel open")
        }

        /// Reads until a job reaches `state`, collecting every event on the way.
        async fn wait_for_state(&mut self, id: JobId, state: DownloadState) -> Vec<DownloadEvent> {
            let mut seen = Vec::new();
            loop {
                let event = self.next_event().await;
                let reached = matches!(
                    &event,
                    DownloadEvent::StateChanged { job_id, state: current }
                        if *job_id == id && *current == state
                );
                seen.push(event);
                if reached {
                    return seen;
                }
            }
        }

        /// Highest number of the given jobs that were `Downloading` at the same time, measured on
        /// the event stream (deterministic, unlike counting server connections).
        async fn peak_simultaneous_downloads(&mut self, ids: &[JobId]) -> usize {
            let mut pending: Vec<JobId> = ids.to_vec();
            let mut active = 0usize;
            let mut peak = 0usize;
            while !pending.is_empty() {
                let DownloadEvent::StateChanged { job_id, state } = self.next_event().await else {
                    continue;
                };
                if !ids.contains(&job_id) {
                    continue;
                }
                match state {
                    DownloadState::Downloading => {
                        active += 1;
                        peak = peak.max(active);
                    }
                    DownloadState::Completed | DownloadState::Failed | DownloadState::Cancelled => {
                        pending.retain(|id| *id != job_id);
                        active = active.saturating_sub(1);
                    }
                    DownloadState::Queued | DownloadState::Paused => {}
                }
            }
            peak
        }

        fn job(&self, id: JobId) -> DownloadJob {
            self.manager
                .snapshot()
                .into_iter()
                .find(|job| job.id == id)
                .expect("job in the queue")
        }
    }

    fn partial_body() -> MockResponse {
        MockResponse::ok(vec![9u8; 4096]).chunked(512, 15)
    }

    #[tokio::test]
    async fn a_successful_job_emits_the_documented_event_sequence() {
        let mut harness = Harness::new(vec![MockResponse::ok(b"hello".to_vec())]).await;
        let id = harness.enqueue("movie", "Movie", 1).await;

        let mut events = Vec::new();
        loop {
            let event = harness.next_event().await;
            let done = matches!(&event, DownloadEvent::Completed { .. });
            events.push(event);
            if done {
                break;
            }
        }

        assert!(matches!(
            events.first(),
            Some(DownloadEvent::Queued { job_id, .. }) if *job_id == id
        ));
        let states: Vec<DownloadState> = events
            .iter()
            .filter_map(|event| match event {
                DownloadEvent::StateChanged { job_id, state } if *job_id == id => Some(*state),
                _ => None,
            })
            .collect();
        assert_eq!(
            states,
            vec![DownloadState::Downloading, DownloadState::Completed]
        );
        assert!(events.iter().any(
            |event| matches!(event, DownloadEvent::Progress { job_id: probe, .. } if *probe == id)
        ));
        let last = events.last().expect("completed event");
        match last {
            DownloadEvent::Completed { offline, .. } => {
                assert_eq!(offline.name, "Movie");
                assert_eq!(offline.size_bytes, 5);
                assert!(offline.file_path.exists(), "the file is promoted");
                assert!(offline
                    .file_path
                    .file_name()
                    .expect("name")
                    .to_string_lossy()
                    .starts_with(&format!("{id}-")));
            }
            other => panic!("unexpected last event: {other:?}"),
        }

        let job = harness.job(id);
        assert_eq!(job.state, DownloadState::Completed);
        assert_eq!(job.progress.downloaded_bytes, 5);
        assert_eq!(job.progress.total_bytes, Some(5));
        assert!(job.partial_path.is_none());
        assert_eq!(harness.store.offline_items().await.len(), 1);
    }

    #[tokio::test]
    async fn duplicate_enqueue_returns_the_existing_job() {
        let mut harness = Harness::new(vec![MockResponse::ok(b"hello".to_vec())]).await;
        let id = harness.enqueue("movie", "Movie", 1).await;
        let duplicate = harness.enqueue("movie", "Movie", 1).await;
        assert_eq!(duplicate, id);
        let _ = harness.wait_for_state(id, DownloadState::Completed).await;

        // A completed job still blocks a duplicate.
        assert_eq!(harness.enqueue("movie", "Movie", 1).await, id);
        assert_eq!(harness.manager.snapshot().len(), 1);
        assert_eq!(harness.server.request_count(), 1);
    }

    #[tokio::test]
    async fn enqueue_inherits_the_default_destination() {
        let mut harness = Harness::new(vec![MockResponse::ok(b"hello".to_vec())]).await;
        let id = harness
            .manager
            .enqueue(
                harness.server_id,
                &harness.item("movie", "Movie"),
                DownloadOptions::default(),
                harness.resolved(),
            )
            .await
            .expect("enqueue");
        assert_eq!(harness.job(id).options.destination_dir, harness.dir.path());
        harness.wait_for_state(id, DownloadState::Completed).await;
    }

    #[tokio::test]
    async fn transcoded_sources_are_rejected() {
        let harness = Harness::new(vec![]).await;
        let mut options = harness.options(1);
        options.source = DownloadSource::Transcoded {
            profile_id: "720p".to_owned(),
        };
        let error = harness
            .manager
            .enqueue(
                harness.server_id,
                &harness.item("movie", "Movie"),
                options,
                harness.resolved(),
            )
            .await
            .expect_err("transcoded is out of scope");
        assert!(matches!(error, DownloadError::UnsupportedSource { .. }));
        assert!(harness.manager.snapshot().is_empty());
    }

    #[tokio::test]
    async fn enqueue_without_a_destination_is_a_configuration_error() {
        let (tx, _rx) = mpsc::channel(8);
        let store: Arc<dyn DownloadStore> = Arc::new(InMemoryStore::new());
        let manager = DownloadManager::new(DownloadOptions::default(), store, Client::new(), tx);
        let item = MediaItem::new(ItemId::new("movie"), "Movie", MediaKind::Movie);
        let url = Url::parse("http://127.0.0.1:9/Items/movie/Download").expect("url");
        let error = manager
            .enqueue(
                ServerId::new(),
                &item,
                DownloadOptions::default(),
                ResolvedSource::new(url),
            )
            .await
            .expect_err("no destination directory");
        assert!(matches!(error, DownloadError::Configuration { .. }));
    }

    #[tokio::test]
    async fn concurrency_limit_is_honoured() {
        let mut harness =
            Harness::with_concurrency(vec![partial_body(), partial_body(), partial_body()], 1)
                .await;
        let first = harness.enqueue("a", "A", 1).await;
        let second = harness.enqueue("b", "B", 1).await;
        let third = harness.enqueue("c", "C", 1).await;

        let peak = harness
            .peak_simultaneous_downloads(&[first, second, third])
            .await;
        assert_eq!(peak, 1, "one transfer at a time by default");
    }

    #[tokio::test]
    async fn a_higher_limit_runs_transfers_in_parallel() {
        let mut harness =
            Harness::with_concurrency(vec![partial_body(), partial_body(), partial_body()], 3)
                .await;
        let first = harness.enqueue("a", "A", 3).await;
        let second = harness.enqueue("b", "B", 3).await;
        let third = harness.enqueue("c", "C", 3).await;

        let peak = harness
            .peak_simultaneous_downloads(&[first, second, third])
            .await;
        assert_eq!(peak, 3, "max_concurrent = 3 runs all three");
    }

    #[tokio::test]
    async fn zero_concurrency_is_clamped_to_one() {
        let mut harness = Harness::new(vec![partial_body()]).await;
        let id = harness.enqueue("a", "A", 0).await;
        assert_eq!(harness.job(id).options.max_concurrent, 1);
        harness.wait_for_state(id, DownloadState::Completed).await;
    }

    #[tokio::test]
    async fn pause_keeps_the_part_file_and_resume_finishes_the_job() {
        let mut harness = Harness::new(vec![
            partial_body(),
            MockResponse::ok(vec![7u8; 4096]).chunked(512, 0),
        ])
        .await;
        let id = harness.enqueue("movie", "Movie", 1).await;

        // Wait until bytes are flowing, then pause.
        loop {
            if matches!(
                harness.next_event().await,
                DownloadEvent::Progress { job_id, progress } if job_id == id && progress.downloaded_bytes > 0
            ) {
                break;
            }
        }
        harness.manager.pause(id).await.expect("pause");
        harness.wait_for_state(id, DownloadState::Paused).await;

        let part = path::part_path(harness.dir.path(), id);
        assert!(part.exists(), "pause keeps the .part file");
        let kept = std::fs::metadata(&part).expect("partial file").len();
        assert!(kept > 0);
        assert_eq!(
            harness.job(id).progress.downloaded_bytes,
            kept,
            "progress reflects the bytes on disk"
        );
        assert!(harness.job(id).partial_path.is_some());

        harness
            .manager
            .set_source(id, harness.resolved())
            .await
            .expect("source");
        harness.manager.resume(id).await.expect("resume");
        harness.wait_for_state(id, DownloadState::Completed).await;

        let job = harness.job(id);
        assert_eq!(job.state, DownloadState::Completed);
        assert!(!part.exists(), "the .part file is promoted");
        assert_eq!(job.progress.downloaded_bytes, 4096);
    }

    #[tokio::test]
    async fn cancel_while_running_discards_the_part_file() {
        let mut harness = Harness::new(vec![partial_body()]).await;
        let id = harness.enqueue("movie", "Movie", 1).await;

        loop {
            if matches!(
                harness.next_event().await,
                DownloadEvent::Progress { job_id, progress } if job_id == id && progress.downloaded_bytes > 0
            ) {
                break;
            }
        }
        harness.manager.cancel(id).await.expect("cancel");
        harness.wait_for_state(id, DownloadState::Cancelled).await;

        assert!(!path::part_path(harness.dir.path(), id).exists());
        assert_eq!(harness.job(id).state, DownloadState::Cancelled);
    }

    #[tokio::test]
    async fn cancel_of_a_queued_job_is_immediate() {
        let mut harness = Harness::with_concurrency(vec![partial_body()], 1).await;
        let first = harness.enqueue("a", "A", 1).await;
        let queued = harness.enqueue("b", "B", 1).await;

        harness.manager.cancel(queued).await.expect("cancel");
        assert_eq!(harness.job(queued).state, DownloadState::Cancelled);

        harness
            .wait_for_state(first, DownloadState::Completed)
            .await;
        assert_eq!(
            harness.server.request_count(),
            1,
            "the queued job never ran"
        );
    }

    #[tokio::test]
    async fn failure_and_retry_requeue_the_job() {
        let mut harness = Harness::new(vec![MockResponse::new(500)]).await;
        let id = harness.enqueue("movie", "Movie", 1).await;

        let events = harness.wait_for_state(id, DownloadState::Failed).await;
        assert!(events.iter().any(|event| matches!(
            event,
            DownloadEvent::StateChanged {
                state: DownloadState::Failed,
                ..
            }
        )));
        let failure = harness.next_event().await;
        assert!(
            matches!(
                failure,
                DownloadEvent::Failed {
                    retryable: true,
                    ..
                }
            ),
            "unexpected event: {failure:?}"
        );
        assert_eq!(harness.job(id).attempts, 1);
        assert!(harness.job(id).last_error.is_some());

        harness.server.push(MockResponse::ok(b"recovered".to_vec()));
        harness.manager.retry(id).await.expect("retry");
        harness.wait_for_state(id, DownloadState::Completed).await;

        let job = harness.job(id);
        assert_eq!(job.state, DownloadState::Completed);
        assert!(job.last_error.is_none());
        assert_eq!(harness.server.request_count(), 2);
    }

    #[tokio::test]
    async fn retry_of_a_completed_job_is_rejected() {
        let mut harness = Harness::new(vec![MockResponse::ok(b"hello".to_vec())]).await;
        let id = harness.enqueue("movie", "Movie", 1).await;
        harness.wait_for_state(id, DownloadState::Completed).await;

        let error = harness.manager.retry(id).await.expect_err("no retry");
        assert!(matches!(
            error,
            DownloadError::InvalidTransition {
                from: DownloadState::Completed,
                to: DownloadState::Queued
            }
        ));
        let error = harness
            .manager
            .pause(id)
            .await
            .expect_err("completed jobs cannot pause");
        assert!(matches!(error, DownloadError::InvalidTransition { .. }));
    }

    #[tokio::test]
    async fn remove_deletes_the_file_when_asked() {
        let mut harness = Harness::new(vec![MockResponse::ok(b"hello".to_vec())]).await;
        let id = harness.enqueue("movie", "Movie", 1).await;
        harness.wait_for_state(id, DownloadState::Completed).await;

        let file = harness.store.offline_items().await[0].file_path.clone();
        assert!(file.exists());

        harness.manager.remove(id, true).await.expect("remove");
        assert!(!file.exists(), "the media file is deleted");
        assert!(harness.manager.snapshot().is_empty());
        assert!(
            !harness.store.offline_items().await.is_empty(),
            "the offline catalogue entry survives remove()"
        );

        let mut removed = false;
        while let Ok(event) = harness.rx.try_recv() {
            if matches!(
                event,
                DownloadEvent::Removed {
                    file_deleted: true,
                    ..
                }
            ) {
                removed = true;
            }
        }
        assert!(removed, "Removed(file_deleted: true) is emitted");
    }

    #[tokio::test]
    async fn remove_can_keep_the_file() {
        let mut harness = Harness::new(vec![MockResponse::ok(b"hello".to_vec())]).await;
        let id = harness.enqueue("movie", "Movie", 1).await;
        harness.wait_for_state(id, DownloadState::Completed).await;
        let file = harness.store.offline_items().await[0].file_path.clone();

        harness.manager.remove(id, false).await.expect("remove");
        assert!(file.exists(), "the media file is kept");
        assert!(!path::part_path(harness.dir.path(), id).exists());
        assert!(harness.manager.snapshot().is_empty());
    }

    #[tokio::test]
    async fn remove_finds_the_file_without_a_resolved_source() {
        // Simulates removing a job restored from the store: the manager only knows the directory.
        let dir = TempDir::new().expect("temp dir");
        let store = Arc::new(InMemoryStore::new());
        let (tx, _rx) = mpsc::channel(8);
        let manager = DownloadManager::new(
            DownloadOptions {
                destination_dir: dir.path().to_path_buf(),
                min_free_bytes: 0,
                ..DownloadOptions::default()
            },
            Arc::clone(&store) as Arc<dyn DownloadStore>,
            Client::new(),
            tx,
        );

        let mut job = DownloadJob::queued(
            ServerId::new(),
            ItemId::new("movie"),
            "Movie",
            MediaKind::Movie,
            DownloadOptions {
                destination_dir: dir.path().to_path_buf(),
                ..DownloadOptions::default()
            },
            0,
        );
        job.state = DownloadState::Completed;
        store.upsert(&job).await.expect("seed");
        let file = path::destination_for(dir.path(), job.id, "Movie", Some("mkv"));
        std::fs::write(&file, b"payload").expect("seed file");

        manager.reconcile().await.expect("reconcile");
        manager.remove(job.id, true).await.expect("remove");
        assert!(!file.exists());
    }

    #[tokio::test]
    async fn remove_of_an_unknown_job_is_an_error() {
        let harness = Harness::new(vec![]).await;
        let error = harness
            .manager
            .remove(JobId::new(), false)
            .await
            .expect_err("unknown job");
        assert!(matches!(error, DownloadError::UnknownJob { .. }));
    }

    #[tokio::test]
    async fn remove_stops_a_running_transfer() {
        let mut harness = Harness::new(vec![partial_body()]).await;
        let id = harness.enqueue("movie", "Movie", 1).await;
        loop {
            if matches!(
                harness.next_event().await,
                DownloadEvent::Progress { job_id, progress } if job_id == id && progress.downloaded_bytes > 0
            ) {
                break;
            }
        }

        harness.manager.remove(id, true).await.expect("remove");
        assert!(harness.manager.snapshot().is_empty());
        assert!(!path::part_path(harness.dir.path(), id).exists());
        assert!(!harness
            .dir
            .path()
            .read_dir()
            .expect("dir")
            .any(|entry| entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .ends_with(".part")));
    }

    #[tokio::test]
    async fn reconcile_repairs_open_jobs_and_completed_rows() {
        let dir = TempDir::new().expect("temp dir");
        let store = Arc::new(InMemoryStore::new());
        let (tx, mut rx) = mpsc::channel(32);
        let manager = DownloadManager::new(
            DownloadOptions {
                destination_dir: dir.path().to_path_buf(),
                min_free_bytes: 0,
                ..DownloadOptions::default()
            },
            Arc::clone(&store) as Arc<dyn DownloadStore>,
            Client::new(),
            tx,
        );

        let seed = |state: DownloadState| {
            let options = DownloadOptions {
                destination_dir: dir.path().to_path_buf(),
                min_free_bytes: 0,
                ..DownloadOptions::default()
            };
            let mut job = DownloadJob::queued(
                ServerId::new(),
                ItemId::new("item"),
                "Movie",
                MediaKind::Movie,
                options,
                0,
            );
            job.state = state;
            job
        };

        let downloading = seed(DownloadState::Downloading);
        let queued = seed(DownloadState::Queued);
        let vanished = seed(DownloadState::Completed);
        store.upsert(&downloading).await.expect("seed");
        store.upsert(&queued).await.expect("seed");
        store.upsert(&vanished).await.expect("seed");

        // A partial file for the downloading job…
        let part = path::part_path(dir.path(), downloading.id);
        std::fs::write(&part, vec![1u8; 700]).expect("seed part");
        // …and an orphan that belongs to no job.
        let orphan = path::part_path(dir.path(), JobId::new());
        std::fs::write(&orphan, vec![2u8; 10]).expect("seed orphan");

        let report = manager.reconcile().await.expect("reconcile");
        assert_eq!(report.jobs_loaded, 3);
        assert_eq!(report.repaused, 2, "queued and downloading both pause");
        assert_eq!(report.missing_files, 1);
        assert_eq!(report.orphans_deleted, 1);
        assert!(!orphan.exists(), "orphan deleted");
        assert!(part.exists(), "an owned .part file survives");

        let jobs = manager.snapshot();
        let find = |id: JobId| jobs.iter().find(|job| job.id == id).cloned().expect("job");

        let repaired = find(downloading.id);
        assert_eq!(repaired.state, DownloadState::Paused);
        assert_eq!(repaired.progress.downloaded_bytes, 700);
        assert_eq!(repaired.partial_path.as_deref(), Some(part.as_path()));

        assert_eq!(find(queued.id).state, DownloadState::Paused);

        let failed = find(vanished.id);
        assert_eq!(failed.state, DownloadState::Failed);
        assert_eq!(failed.last_error.as_deref(), Some(MISSING_FILE_REASON));

        let mut events = Vec::new();
        while let Ok(event) = rx.try_recv() {
            events.push(event);
        }
        assert!(events.iter().any(|event| matches!(
            event,
            DownloadEvent::Failed { reason, retryable: false, .. } if reason == MISSING_FILE_REASON
        )));
    }

    #[tokio::test]
    async fn reconcile_keeps_a_completed_job_whose_file_exists() {
        let dir = TempDir::new().expect("temp dir");
        let store = Arc::new(InMemoryStore::new());
        let (tx, _rx) = mpsc::channel(8);
        let manager = DownloadManager::new(
            DownloadOptions {
                destination_dir: dir.path().to_path_buf(),
                min_free_bytes: 0,
                ..DownloadOptions::default()
            },
            Arc::clone(&store) as Arc<dyn DownloadStore>,
            Client::new(),
            tx,
        );

        let mut job = DownloadJob::queued(
            ServerId::new(),
            ItemId::new("item"),
            "Movie",
            MediaKind::Movie,
            DownloadOptions {
                destination_dir: dir.path().to_path_buf(),
                ..DownloadOptions::default()
            },
            0,
        );
        job.state = DownloadState::Completed;
        store.upsert(&job).await.expect("seed");
        let file = path::destination_for(dir.path(), job.id, "Movie", Some("mkv"));
        std::fs::write(&file, b"payload").expect("seed file");

        let report = manager.reconcile().await.expect("reconcile");
        assert_eq!(report.missing_files, 0);
        assert_eq!(report.orphans_deleted, 0);
        assert_eq!(manager.snapshot()[0].state, DownloadState::Completed);
    }

    #[tokio::test]
    async fn shutdown_pauses_running_transfers_and_keeps_their_part_files() {
        let mut harness = Harness::new(vec![partial_body()]).await;
        let id = harness.enqueue("movie", "Movie", 1).await;
        loop {
            if matches!(
                harness.next_event().await,
                DownloadEvent::Progress { job_id, progress } if job_id == id && progress.downloaded_bytes > 0
            ) {
                break;
            }
        }

        harness.manager.shutdown().await;
        harness.wait_for_state(id, DownloadState::Paused).await;
        assert!(path::part_path(harness.dir.path(), id).exists());
        assert_eq!(harness.job(id).state, DownloadState::Paused);
    }

    #[tokio::test]
    async fn resumed_job_without_a_source_is_a_configuration_error() {
        let dir = TempDir::new().expect("temp dir");
        let store = Arc::new(InMemoryStore::new());
        let (tx, _rx) = mpsc::channel(8);
        let manager = DownloadManager::new(
            DownloadOptions {
                destination_dir: dir.path().to_path_buf(),
                min_free_bytes: 0,
                ..DownloadOptions::default()
            },
            Arc::clone(&store) as Arc<dyn DownloadStore>,
            Client::new(),
            tx,
        );

        let mut job = DownloadJob::queued(
            ServerId::new(),
            ItemId::new("item"),
            "Movie",
            MediaKind::Movie,
            DownloadOptions {
                destination_dir: dir.path().to_path_buf(),
                ..DownloadOptions::default()
            },
            0,
        );
        job.state = DownloadState::Paused;
        store.upsert(&job).await.expect("seed");
        manager.reconcile().await.expect("reconcile");

        let error = manager
            .resume(job.id)
            .await
            .expect_err("no source resolved");
        assert!(matches!(error, DownloadError::Configuration { .. }));
    }

    #[tokio::test]
    async fn a_stalled_queued_job_without_a_source_is_skipped_by_the_scheduler() {
        let dir = TempDir::new().expect("temp dir");
        let store = Arc::new(InMemoryStore::new());
        let (tx, _rx) = mpsc::channel(8);
        let manager = DownloadManager::new(
            DownloadOptions {
                destination_dir: dir.path().to_path_buf(),
                min_free_bytes: 0,
                ..DownloadOptions::default()
            },
            Arc::clone(&store) as Arc<dyn DownloadStore>,
            Client::new(),
            tx,
        );

        let job = DownloadJob::queued(
            ServerId::new(),
            ItemId::new("item"),
            "Movie",
            MediaKind::Movie,
            DownloadOptions {
                destination_dir: dir.path().to_path_buf(),
                ..DownloadOptions::default()
            },
            0,
        );
        store.upsert(&job).await.expect("seed");
        manager.reconcile().await.expect("reconcile");

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(
            manager.snapshot()[0].state,
            DownloadState::Paused,
            "a restored job never starts without a resolved URL"
        );
    }

    #[test]
    fn resolved_source_debug_redacts_credentials() {
        let source = ResolvedSource::new(
            Url::parse("https://jelly.test/Items/1/Download?api_key=leaky").expect("url"),
        )
        .with_token("top-secret")
        .with_headers(vec![("X-Emby-Token".to_owned(), "also-secret".to_owned())]);
        let rendered = format!("{source:?}");
        assert!(!rendered.contains("top-secret"), "{rendered}");
        assert!(!rendered.contains("also-secret"), "{rendered}");
        assert!(!rendered.contains("leaky"), "{rendered}");
        assert!(rendered.contains("<redacted>"), "{rendered}");
    }

    #[test]
    fn offline_items_keep_the_item_context() {
        let mut item = MediaItem::new("episode", "Pilot", MediaKind::Episode);
        item.series_name = Some("Show".to_owned());
        item.season_name = Some("Season 1".to_owned());
        item.index_number = Some(2);
        item.parent_index_number = Some(1);
        item.production_year = Some(2020);
        item.run_time_ticks = Some(42);

        let job = DownloadJob::queued(
            ServerId::new(),
            item.id.clone(),
            item.name.clone(),
            item.kind,
            DownloadOptions::default(),
            0,
        );
        let outcome = TransferOutcome {
            file_path: PathBuf::from("/downloads/x.mkv"),
            bytes_written: 10,
        };
        let offline = offline_item(&job, Some(&item), &outcome);
        assert_eq!(offline.series_name.as_deref(), Some("Show"));
        assert_eq!(offline.index_number, Some(2));
        assert_eq!(offline.production_year, Some(2020));
        assert_eq!(offline.run_time_ticks, Some(42));
        assert_eq!(offline.size_bytes, 10);
        assert_eq!(offline.resume_position_ticks, 0);
    }
}
