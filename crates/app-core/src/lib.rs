//! Application use cases, events and orchestration.
//!
//! The UI depends on this crate and never on transport, storage or playback engines directly.
//! Every method returns [`AppError`], which is the only error type the UI renders.

#![forbid(unsafe_code)]

pub mod core;
pub mod downloads;
pub mod error;
pub mod home;
pub mod offline;
pub mod paths;
pub mod playback;

pub use core::{now_unix, AppCore, ConnectRequest, ConnectedServer, PAGE_SIZE, POSTER_WIDTH};
pub use downloads::Downloads;
pub use error::AppError;
pub use home::{HomeSection, HomeSections, SectionError};
pub use paths::AppPaths;
pub use playback::{offline_request, select_source_plan, ApiSessionReporter, PreparedPlayback};
pub use rustflix_playback_core::PlaybackSnapshot;
