//! Screen-facing view models.
//!
//! The screens are presentational: they receive these values as props and emit callbacks. The
//! values are produced at the application seam (`crate::app` / `crate::fixtures`) and will later
//! be produced by `app-core` snapshots, so nothing here knows about HTTP, storage or playback.

use std::fmt;

use rustflix_domain::{DownloadJob, MediaItem, OfflineMediaItem};

use crate::format::format_bytes;

/// A value that may still be loading, may have failed, or is ready.
///
/// Every row, grid and panel carries its own `Loadable`, which is what lets one row show an error
/// while another shows content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loadable<T> {
    /// A request is in flight; render a skeleton.
    Loading,
    /// Data is available.
    Ready(T),
    /// The request failed; render the error state with this user-facing message.
    Failed {
        /// Message safe to show in the UI.
        message: String,
    },
}

impl<T> Default for Loadable<T> {
    /// Loading is the correct default: a panel starts in flight, never falsely "empty".
    fn default() -> Self {
        Self::Loading
    }
}

impl<T> Loadable<T> {
    pub fn loading() -> Self {
        Self::Loading
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed {
            message: message.into(),
        }
    }

    pub fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub fn error_message(&self) -> Option<&str> {
        match self {
            Self::Failed { message } => Some(message),
            _ => None,
        }
    }

    /// Maps the ready value, keeping loading and error states intact.
    pub fn map<U>(self, map: impl FnOnce(T) -> U) -> Loadable<U> {
        match self {
            Self::Loading => Loadable::Loading,
            Self::Failed { message } => Loadable::Failed { message },
            Self::Ready(value) => Loadable::Ready(map(value)),
        }
    }
}

/// Id of the home row whose cards show playback progress (Continue Watching).
pub const CONTINUE_WATCHING_ROW_ID: &str = "continue";

/// One curated home row with its own independent load state.
#[derive(Clone, Debug, PartialEq)]
pub struct RowState {
    /// Stable id used as the render key and in focus ids.
    pub id: &'static str,
    /// Section heading.
    pub title: &'static str,
    /// Row contents.
    pub state: Loadable<Vec<MediaItem>>,
}

/// Home screen data: one hero plus independently loaded rows.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct HomeData {
    /// Hero item. `Ready(None)` means "nothing to feature", which renders as an empty hero slot.
    pub hero: Loadable<Option<MediaItem>>,
    /// Curated rows.
    pub rows: Vec<RowState>,
}

/// A library filter chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilterChip {
    /// Stable id, echoed back in the chip callback.
    pub id: &'static str,
    /// Visible label.
    pub label: &'static str,
}

/// Library grid data.
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryData {
    /// Available filters.
    pub chips: Vec<FilterChip>,
    /// Currently selected filter id.
    pub active_chip: &'static str,
    /// Grid items.
    pub items: Loadable<Vec<MediaItem>>,
}

/// Search screen data.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SearchData {
    /// Current query text.
    pub query: String,
    /// Results, loaded independently of the query box.
    pub results: Loadable<Vec<MediaItem>>,
}

/// Action a download row can emit. The screen maps these to callbacks; `app-core` performs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadAction {
    /// Pause a running or queued job.
    Pause,
    /// Resume a paused job.
    Resume,
    /// Cancel a job and keep partial data for resume.
    Cancel,
    /// Retry a failed job.
    Retry,
    /// Remove the row (and optionally its file).
    Remove,
}

impl DownloadAction {
    /// Whether the action is available for a job in `state`.
    pub fn applies_to(self, state: rustflix_domain::DownloadState) -> bool {
        use rustflix_domain::DownloadState;
        match self {
            Self::Pause => matches!(state, DownloadState::Downloading | DownloadState::Queued),
            Self::Resume => matches!(state, DownloadState::Paused),
            Self::Cancel => matches!(
                state,
                DownloadState::Queued | DownloadState::Downloading | DownloadState::Paused
            ),
            Self::Retry => matches!(state, DownloadState::Failed | DownloadState::Cancelled),
            Self::Remove => true,
        }
    }

    /// Button label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Pause => "Pause",
            Self::Resume => "Resume",
            Self::Cancel => "Cancel",
            Self::Retry => "Retry",
            Self::Remove => "Remove",
        }
    }

    /// The primary action for a job in `state`: pause while running, resume while paused, retry
    /// after a failure, and nothing once it is complete.
    pub fn primary_for(state: rustflix_domain::DownloadState) -> Option<Self> {
        use rustflix_domain::DownloadState;
        match state {
            DownloadState::Queued | DownloadState::Downloading => Some(Self::Pause),
            DownloadState::Paused => Some(Self::Resume),
            DownloadState::Failed | DownloadState::Cancelled => Some(Self::Retry),
            DownloadState::Completed => None,
        }
    }
}

/// Download queue data plus the storage accounting line.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DownloadsData {
    /// Queue rows.
    pub jobs: Loadable<Vec<DownloadJob>>,
    /// Bytes used by downloaded media.
    pub used_bytes: u64,
    /// Bytes available to downloads.
    pub total_bytes: u64,
}

