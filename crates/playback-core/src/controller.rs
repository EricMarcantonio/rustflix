//! The playback controller: one state machine, one queue, one reporter.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use rustflix_domain::{
    EngineCapabilities, ItemId, PlaybackCommand, PlaybackEvent, PlaybackFailure, PlaybackMode,
    PlaybackRequest, PlaybackSource, PlaybackState, Ticks, TrackInfo, TrackSelection,
};
use tokio::time::Instant;

use crate::engine::EngineHandle;
use crate::error::PlaybackError;
use crate::session::{PlaySessionReport, SessionReporter};

/// How often a playing item reports progress to the server.
pub const DEFAULT_REPORT_INTERVAL: Duration = Duration::from_secs(10);

/// An item waiting in the play queue.
#[derive(Clone, Debug, PartialEq)]
pub struct QueuedItem {
    pub item_id: ItemId,
    pub title: String,
    pub source: PlaybackSource,
    pub mode: PlaybackMode,
    pub duration_ticks: Option<Ticks>,
    pub start_position_ticks: Ticks,
}

impl QueuedItem {
    fn into_request(self) -> PlaybackRequest {
        PlaybackRequest {
            item_id: self.item_id,
            title: self.title,
            source: self.source,
            mode: self.mode,
            start_position_ticks: self.start_position_ticks,
            duration_ticks: self.duration_ticks,
            tracks: TrackSelection::default(),
        }
    }
}

/// What is currently loaded in the engine (not the queue).
#[derive(Clone, Debug, PartialEq)]
pub struct CurrentItem {
    pub item_id: ItemId,
    pub title: String,
    pub media_source_id: String,
    pub mode: PlaybackMode,
    pub is_offline: bool,
}

/// Picks the default track of `tracks`, falling back to the first one.
fn preferred_track(tracks: &[TrackInfo]) -> Option<i32> {
    tracks
        .iter()
        .find(|track| track.is_default)
        .or_else(|| tracks.first())
        .map(|track| track.index)
}

/// The selection to apply when the engine announces the streams it found.
fn pick_tracks(audio: &[TrackInfo], subtitles: &[TrackInfo]) -> TrackSelection {
    TrackSelection {
        audio_index: preferred_track(audio),
        subtitle_index: preferred_track(subtitles),
    }
}

/// Read-only view for the UI.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackSnapshot {
    pub state: PlaybackState,
    pub current: Option<CurrentItem>,
    pub position_ticks: Ticks,
    pub duration_ticks: Option<Ticks>,
    pub volume: f32,
    pub muted: bool,
    pub tracks: TrackSelection,
    pub queue_len: usize,
    pub warning: Option<String>,
}

pub struct PlaybackController {
    handle: EngineHandle,
    reporter: Arc<dyn SessionReporter>,
    state: PlaybackState,
    current: Option<CurrentItem>,
    queue: VecDeque<QueuedItem>,
    position: Ticks,
    duration: Option<Ticks>,
    volume: f32,
    muted: bool,
    tracks: TrackSelection,
    report_interval: Duration,
    last_report: Instant,
    progress_dirty: bool,
    warning: Option<String>,
}

impl PlaybackController {
    pub fn new(handle: EngineHandle, reporter: Arc<dyn SessionReporter>) -> Self {
        Self {
            handle,
            reporter,
            state: PlaybackState::Idle,
            current: None,
            queue: VecDeque::new(),
            position: 0,
            duration: None,
            volume: 1.0,
            muted: false,
            tracks: TrackSelection::default(),
            report_interval: DEFAULT_REPORT_INTERVAL,
            last_report: Instant::now(),
            progress_dirty: false,
            warning: None,
        }
    }

    pub fn with_report_interval(mut self, interval: Duration) -> Self {
        self.report_interval = interval;
        self
    }

    pub fn capabilities(&self) -> &EngineCapabilities {
        &self.handle.capabilities
    }

