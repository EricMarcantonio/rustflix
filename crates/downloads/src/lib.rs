//! Download queue, resumable streamed transfer and offline catalogue.
//!
//! Owned by task T3 (`agent/downloads`). This commit lands the foundations: the error type,
//! cancellation, URL redaction, traversal-proof paths, progress estimation and disk accounting.
//! The transfer and the queue build on them.

#![forbid(unsafe_code)]

pub mod cancel;
pub mod disk;
pub mod error;
pub mod path;
pub mod progress;
pub mod redact;

pub use cancel::CancelToken;
pub use disk::{disk_check, free_space};
pub use error::DownloadError;
pub use path::{
    destination_for, is_job_file_name, is_part_file_name, job_id_from_part_name, part_file_name,
    part_path, sanitize_file_name, PART_SUFFIX,
};
pub use progress::{ProgressThrottle, SpeedMeter};
