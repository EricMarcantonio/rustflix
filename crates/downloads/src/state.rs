//! The validated download state machine.
//!
//! Every state change in this crate goes through [`transition`], so an illegal move
//! (`Completed -> Downloading`, `Cancelled -> Queued`, …) is a [`DownloadError`] instead of a
//! silent UI corruption. The legal graph is the one documented in `docs/DOWNLOADS.md`:
//!
//! ```text
//! Queued -> Downloading -> (Paused -> Queued) | Completed | Failed -> Queued (retry) | Cancelled
//! ```

use rustflix_domain::{DownloadJob, DownloadState};

use crate::error::DownloadError;

/// Whether `from -> to` is a legal transition. A self-transition is always legal (and a no-op),
/// which keeps idempotent updates such as "re-read the `.part` size" simple.
///
/// `Completed -> Failed` exists only for startup repair: `reconcile` demotes a completed row
/// whose file disappeared (`docs/DOWNLOADS.md` §Persistence).
pub fn is_allowed(from: DownloadState, to: DownloadState) -> bool {
    use DownloadState::{Cancelled, Completed, Downloading, Failed, Paused, Queued};

    if from == to {
        return true;
    }

    matches!(
        (from, to),
        (Queued, Downloading)
            | (Queued, Paused)
            | (Queued, Cancelled)
            | (Downloading, Completed)
            | (Downloading, Failed)
            | (Downloading, Paused)
            | (Downloading, Cancelled)
            | (Paused, Queued)
            | (Paused, Cancelled)
            | (Failed, Queued)
            | (Failed, Cancelled)
            | (Completed, Failed)
    )
}

/// Applies `next` to `job` after validating it, and stamps `updated_at_unix`.
pub fn transition(
    job: &mut DownloadJob,
    next: DownloadState,
    now_unix: i64,
) -> Result<(), DownloadError> {
    if !is_allowed(job.state, next) {
        return Err(DownloadError::InvalidTransition {
            from: job.state,
            to: next,
        });
    }
    job.state = next;
    job.updated_at_unix = now_unix;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_domain::{DownloadOptions, ItemId, JobId, MediaKind, ServerId};
    use std::path::PathBuf;

    fn job() -> DownloadJob {
        DownloadJob::queued(
            ServerId::new(),
            ItemId::new("item"),
            "Movie",
            MediaKind::Movie,
            DownloadOptions {
                destination_dir: PathBuf::from("/tmp/rustflix"),
                ..DownloadOptions::default()
            },
            0,
        )
    }

    #[test]
    fn legal_graph_matches_the_documented_lifecycle() {
        use DownloadState::*;
        for (from, to) in [
            (Queued, Downloading),
            (Queued, Paused),
            (Queued, Cancelled),
            (Downloading, Completed),
            (Downloading, Failed),
            (Downloading, Paused),
            (Downloading, Cancelled),
            (Paused, Queued),
            (Paused, Cancelled),
            (Failed, Queued),
            (Failed, Cancelled),
            (Completed, Failed),
        ] {
            assert!(is_allowed(from, to), "{from:?} -> {to:?} should be legal");
        }
    }

    #[test]
    fn illegal_moves_are_rejected_with_an_error() {
        use DownloadState::*;
        for (from, to) in [
            (Completed, Downloading),
            (Completed, Queued),
            (Completed, Cancelled),
            (Cancelled, Queued),
            (Cancelled, Downloading),
            (Paused, Downloading),
            (Paused, Completed),
            (Queued, Completed),
            (Failed, Completed),
            (Failed, Downloading),
        ] {
            assert!(!is_allowed(from, to), "{from:?} -> {to:?} must be illegal");
            let mut job = job();
            job.state = from;
            let err = transition(&mut job, to, 1).expect_err("illegal transition");
            assert!(matches!(err, DownloadError::InvalidTransition { .. }));
            assert_eq!(job.state, from, "state must not change on rejection");
        }
    }

    #[test]
    fn transition_stamps_the_update_time() {
        let mut job = job();
        transition(&mut job, DownloadState::Downloading, 42).expect("queued -> downloading");
        assert_eq!(job.state, DownloadState::Downloading);
        assert_eq!(job.updated_at_unix, 42);
    }

    #[test]
    fn self_transitions_are_no_ops() {
        let mut job = job();
        transition(&mut job, DownloadState::Queued, 7).expect("queued -> queued");
        assert_eq!(job.state, DownloadState::Queued);
        assert_eq!(job.updated_at_unix, 7);
        assert_eq!(job.id, JobId::from(job.id.as_uuid()));
    }
}