    pub fn state(&self) -> &PlaybackState {
        &self.state
    }

    pub fn queue_len(&self) -> usize {
        self.queue.len()
    }

    pub fn current(&self) -> Option<&CurrentItem> {
        self.current.as_ref()
    }

    /// Takes (and clears) the last non-fatal warning, e.g. a failed progress report.
    pub fn take_warning(&mut self) -> Option<String> {
        self.warning.take()
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        PlaybackSnapshot {
            state: self.state.clone(),
            current: self.current.clone(),
            position_ticks: self.position,
            duration_ticks: self.duration,
            volume: self.volume,
            muted: self.muted,
            tracks: self.tracks,
            queue_len: self.queue.len(),
            warning: self.warning.clone(),
        }
    }

    /// Queues an item to play after the current one ends.
    ///
    /// An item that is already queued (same [`ItemId`]) is ignored, so a double click cannot
    /// play it twice.
    pub fn enqueue(&mut self, item: QueuedItem) {
        if !self
            .queue
            .iter()
            .any(|queued| queued.item_id == item.item_id)
        {
            self.queue.push_back(item);
        }
    }

    pub fn clear_queue(&mut self) -> usize {
        let removed = self.queue.len();
        self.queue.clear();
        removed
    }

    /// Starts playback of `request`, rejecting impossible transitions instead of guessing.
    pub async fn play(&mut self, request: PlaybackRequest) -> Result<(), PlaybackError> {
        self.require_transition(&PlaybackState::Preparing)?;
        self.position = request.start_position_ticks.max(0);
        self.duration = request.duration_ticks;
        self.tracks = request.tracks;
        self.progress_dirty = false;
        let current = CurrentItem {
            item_id: request.item_id.clone(),
            title: request.title.clone(),
            media_source_id: match &request.source {
                PlaybackSource::Remote {
                    media_source_id, ..
                } => media_source_id.clone(),
                PlaybackSource::Offline { .. } => "local".to_owned(),
            },
            mode: request.mode,
            is_offline: request.source.is_offline(),
        };
        self.handle
            .send(PlaybackCommand::Play(Box::new(request)))
            .await?;
        self.state = PlaybackState::Preparing;
        self.current = Some(current);
        self.last_report = Instant::now();
        self.report_started().await;
        Ok(())
    }

