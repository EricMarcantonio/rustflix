//! Download queue and offline-catalogue contracts.
//!
//! The downloads crate owns transfer mechanics; storage owns persistence. Both share these
//! types so the UI can render queue state without knowing either implementation.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ids::{ItemId, JobId, ServerId};
use crate::media::MediaKind;
use crate::time::Ticks;

/// Lifecycle of one download.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadState {
    Queued,
    Downloading,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl DownloadState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "queued" => Self::Queued,
            "downloading" => Self::Downloading,
            "paused" => Self::Paused,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }

    /// Terminal states never need further work.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled)
    }

    /// States a worker may pick up.
    pub fn is_runnable(self) -> bool {
        matches!(self, Self::Queued)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Downloading => "Downloading",
            Self::Paused => "Paused",
            Self::Completed => "Downloaded",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }
}

/// Transfer progress. `total_bytes` is optional because the server may omit `Content-Length`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub bytes_per_second: Option<u64>,
}

impl DownloadProgress {
    /// Fraction in `0.0..=1.0` when the total is known and non-zero.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total_bytes?;
        if total == 0 {
            return None;
        }
        Some((self.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }

    pub fn remaining_bytes(&self) -> Option<u64> {
        self.total_bytes
            .map(|total| total.saturating_sub(self.downloaded_bytes))
    }

    /// Rough seconds remaining when both total and speed are known.
    pub fn eta_seconds(&self) -> Option<u64> {
        let remaining = self.remaining_bytes()?;
        let speed = self.bytes_per_second.filter(|speed| *speed > 0)?;
        Some(remaining / speed)
    }
}

/// Which server rendition to download.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadSource {
    /// Server's original file route. MVP default and only supported profile.
    OriginalFile { media_source_id: Option<String> },
    /// Future: server-transcoded rendition. Not implemented in MVP; rejected explicitly.
    Transcoded { profile_id: String },
}

impl DownloadSource {
    pub fn is_original(&self) -> bool {
        matches!(self, Self::OriginalFile { .. })
    }
}

/// Retry behaviour when a `.part` file already exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResumePolicy {
    /// Attempt `Range` resume, fall back to a full restart when the server cannot resume.
    ResumeIfPossible,
    /// Always discard partial data.
    Restart,
}

/// Caller-supplied options for a new job.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DownloadOptions {
    pub destination_dir: PathBuf,
    pub source: DownloadSource,
    pub resume_policy: ResumePolicy,
    /// Upper bound used by the manager; validated to be >= 1.
    pub max_concurrent: usize,
    /// Refuse to start when free space would drop below this margin.
    pub min_free_bytes: u64,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            destination_dir: PathBuf::new(),
            source: DownloadSource::OriginalFile {
                media_source_id: None,
            },
            resume_policy: ResumePolicy::ResumeIfPossible,
            max_concurrent: 1,
            min_free_bytes: 512 * 1024 * 1024,
        }
    }
}

/// Persisted unit of work. Times are Unix seconds (no chrono dependency in the domain layer).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DownloadJob {
    pub id: JobId,
    pub server_id: ServerId,
    pub item_id: ItemId,
    pub item_name: String,
    pub kind: MediaKind,
    pub state: DownloadState,
    pub progress: DownloadProgress,
    pub options: DownloadOptions,
    pub attempts: u32,
    pub last_error: Option<String>,
    pub created_at_unix: i64,
    pub updated_at_unix: i64,
    /// Path to the `.part` file currently being written, when known.
    pub partial_path: Option<PathBuf>,
}

impl DownloadJob {
    pub fn queued(
        server_id: ServerId,
        item_id: ItemId,
        item_name: impl Into<String>,
        kind: MediaKind,
        options: DownloadOptions,
        now_unix: i64,
    ) -> Self {
        Self {
            id: JobId::new(),
            server_id,
            item_id,
            item_name: item_name.into(),
            kind,
            state: DownloadState::Queued,
            progress: DownloadProgress::default(),
            options,
            attempts: 0,
            last_error: None,
            created_at_unix: now_unix,
            updated_at_unix: now_unix,
            partial_path: None,
        }
    }

