//! Server session reporting boundary.
//!
//! `playback-core` decides *when* to report; the API crate decides *how*. The trait returns a
//! boxed future so it stays object-safe and can be backed by `reqwest` without leaking it here.

use std::future::Future;
use std::pin::Pin;

use rustflix_domain::{ItemId, PlaybackMode, Ticks};

use crate::error::PlaybackError;

pub type ReporterFuture<'a> = Pin<Box<dyn Future<Output = Result<(), PlaybackError>> + Send + 'a>>;

/// Snapshot of what the server needs to know about the current session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaySessionReport {
    pub item_id: ItemId,
    pub media_source_id: String,
    pub position_ticks: Ticks,
    pub mode: PlaybackMode,
    pub is_paused: bool,
}

/// Reports playback to the media server. Implementations must never log tokens.
pub trait SessionReporter: Send + Sync {
    fn report_start<'a>(&'a self, report: PlaySessionReport) -> ReporterFuture<'a>;
    fn report_progress<'a>(&'a self, report: PlaySessionReport) -> ReporterFuture<'a>;
    fn report_stopped<'a>(&'a self, report: PlaySessionReport) -> ReporterFuture<'a>;
}

/// Reporter that swallows every call: offline playback and tests of the state machine.
///
/// The controller does not report at all for offline items, so this reporter is only a
/// convenience for callers that want a controller without a server behind it.
#[derive(Debug, Default)]
pub struct NoopReporter;

impl SessionReporter for NoopReporter {
    fn report_start<'a>(&'a self, _report: PlaySessionReport) -> ReporterFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn report_progress<'a>(&'a self, _report: PlaySessionReport) -> ReporterFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn report_stopped<'a>(&'a self, _report: PlaySessionReport) -> ReporterFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::sync::Mutex;

    /// Records every report so tests can assert cadence and payloads.
    #[derive(Debug, Default)]
    pub struct RecordingReporter {
        pub started: Mutex<Vec<PlaySessionReport>>,
        pub progress: Mutex<Vec<PlaySessionReport>>,
        pub stopped: Mutex<Vec<PlaySessionReport>>,
        pub fail_progress: bool,
    }

    impl SessionReporter for RecordingReporter {
        fn report_start<'a>(&'a self, report: PlaySessionReport) -> ReporterFuture<'a> {
            Box::pin(async move {
                self.started.lock().expect("lock").push(report);
                Ok(())
            })
        }

        fn report_progress<'a>(&'a self, report: PlaySessionReport) -> ReporterFuture<'a> {
            Box::pin(async move {
                if self.fail_progress {
                    return Err(PlaybackError::ReportFailed {
                        reason: "offline".to_owned(),
                    });
                }
                self.progress.lock().expect("lock").push(report);
                Ok(())
            })
        }

        fn report_stopped<'a>(&'a self, report: PlaySessionReport) -> ReporterFuture<'a> {
            Box::pin(async move {
                self.stopped.lock().expect("lock").push(report);
                Ok(())
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn noop_reporter_accepts_every_call() {
        let report = PlaySessionReport {
            item_id: ItemId::new("i"),
            media_source_id: "src".into(),
            position_ticks: 0,
            mode: PlaybackMode::DirectPlay,
            is_paused: false,
        };
        let reporter = NoopReporter;
        assert!(reporter.report_start(report.clone()).await.is_ok());
        assert!(reporter.report_progress(report.clone()).await.is_ok());
        assert!(reporter.report_stopped(report).await.is_ok());
    }
}
