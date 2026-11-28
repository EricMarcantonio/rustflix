//! Download queue, resumable streamed transfer and offline catalogue.
//!
//! Owned by task T3 (`agent/downloads`). The public surface is small on purpose:
//!
//! * [`transfer`] — the streamed, resumable, atomically promoted transfer (usable on its own);
//! * [`sanitize_file_name`] / [`destination_for`] — traversal-proof, client-generated paths;
//! * [`free_space`] / [`disk_check`] — disk accounting;
//! * [`CancelToken`] / [`CancelBehaviour`] — pause keeps the `.part` file, cancel deletes it.
//!
//! Behaviour is specified in `docs/DOWNLOADS.md` and ADR-0004.

#![forbid(unsafe_code)]

pub mod cancel;
pub mod disk;
pub mod error;
pub mod path;
pub mod progress;
pub mod redact;
pub mod transfer;

#[cfg(test)]
mod mock_server;

pub use cancel::CancelToken;
pub use disk::{disk_check, free_space};
pub use error::DownloadError;
pub use path::{
    destination_for, is_job_file_name, is_part_file_name, job_id_from_part_name, part_file_name,
    part_path, sanitize_file_name, PART_SUFFIX,
};
pub use progress::{ProgressThrottle, SpeedMeter};
pub use transfer::{
    transfer, transfer_with_cancel_behaviour, CancelBehaviour, DownloadRequest, TransferEvent,
    TransferOutcome, CHUNK_SIZE,
};