    /// The only identity used for de-duplication: same server, item and rendition.
    pub fn dedupe_key(&self) -> (ServerId, ItemId, String) {
        let rendition = match &self.options.source {
            DownloadSource::OriginalFile { media_source_id } => {
                format!(
                    "original:{}",
                    media_source_id.as_deref().unwrap_or("default")
                )
            }
            DownloadSource::Transcoded { profile_id } => format!("transcode:{profile_id}"),
        };
        (self.server_id, self.item_id.clone(), rendition)
    }
}

/// A completed, locally playable item. Fully self-describing so the offline library works with
/// no server connectivity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OfflineMediaItem {
    pub item_id: ItemId,
    pub server_id: ServerId,
    pub name: String,
    pub kind: MediaKind,
    pub series_name: Option<String>,
    pub season_name: Option<String>,
    pub index_number: Option<i32>,
    pub parent_index_number: Option<i32>,
    pub production_year: Option<i32>,
    pub run_time_ticks: Option<Ticks>,
    pub file_path: PathBuf,
    pub size_bytes: u64,
    pub container: Option<String>,
    pub downloaded_at_unix: i64,
    /// Locally tracked resume position, used when the server is unreachable.
    pub resume_position_ticks: Ticks,
}

impl OfflineMediaItem {
    /// Season/episode label such as `S1E4`, when the item carries index numbers.
    pub fn episode_label(&self) -> Option<String> {
        crate::media::format_episode_label(self.parent_index_number, self.index_number)
    }

    /// Card title: `Series S1E4 — Pilot` for episodes of a named series, the plain name otherwise.
    pub fn display_name(&self) -> String {
        match (&self.series_name, self.episode_label()) {
            (Some(series), Some(label)) => format!("{series} {label} — {}", self.name),
            _ => self.name.clone(),
        }
    }
}