impl DownloadsData {
    /// Share of the download budget in use, or `None` when the total is unknown.
    pub fn usage_fraction(&self) -> Option<f32> {
        if self.total_bytes == 0 {
            return None;
        }
        Some((self.used_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32)
    }

    /// Storage line rendered under the queue: `12.4 GB of 80.0 GB used`.
    pub fn storage_line(&self) -> String {
        format!(
            "{} of {} used",
            format_bytes(self.used_bytes),
            format_bytes(self.total_bytes)
        )
    }
}

/// Episodes of one season, in server order.
#[derive(Clone, Debug, PartialEq)]
pub struct SeasonGroup {
    /// 1-based season number.
    pub season: i32,
    /// Season name when the server provides one.
    pub name: Option<String>,
    /// Episodes.
    pub episodes: Vec<MediaItem>,
}

/// Details screen data, shared by the movie and series layouts.
#[derive(Clone, Debug, PartialEq)]
pub struct DetailsData {
    /// The item being shown.
    pub item: MediaItem,
    /// Seasons (empty for movies).
    pub seasons: Vec<SeasonGroup>,
    /// Whether a completed download exists for this item.
    pub downloaded: bool,
    /// Resume position in ticks, when there is one.
    pub resume_ticks: Option<i64>,
}

/// Kind of transient message shown by the toast host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    /// Neutral confirmation.
    Info,
    /// Something completed.
    Success,
    /// Something failed or was refused.
    Error,
}

/// One transient message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastMessage {
    /// Monotonic id, used as the render key.
    pub id: u64,
    /// Severity.
    pub kind: ToastKind,
    /// Text shown to the user.
    pub text: String,
}

/// Credentials submitted from the connect screen.
///
/// The password is redacted from `Debug` and never formatted into any style or log line.
#[derive(Clone, PartialEq, Eq)]
pub struct ConnectRequest {
    /// Server URL exactly as typed.
    pub server_url: String,
    /// User name exactly as typed.
    pub username: String,
    /// Password, redacted in `Debug`.
    pub password: String,
    /// The user acknowledged that `http://` is unencrypted.
    pub insecure_ack: bool,
}

impl fmt::Debug for ConnectRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectRequest")
            .field("server_url", &self.server_url)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("insecure_ack", &self.insecure_ack)
            .finish()
    }
}

impl ConnectRequest {
    /// Empty request, used as the initial form value.
    pub fn empty() -> Self {
        Self {
            server_url: String::new(),
            username: String::new(),
            password: String::new(),
            insecure_ack: false,
        }
    }
}

/// Offline library data.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct OfflineData {
    /// Downloaded items.
    pub items: Loadable<Vec<OfflineMediaItem>>,
    /// Total bytes on disk for those items.
    pub used_bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_domain::DownloadState;

    #[test]
    fn loadable_states_are_distinct() {
        let loading: Loadable<u8> = Loadable::loading();
        assert!(loading.is_loading());
        assert!(loading.ready().is_none());
        assert!(loading.error_message().is_none());

        let failed: Loadable<u8> = Loadable::failed("server unreachable");
        assert_eq!(failed.error_message(), Some("server unreachable"));
        assert!(!failed.is_loading());

        let ready = Loadable::Ready(4_u8);
        assert_eq!(ready.ready(), Some(&4));
        assert_eq!(ready.clone().map(|value| value * 2).ready(), Some(&8));
        assert_eq!(
            failed.clone().map(|value: u8| value * 2).error_message(),
            Some("server unreachable")
        );
    }

    #[test]
    fn download_actions_match_job_state() {
        assert_eq!(
            DownloadAction::primary_for(DownloadState::Downloading),
            Some(DownloadAction::Pause)
        );
        assert_eq!(
            DownloadAction::primary_for(DownloadState::Paused),
            Some(DownloadAction::Resume)
        );
        assert_eq!(
            DownloadAction::primary_for(DownloadState::Failed),
            Some(DownloadAction::Retry)
        );
        assert_eq!(DownloadAction::primary_for(DownloadState::Completed), None);
        assert!(DownloadAction::Remove.applies_to(DownloadState::Completed));
        assert!(!DownloadAction::Resume.applies_to(DownloadState::Downloading));
        assert!(DownloadAction::Pause.applies_to(DownloadState::Queued));
        assert!(!DownloadAction::Cancel.applies_to(DownloadState::Completed));
    }

    #[test]
    fn storage_line_reports_fraction() {
        let data = DownloadsData {
            jobs: Loadable::Ready(Vec::new()),
            used_bytes: 1024 * 1024 * 500,
            total_bytes: 1024 * 1024 * 1000,
        };
        assert_eq!(data.storage_line(), "500.0 MB of 1000.0 MB used");
        assert_eq!(data.usage_fraction(), Some(0.5));
        let unknown = DownloadsData::default();
        assert_eq!(unknown.usage_fraction(), None);
    }

    #[test]
    fn connect_request_redacts_password() {
        let request = ConnectRequest {
            server_url: "https://media.local".into(),
            username: "ada".into(),
            password: "hunter2".into(),
            insecure_ack: true,
        };
        let debug = format!("{request:?}");
        assert!(debug.contains("ada"));
        assert!(debug.contains("<redacted>"));
        assert!(!debug.contains("hunter2"));
        assert_eq!(ConnectRequest::empty().server_url, "");
    }
}
