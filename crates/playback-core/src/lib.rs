//! Playback controller: state machine, queue, resume position and server session reporting.
//!
//! The controller is the only place that decides playback state. Engines receive commands and
//! emit events; they never report to the server themselves, so a platform bridge cannot diverge
//! from the app's resume/progress bookkeeping.

#![forbid(unsafe_code)]

pub mod controller;
pub mod engine;
pub mod error;
pub mod selection;
pub mod session;

pub use controller::{PlaybackController, PlaybackSnapshot, QueuedItem};
pub use engine::{EngineHandle, PlaybackEngine};
pub use error::PlaybackError;
pub use selection::{select_plan, SourcePlan};
pub use session::{NoopReporter, PlaySessionReport, ReporterFuture, SessionReporter};