/// Events emitted by the download manager (delivered to the UI through `app-core`).
#[derive(Clone, Debug, PartialEq)]
pub enum DownloadEvent {
    Queued {
        job_id: JobId,
        item_id: ItemId,
        item_name: String,
    },
    StateChanged {
        job_id: JobId,
        state: DownloadState,
    },
    Progress {
        job_id: JobId,
        progress: DownloadProgress,
    },
    Completed {
        job_id: JobId,
        offline: Box<OfflineMediaItem>,
    },
    Failed {
        job_id: JobId,
        reason: String,
        retryable: bool,
    },
    Removed {
        job_id: JobId,
        file_deleted: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> DownloadOptions {
        DownloadOptions {
            destination_dir: PathBuf::from("/tmp/rustflix"),
            ..DownloadOptions::default()
        }
    }

    #[test]
    fn progress_fractions_handle_unknown_totals() {
        let mut progress = DownloadProgress::default();
        assert_eq!(progress.fraction(), None);
        progress.total_bytes = Some(1000);
        progress.downloaded_bytes = 250;
        assert_eq!(progress.fraction(), Some(0.25));
        assert_eq!(progress.remaining_bytes(), Some(750));
        progress.bytes_per_second = Some(100);
        assert_eq!(progress.eta_seconds(), Some(7));
        progress.downloaded_bytes = 5000;
        assert_eq!(progress.fraction(), Some(1.0));
        assert_eq!(progress.remaining_bytes(), Some(0));
    }

    #[test]
    fn state_round_trips_and_classification() {
        for state in [
            DownloadState::Queued,
            DownloadState::Downloading,
            DownloadState::Paused,
            DownloadState::Completed,
            DownloadState::Failed,
            DownloadState::Cancelled,
        ] {
            assert_eq!(DownloadState::parse(state.as_str()), Some(state));
        }
        assert_eq!(DownloadState::parse("bogus"), None);
        assert!(DownloadState::Completed.is_terminal());
        assert!(DownloadState::Cancelled.is_terminal());
        assert!(!DownloadState::Failed.is_terminal());
        assert!(DownloadState::Queued.is_runnable());
        assert!(!DownloadState::Paused.is_runnable());
    }

    #[test]
    fn dedupe_key_distinguishes_renditions() {
        let server = ServerId::new();
        let mut job = DownloadJob::queued(
            server,
            ItemId::new("item"),
            "Movie",
            MediaKind::Movie,
            options(),
            0,
        );
        let original = job.dedupe_key();
        job.options.source = DownloadSource::Transcoded {
            profile_id: "720p".into(),
        };
        assert_ne!(original, job.dedupe_key());
        assert_eq!(original.0, server);
    }

    #[test]
    fn offline_names_include_episode_context() {
        let item = OfflineMediaItem {
            item_id: ItemId::new("e"),
            server_id: ServerId::new(),
            name: "Pilot".into(),
            kind: MediaKind::Episode,
            series_name: Some("Show".into()),
            season_name: Some("Season 1".into()),
            index_number: Some(2),
            parent_index_number: Some(1),
            production_year: Some(2020),
            run_time_ticks: Some(0),
            file_path: PathBuf::from("/tmp/x.mkv"),
            size_bytes: 10,
            container: Some("mkv".into()),
            downloaded_at_unix: 0,
            resume_position_ticks: 0,
        };
        assert_eq!(item.episode_label().as_deref(), Some("S1E2"));
        assert_eq!(item.display_name(), "Show S1E2 — Pilot");
    }

    #[test]
    fn offline_items_without_series_context_show_their_name() {
        let mut item = offline_item_fixture();
        assert_eq!(item.display_name(), "Pilot");

        // Index numbers alone still produce a label, even without a series name.
        item.index_number = Some(2);
        item.parent_index_number = Some(1);
        assert_eq!(item.episode_label().as_deref(), Some("S1E2"));
        assert_eq!(item.display_name(), "Pilot");
        assert_eq!(
            OfflineMediaItem::episode_label(&item).as_deref(),
            Some("S1E2")
        );
    }

    #[test]
    fn states_expose_a_label_for_every_variant() {
        for (state, label) in [
            (DownloadState::Queued, "Queued"),
            (DownloadState::Downloading, "Downloading"),
            (DownloadState::Paused, "Paused"),
            (DownloadState::Completed, "Downloaded"),
            (DownloadState::Failed, "Failed"),
            (DownloadState::Cancelled, "Cancelled"),
        ] {
            assert_eq!(state.label(), label);
        }
    }

    #[test]
    fn queued_jobs_start_empty_and_original_file_is_the_default_source() {
        let job = DownloadJob::queued(
            ServerId::new(),
            ItemId::new("item"),
            "Movie",
            MediaKind::Movie,
            options(),
            7,
        );
        assert_eq!(job.state, DownloadState::Queued);
        assert_eq!(job.progress, DownloadProgress::default());
        assert_eq!(job.attempts, 0);
        assert_eq!(job.last_error, None);
        assert_eq!(job.partial_path, None);
        assert_eq!(job.created_at_unix, 7);
        assert_eq!(job.updated_at_unix, 7);
        assert!(job.options.source.is_original());
        assert_eq!(job.dedupe_key().2, "original:default");
    }

    #[test]
    fn default_options_keep_a_free_space_margin() {
        let defaults = DownloadOptions::default();
        assert_eq!(defaults.max_concurrent, 1);
        assert_eq!(defaults.min_free_bytes, 512 * 1024 * 1024);
        assert_eq!(defaults.resume_policy, ResumePolicy::ResumeIfPossible);
        assert!(defaults.source.is_original());
    }

    fn offline_item_fixture() -> OfflineMediaItem {
        OfflineMediaItem {
            item_id: ItemId::new("e"),
            server_id: ServerId::new(),
            name: "Pilot".into(),
            kind: MediaKind::Episode,
            series_name: None,
            season_name: None,
            index_number: None,
            parent_index_number: None,
            production_year: Some(2020),
            run_time_ticks: Some(0),
            file_path: PathBuf::from("/tmp/x.mkv"),
            size_bytes: 10,
            container: Some("mkv".into()),
            downloaded_at_unix: 0,
            resume_position_ticks: 0,
        }
    }
}
