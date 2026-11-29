//! Download queue, resumable streamed transfer and offline catalogue.
//!
//! Owned by task T3 (`agent/downloads`). The public surface is small on purpose:
//!
//! * [`DownloadManager`] — queue, bounded concurrency, pause/resume/cancel/retry/remove,
//!   startup [`DownloadManager::reconcile`];
//! * [`DownloadStore`] — the persistence boundary `crates/storage` implements
//!   ([`InMemoryStore`] for tests);
//! * [`transfer()`] / [`Transfer`] — the streamed, resumable, atomically promoted transfer used by
//!   the queue (usable on its own by tools and tests);
//! * [`sanitize_file_name`] / [`destination_for`] — traversal-proof, client-generated paths;
//! * [`free_space`] / [`disk_check`] — disk accounting.
//!
//! Behaviour is specified in `docs/DOWNLOADS.md` and ADR-0004.

#![forbid(unsafe_code)]

pub mod cancel;
pub mod disk;
pub mod error;
pub mod manager;
pub mod path;
pub mod progress;
pub mod redact;
pub mod state;
pub mod transfer;

#[cfg(test)]
mod mock_server;

pub use cancel::CancelToken;
pub use disk::{disk_check, free_space};
pub use error::DownloadError;
pub use manager::{
    BoxFuture, DownloadManager, DownloadStore, InMemoryStore, ReconcileReport, ResolvedSource,
    MISSING_FILE_REASON, WORKER_GRACE,
};
pub use path::{
    destination_for, is_job_file_name, is_part_file_name, job_id_from_part_name, part_file_name,
    part_path, sanitize_file_name, PART_SUFFIX,
};
pub use progress::{ProgressThrottle, SpeedMeter};
pub use state::is_allowed;
pub use transfer::{
    transfer, CancelBehaviour, DownloadRequest, Transfer, TransferEvent, TransferOutcome,
    TransferTarget, CHUNK_SIZE,
};
