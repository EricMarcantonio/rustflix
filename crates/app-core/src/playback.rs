//! Playback glue: source selection and server session reporting.

use std::sync::Arc;

use rustflix_domain::{
    EngineCapabilities, ItemId, MediaSource, PlaybackMode, PlaybackRequest, Ticks, TrackSelection,
};
use rustflix_ferrofin_api::{ApiError, FerrofinClient, PlaybackReport};
use rustflix_playback_core::{PlaySessionReport, PlaybackError, ReporterFuture, SessionReporter};
use url::Url;

use crate::error::AppError;

/// A playback request resolved against the server, ready for the controller.
#[derive(Clone, Debug)]
pub struct PreparedPlayback {
    pub request: PlaybackRequest,
    pub play_session_id: Option<String>,
    pub media_source_id: String,
    pub mode: PlaybackMode,
    pub duration_ticks: Option<Ticks>,
    pub resume_position_ticks: Ticks,
}

/// Chooses the best delivery mode for the attached engine.
pub fn select_source_plan(
    sources: &[MediaSource],
    capabilities: &EngineCapabilities,
) -> Option<rustflix_playback_core::SourcePlan> {
    rustflix_playback_core::selection::select_best(sources, capabilities)
}

/// Builds a request for a local file, bypassing every network call (offline playback).
pub fn offline_request(
    item_id: ItemId,
    title: impl Into<String>,
    path: impl Into<std::path::PathBuf>,
    duration_ticks: Option<Ticks>,
    resume_position_ticks: Ticks,
) -> PlaybackRequest {
    PlaybackRequest {
        item_id: item_id.clone(),
        title: title.into(),
        source: rustflix_domain::PlaybackSource::Offline {
            item_id,
            path: path.into(),
        },
        mode: PlaybackMode::DirectPlay,
        start_position_ticks: resume_position_ticks,
        duration_ticks,
        tracks: TrackSelection::default(),
    }
}

/// Server session reporter backed by the API client.
///
/// A reporting failure is turned into [`rustflix_playback_core::PlaybackError::ReportFailed`];
/// the controller treats that as a warning so playback keeps running.
pub struct ApiSessionReporter {
    client: FerrofinClient,
    play_session_id: Option<String>,
}

impl ApiSessionReporter {
    pub fn new(client: FerrofinClient, play_session_id: Option<String>) -> Arc<Self> {
        Arc::new(Self {
            client,
            play_session_id,
        })
    }

    /// Maps one domain session report onto the API body, session id included.
    fn api_report(&self, report: PlaySessionReport) -> PlaybackReport {
        let mut api_report = PlaybackReport::new(report.item_id, report.position_ticks)
            .for_source(report.media_source_id)
            .paused(report.is_paused)
            .with_method(report.mode);
        if let Some(session) = &self.play_session_id {
            api_report = api_report.for_play_session(session.clone());
        }
        api_report
    }
}

/// A report that never reached the server. The controller treats this as a warning so playback
/// keeps running; only the user-facing message is carried over.
fn report_failed(err: ApiError) -> PlaybackError {
    PlaybackError::ReportFailed {
        reason: err.user_message(),
    }
}

impl SessionReporter for ApiSessionReporter {
    fn report_start<'a>(&'a self, report: PlaySessionReport) -> ReporterFuture<'a> {
        Box::pin(async move {
            self.client
                .report_playback_start(&self.api_report(report))
                .await
                .map_err(report_failed)
        })
    }

    fn report_progress<'a>(&'a self, report: PlaySessionReport) -> ReporterFuture<'a> {
        Box::pin(async move {
            self.client
                .report_playback_progress(&self.api_report(report))
                .await
                .map_err(report_failed)
        })
    }

    fn report_stopped<'a>(&'a self, report: PlaySessionReport) -> ReporterFuture<'a> {
        Box::pin(async move {
            self.client
                .report_playback_stopped(&self.api_report(report))
                .await
                .map_err(report_failed)
        })
    }
}

/// Validates a server-provided stream URL before handing it to an engine.
pub fn validate_stream_url(url: &Url) -> Result<(), AppError> {
    match url.scheme() {
        "http" | "https" => Ok(()),
        other => Err(AppError::InvalidInput {
            field: "stream URL",
            message: format!("unsupported scheme `{other}`"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_domain::{MediaStream, MediaStreamKind};

    fn caps() -> EngineCapabilities {
        EngineCapabilities {
            containers: vec!["mkv".into()],
            video_codecs: vec!["h264".into()],
            audio_codecs: vec!["aac".into()],
            ..EngineCapabilities::default()
        }
    }

    fn source() -> MediaSource {
        let mut source = MediaSource::new("src");
        source.container = Some("mkv".into());
        let mut video = MediaStream::new(0, MediaStreamKind::Video);
        video.codec = Some("h264".into());
        let mut audio = MediaStream::new(1, MediaStreamKind::Audio);
        audio.codec = Some("aac".into());
        audio.is_default = true;
        source.streams = vec![video, audio];
        source
    }

    #[test]
    fn selection_delegates_to_the_controller_rules() {
        let plan = select_source_plan(&[source()], &caps()).unwrap();
        assert_eq!(plan.mode, PlaybackMode::DirectPlay);
        assert!(select_source_plan(&[source()], &EngineCapabilities::default()).is_none());
    }

    #[test]
    fn offline_requests_are_local_and_keep_the_resume_point() {
        let request = offline_request(
            ItemId::new("e1"),
            "Pilot",
            "/tmp/rustflix/e1.mkv",
            Some(100),
            42,
        );
        assert!(request.source.is_offline());
        assert_eq!(request.start_position_ticks, 42);
        assert_eq!(request.mode, PlaybackMode::DirectPlay);
    }

    #[test]
    fn stream_urls_are_scheme_checked() {
        assert!(validate_stream_url(&Url::parse("https://media.local/v").unwrap()).is_ok());
        assert!(validate_stream_url(&Url::parse("file:///etc/passwd").unwrap()).is_err());
    }
}