    pub async fn play_next(&mut self) -> Result<bool, PlaybackError> {
        match self.queue.pop_front() {
            Some(item) => {
                self.play(item.into_request()).await?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    pub async fn pause(&mut self) -> Result<(), PlaybackError> {
        self.require_transition(&PlaybackState::Paused)?;
        self.handle.send(PlaybackCommand::Pause).await?;
        self.state = PlaybackState::Paused;
        self.report_progress().await;
        Ok(())
    }

    pub async fn resume(&mut self) -> Result<(), PlaybackError> {
        self.require_transition(&PlaybackState::Playing)?;
        self.handle.send(PlaybackCommand::Resume).await?;
        self.state = PlaybackState::Playing;
        Ok(())
    }

    /// Seeks within the loaded media, clamped to `0..=duration` when the duration is known.
    ///
    /// Deliberate command-query separation exception: the seek is a command, and the returned
    /// value is the position that was actually applied after clamping. The UI needs that value
    /// to keep its scrubber honest, and recomputing the clamp outside the controller would
    /// duplicate the duration rule. Callers that ignore the result still get the seek.
    pub async fn seek_to(&mut self, ticks: Ticks) -> Result<Ticks, PlaybackError> {
        if !self.state.is_active() {
            return Err(PlaybackError::NotPlaying);
        }
        if ticks < 0 {
            return Err(PlaybackError::InvalidSeek {
                requested_ticks: ticks,
                duration_ticks: self.duration,
            });
        }
        let target = match self.duration {
            Some(duration) if duration > 0 => ticks.min(duration),
            _ => ticks,
        };
        self.handle.send(PlaybackCommand::SeekTo(target)).await?;
        self.position = target;
        self.progress_dirty = true;
        Ok(target)
    }

    /// Sets the volume and returns the level that was applied after clamping.
    ///
    /// Same deliberate command-query exception as [`Self::seek_to`]: the UI shows the clamped
    /// level, and only the controller knows the `0.0..=1.0` rule.
    pub async fn set_volume(&mut self, level: f32) -> Result<f32, PlaybackError> {
        if !level.is_finite() {
            return Err(PlaybackError::CommandRejected {
                reason: "volume must be a finite number".to_owned(),
            });
        }
        let clamped = level.clamp(0.0, 1.0);
        self.handle
            .send(PlaybackCommand::SetVolume(clamped))
            .await?;
        self.volume = clamped;
        Ok(clamped)
    }

    pub async fn set_muted(&mut self, muted: bool) -> Result<(), PlaybackError> {
        self.handle.send(PlaybackCommand::SetMuted(muted)).await?;
        self.muted = muted;
        Ok(())
    }

    pub async fn select_tracks(&mut self, tracks: TrackSelection) -> Result<(), PlaybackError> {
        self.handle
            .send(PlaybackCommand::SelectTracks(tracks))
            .await?;
        self.tracks = tracks;
        Ok(())
    }

    pub async fn set_fullscreen(&mut self, fullscreen: bool) -> Result<(), PlaybackError> {
        self.handle
            .send(PlaybackCommand::SetFullscreen(fullscreen))
            .await
    }

    pub async fn set_playback_rate(&mut self, rate: f32) -> Result<(), PlaybackError> {
        if !rate.is_finite() || !(0.25..=4.0).contains(&rate) {
            return Err(PlaybackError::CommandRejected {
                reason: "playback rate must be between 0.25 and 4.0".to_owned(),
            });
        }
        self.handle
            .send(PlaybackCommand::SetPlaybackRate(rate))
            .await
    }

    /// Stops playback, reports the final position and returns to `Idle`.
    pub async fn stop(&mut self) -> Result<(), PlaybackError> {
        if self.state == PlaybackState::Idle {
            return Ok(());
        }
        self.handle.send(PlaybackCommand::Stop).await?;
        self.report_stopped().await;
        self.state = PlaybackState::Idle;
        self.current = None;
        self.position = 0;
        self.duration = None;
        self.progress_dirty = false;
        Ok(())
    }

    /// Applies an engine event. The controller, not the engine, owns the state machine.
    pub async fn handle_event(&mut self, event: PlaybackEvent) -> Result<(), PlaybackError> {
        match event {
            PlaybackEvent::StateChanged(next) => {
                self.require_transition(&next)?;
                self.state = next;
            }
            PlaybackEvent::Position {
                position_ticks,
                duration_ticks,
            } => self.on_position(position_ticks, duration_ticks).await,
            PlaybackEvent::TracksAvailable { audio, subtitles } => {
                self.tracks = pick_tracks(&audio, &subtitles);
            }
            PlaybackEvent::VolumeChanged { level, muted } => {
                self.volume = level.clamp(0.0, 1.0);
                self.muted = muted;
            }
            PlaybackEvent::Ended => {
                self.position = self.duration.unwrap_or(self.position);
                self.progress_dirty = true;
                self.report_stopped().await;
                self.state = PlaybackState::Ended;
            }
            PlaybackEvent::Failed(failure) => self.on_failed(failure).await,
        }
        Ok(())
    }

    /// Records an engine position update and reports progress when the interval has elapsed.
    async fn on_position(&mut self, position_ticks: Ticks, duration_ticks: Option<Ticks>) {
        self.position = position_ticks.max(0);
        if let Some(duration) = duration_ticks {
            self.duration = Some(duration);
        }
        self.progress_dirty = true;
        if self.last_report.elapsed() >= self.report_interval {
            self.report_progress().await;
        }
    }

    /// Keeps the engine's message for the UI, reports the final position and enters `Failed`.
    async fn on_failed(&mut self, failure: PlaybackFailure) {
        self.warning = Some(failure.message.clone());
        self.report_stopped().await;
        self.state = PlaybackState::Failed(PlaybackFailure {
            message: "Playback failed.".to_owned(),
            recoverable: failure.recoverable,
        });
    }

    /// Fails when `next` is unreachable from the current state; the caller then applies it.
    fn require_transition(&self, next: &PlaybackState) -> Result<(), PlaybackError> {
        if self.state.can_transition_to(next) {
            Ok(())
        } else {
            Err(PlaybackError::illegal(&self.state, next))
        }
    }

    /// Periodic housekeeping: reports progress while playing and the interval has elapsed.
    pub async fn tick(&mut self) {
        if matches!(self.state, PlaybackState::Playing | PlaybackState::Paused)
            && self.progress_dirty
            && self.last_report.elapsed() >= self.report_interval
        {
            self.report_progress().await;
        }
    }

    /// Next engine event, if any. Returns `None` when the engine channel closed.
    pub async fn next_event(&mut self) -> Option<PlaybackEvent> {
        self.handle.events.recv().await
    }

    /// Drains one already-queued engine event without awaiting. Used by the UI pump so a
    /// render tick never blocks on the engine.
    pub fn try_next_event(&mut self) -> Option<PlaybackEvent> {
        self.handle.events.try_recv().ok()
    }

    /// Reports the start of the current item; best-effort, offline stays local.
    async fn report_started(&mut self) {
        self.report(|reporter, report| reporter.report_start(report))
            .await;
    }

    /// Reports the current position as progress; best-effort.
    async fn report_progress(&mut self) {
        self.report(|reporter, report| reporter.report_progress(report))
            .await;
    }

    /// Reports the position playback stopped at; best-effort.
    async fn report_stopped(&mut self) {
        self.report(|reporter, report| reporter.report_stopped(report))
            .await;
    }

    /// Calls one of the [`SessionReporter`] methods with the current session snapshot.
    ///
    /// Offline playback never touches the network, and a reporting failure only raises a warning:
    /// it must never fail playback (see `docs/PLAYBACK.md`).
    async fn report<F>(&mut self, call: F)
    where
        F: for<'a> FnOnce(
            &'a dyn SessionReporter,
            PlaySessionReport,
        ) -> crate::session::ReporterFuture<'a>,
    {
        let (current, state, position) = match &self.current {
            Some(current) => (current.clone(), self.state.clone(), self.position),
            None => return,
        };
        if current.is_offline {
            // Offline playback must not touch the network; resume position is persisted locally.
            self.last_report = Instant::now();
            self.progress_dirty = false;
            return;
        }
        let report = PlaySessionReport {
            item_id: current.item_id.clone(),
            media_source_id: current.media_source_id.clone(),
            position_ticks: position,
            mode: current.mode,
            is_paused: matches!(state, PlaybackState::Paused),
        };
        if let Err(err) = call(self.reporter.as_ref(), report).await {
            // Reporting is best-effort: playback continues, the UI shows a warning.
            self.warning = Some(err.user_message());
        }
        self.last_report = Instant::now();
        self.progress_dirty = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::testing::RecordingReporter;
    use rustflix_domain::PlaybackFailure;
    use tokio::sync::mpsc;

    struct Fixture {
        controller: PlaybackController,
        commands: mpsc::Receiver<PlaybackCommand>,
        _events: mpsc::Sender<PlaybackEvent>,
        reporter: Arc<RecordingReporter>,
    }

    fn fixture() -> Fixture {
        let (handle, commands, events) = EngineHandle::channel_pair(EngineCapabilities {
            containers: vec!["mkv".into()],
            ..EngineCapabilities::default()
        });
        let reporter = Arc::new(RecordingReporter::default());
        let controller =
            PlaybackController::new(handle, reporter.clone()).with_report_interval(Duration::ZERO);
        Fixture {
            controller,
            commands,
            _events: events,
            reporter,
        }
    }

    fn request(id: &str) -> PlaybackRequest {
        PlaybackRequest {
            item_id: ItemId::new(id),
            title: "Movie".into(),
            source: PlaybackSource::Remote {
                item_id: ItemId::new(id),
                media_source_id: "src-1".into(),
                url: url::Url::parse("https://media.local/Videos/a/stream?static=true").unwrap(),
                headers: Vec::new(),
            },
            mode: PlaybackMode::DirectPlay,
            start_position_ticks: 500,
            duration_ticks: Some(10_000),
            tracks: TrackSelection::default(),
        }
    }

    #[tokio::test]
    async fn play_enters_preparing_sends_command_and_reports_start() {
        let mut f = fixture();
        f.controller.play(request("a")).await.unwrap();
        assert_eq!(f.controller.state(), &PlaybackState::Preparing);
        assert!(matches!(
            f.commands.recv().await.unwrap(),
            PlaybackCommand::Play(_)
        ));
        assert_eq!(f.reporter.started.lock().unwrap().len(), 1);
        assert_eq!(f.reporter.started.lock().unwrap()[0].position_ticks, 500);
        assert_eq!(f.controller.snapshot().position_ticks, 500);
    }

    #[tokio::test]
    async fn illegal_transitions_are_errors_not_silent_noops() {
        let mut f = fixture();
        assert!(matches!(
            f.controller.pause().await,
            Err(PlaybackError::IllegalTransition { .. })
        ));
        f.controller.play(request("a")).await.unwrap();
        f.controller
            .handle_event(PlaybackEvent::StateChanged(PlaybackState::Playing))
            .await
            .unwrap();
        assert!(matches!(
            f.controller
                .handle_event(PlaybackEvent::StateChanged(PlaybackState::Preparing))
                .await,
            Err(PlaybackError::IllegalTransition { .. })
        ));
        assert!(matches!(
            f.controller.play(request("b")).await,
            Err(PlaybackError::IllegalTransition { .. })
        ));
    }

    #[tokio::test]
    async fn seek_clamps_and_rejects_when_idle() {
        let mut f = fixture();
        assert!(matches!(
            f.controller.seek_to(10).await,
            Err(PlaybackError::NotPlaying)
        ));
        f.controller.play(request("a")).await.unwrap();
        f.commands.recv().await.unwrap();
        assert_eq!(f.controller.seek_to(20_000).await.unwrap(), 10_000);
        assert_eq!(
            f.controller.seek_to(-1).await.unwrap_err(),
            PlaybackError::InvalidSeek {
                requested_ticks: -1,
                duration_ticks: Some(10_000)
            }
        );
        assert!(matches!(
            f.commands.recv().await.unwrap(),
            PlaybackCommand::SeekTo(10_000)
        ));
    }

    #[tokio::test]
    async fn position_events_report_progress_on_the_interval() {
        let mut f = fixture();
        f.controller.play(request("a")).await.unwrap();
        f.controller
            .handle_event(PlaybackEvent::StateChanged(PlaybackState::Playing))
            .await
            .unwrap();
        f.controller
            .handle_event(PlaybackEvent::Position {
                position_ticks: 3_000,
                duration_ticks: Some(10_000),
            })
            .await
            .unwrap();
        assert_eq!(f.reporter.progress.lock().unwrap().len(), 1);
        assert_eq!(f.controller.snapshot().position_ticks, 3_000);
        assert_eq!(f.controller.snapshot().duration_ticks, Some(10_000));
    }

    #[tokio::test]
    async fn paused_state_is_reflected_in_reports() {
        let mut f = fixture();
        f.controller.play(request("a")).await.unwrap();
        f.controller
            .handle_event(PlaybackEvent::StateChanged(PlaybackState::Playing))
            .await
            .unwrap();
        f.controller.pause().await.unwrap();
        assert_eq!(f.controller.state(), &PlaybackState::Paused);
        {
            let reports = f.reporter.progress.lock().unwrap();
            assert!(reports.last().unwrap().is_paused);
        }
        f.commands.recv().await.unwrap();
        assert!(matches!(
            f.commands.recv().await.unwrap(),
            PlaybackCommand::Pause
        ));
    }

    #[tokio::test]
    async fn offline_playback_never_reports_to_the_server() {
        let mut f = fixture();
        let path = std::path::PathBuf::from("/tmp/a.mkv");
        f.controller
            .play(PlaybackRequest {
                source: PlaybackSource::Offline {
                    item_id: ItemId::new("a"),
                    path,
                },
                ..request("a")
            })
            .await
            .unwrap();
        f.controller
            .handle_event(PlaybackEvent::StateChanged(PlaybackState::Playing))
            .await
            .unwrap();
        f.controller
            .handle_event(PlaybackEvent::Position {
                position_ticks: 1_000,
                duration_ticks: Some(10_000),
            })
            .await
            .unwrap();
        assert!(f.reporter.started.lock().unwrap().is_empty());
        assert!(f.reporter.progress.lock().unwrap().is_empty());
        f.controller.stop().await.unwrap();
        assert!(f.reporter.stopped.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn stop_reports_and_resets_but_keeps_the_queue() {
        let mut f = fixture();
        f.controller.play(request("a")).await.unwrap();
        f.controller.enqueue(QueuedItem {
            item_id: ItemId::new("b"),
            title: "Next".into(),
            source: request("b").source,
            mode: PlaybackMode::DirectPlay,
            duration_ticks: None,
            start_position_ticks: 0,
        });
        f.controller.stop().await.unwrap();
        assert_eq!(f.controller.state(), &PlaybackState::Idle);
        assert!(f.controller.current().is_none());
        assert_eq!(f.controller.queue_len(), 1);
        assert_eq!(f.reporter.stopped.lock().unwrap().len(), 1);
        assert!(f.controller.play_next().await.unwrap());
        assert_eq!(f.controller.current().unwrap().item_id.as_str(), "b");
    }

    #[tokio::test]
    async fn failure_events_surface_a_safe_warning() {
        let mut f = fixture();
        f.controller.play(request("a")).await.unwrap();
        f.controller
            .handle_event(PlaybackEvent::Failed(PlaybackFailure::fatal(
                "codec hevc missing in /usr/lib/private",
            )))
            .await
            .unwrap();
        assert!(matches!(f.controller.state(), PlaybackState::Failed(_)));
        assert!(f.controller.take_warning().is_some());
        assert!(f.controller.take_warning().is_none());
    }

    #[tokio::test]
    async fn volume_is_clamped_and_non_finite_values_rejected() {
        let mut f = fixture();
        assert_eq!(f.controller.set_volume(2.0).await.unwrap(), 1.0);
        assert!(f.controller.set_volume(f32::NAN).await.is_err());
        assert!(f.controller.set_playback_rate(8.0).await.is_err());
    }

    #[tokio::test]
    async fn track_events_update_the_selection() {
        let mut f = fixture();
        f.controller.play(request("a")).await.unwrap();
        f.controller
            .handle_event(PlaybackEvent::TracksAvailable {
                audio: vec![
                    TrackInfo {
                        index: 1,
                        kind: rustflix_domain::MediaStreamKind::Audio,
                        language: Some("eng".into()),
                        title: None,
                        is_default: false,
                    },
                    TrackInfo {
                        index: 2,
                        kind: rustflix_domain::MediaStreamKind::Audio,
                        language: Some("deu".into()),
                        title: None,
                        is_default: true,
                    },
                ],
                subtitles: vec![],
            })
            .await
            .unwrap();
        assert_eq!(f.controller.snapshot().tracks.audio_index, Some(2));
        assert_eq!(f.controller.snapshot().tracks.subtitle_index, None);
    }
}
