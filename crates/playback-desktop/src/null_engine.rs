//! The always-available engine: it accepts the contract and plays nothing.
//!
//! Two jobs:
//!
//! * it is the fallback on any platform without a playback engine, so the UI keeps a real
//!   `EngineHandle` and every command in `docs/PLAYBACK.md` has a defined answer;
//! * it is the test double for `playback-core` and for the UI, with no native library, no display
//!   and no media file.
//!
//! It is deliberately honest rather than silent: `Play` is answered with a **recoverable**
//! [`PlaybackFailure`], so the user is told playback is unavailable on this platform instead of
//! staring at a black rectangle. Everything a null engine can legitimately echo back (volume and
//! mute) it does echo, because those are UI state, not decoding.

use std::thread;

use rustflix_domain::{EngineCapabilities, PlaybackCommand, PlaybackEvent, PlaybackFailure};
use tokio::sync::mpsc;

use crate::capabilities::null_capabilities;
use rustflix_playback_core::{EngineHandle, PlaybackEngine};

/// Message the UI receives when playback is attempted with no engine. Fixed text: it is shown to
/// the user and must not name a platform or a library.
pub const UNAVAILABLE_MESSAGE: &str = "Playback is not available on this platform yet.";

/// Thread name, so a stuck actor is identifiable in a sample.
const ACTOR_THREAD: &str = "rustflix-null-playback";

/// The engine that reports no capabilities and refuses to play.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullEngine;

impl NullEngine {
    pub fn new() -> Self {
        Self
    }

    /// Starts the actor thread and returns the handles the controller drives.
    ///
    /// Infallible in practice; a thread spawn failure is a process-level problem, so it panics
    /// rather than inventing an error variant the contract does not have.
    pub fn handle() -> EngineHandle {
        let (handle, mut commands, events) = EngineHandle::channel_pair(null_capabilities());
        thread::Builder::new()
            .name(ACTOR_THREAD.to_owned())
            .spawn(move || run(&mut commands, &events))
            .expect("failed to spawn the null playback actor thread");
        handle
    }
}

impl PlaybackEngine for NullEngine {
    fn capabilities(&self) -> EngineCapabilities {
        null_capabilities()
    }

    fn into_handle(self: Box<Self>) -> EngineHandle {
        Self::handle()
    }
}

/// What the actor remembers between commands: the two values it can echo.
#[derive(Debug)]
struct Echo {
    volume: f32,
    muted: bool,
}

impl Default for Echo {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
        }
    }
}

/// The actor loop. `blocking_recv` is correct here: this is a dedicated OS thread, never a tokio
/// worker, so it cannot stall an async executor.
fn run(commands: &mut mpsc::Receiver<PlaybackCommand>, events: &mpsc::Sender<PlaybackEvent>) {
    let mut echo = Echo::default();
    while let Some(command) = commands.blocking_recv() {
        if let Some(event) = respond(command, &mut echo) {
            if events.blocking_send(event).is_err() {
                // The controller dropped its receiver: nothing left to talk to.
                break;
            }
        }
    }
}

fn respond(command: PlaybackCommand, echo: &mut Echo) -> Option<PlaybackEvent> {
    match command {
        // The one thing a null engine must never do is pretend. Recoverable, because the user can
        // still browse, download, or retry once an engine exists for this platform.
        PlaybackCommand::Play(_) => Some(PlaybackEvent::Failed(PlaybackFailure::recoverable(
            UNAVAILABLE_MESSAGE,
        ))),
        PlaybackCommand::SetVolume(level) => {
            echo.volume = if level.is_finite() {
                level.clamp(0.0, 1.0)
            } else {
                echo.volume
            };
            Some(PlaybackEvent::VolumeChanged {
                level: echo.volume,
                muted: echo.muted,
            })
        }
        PlaybackCommand::SetMuted(muted) => {
            echo.muted = muted;
            Some(PlaybackEvent::VolumeChanged {
                level: echo.volume,
                muted: echo.muted,
            })
        }
        // Transport commands cannot succeed because `Play` already failed: the controller never
        // leaves `Failed` to send them. Dropping them keeps the actor total without inventing
        // failures the user did not cause.
        PlaybackCommand::Pause
        | PlaybackCommand::Resume
        | PlaybackCommand::SeekTo(_)
        | PlaybackCommand::SelectTracks(_)
        | PlaybackCommand::SetFullscreen(_)
        | PlaybackCommand::SetPlaybackRate(_)
        | PlaybackCommand::Stop => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_domain::time::TICKS_PER_SECOND;
    use rustflix_domain::{ItemId, PlaybackMode, PlaybackRequest, PlaybackSource, TrackSelection};
    use std::time::Duration;

    fn request() -> PlaybackRequest {
        PlaybackRequest {
            item_id: ItemId::new("item"),
            title: "Generated fixture".into(),
            source: PlaybackSource::Offline {
                item_id: ItemId::new("item"),
                path: "/tmp/h264_aac.mp4".into(),
            },
            mode: PlaybackMode::DirectPlay,
            start_position_ticks: 0,
            duration_ticks: Some(6 * TICKS_PER_SECOND),
            tracks: TrackSelection::default(),
        }
    }

    #[tokio::test]
    async fn play_is_refused_with_a_recoverable_failure() {
        let mut handle = NullEngine::handle();
        handle
            .send(PlaybackCommand::Play(Box::new(request())))
            .await
            .unwrap();
        let event =
            tokio::time::timeout(Duration::from_secs(1), async { handle.events.recv().await })
                .await
                .expect("the null engine must answer `Play`")
                .expect("the event channel must stay open");
        match event {
            PlaybackEvent::Failed(failure) => {
                assert!(failure.recoverable, "the user must be able to retry later");
                assert_eq!(failure.message, UNAVAILABLE_MESSAGE);
            }
            other => panic!("expected a recoverable failure, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn volume_and_mute_are_echoed_so_the_ui_state_stays_consistent() {
        let mut handle = NullEngine::handle();
        handle.send(PlaybackCommand::SetVolume(0.4)).await.unwrap();
        assert_eq!(
            handle.events.recv().await.unwrap(),
            PlaybackEvent::VolumeChanged {
                level: 0.4,
                muted: false
            }
        );
        handle.send(PlaybackCommand::SetMuted(true)).await.unwrap();
        assert_eq!(
            handle.events.recv().await.unwrap(),
            PlaybackEvent::VolumeChanged {
                level: 0.4,
                muted: true
            }
        );
        // Non-finite input keeps the previous level instead of producing a NaN for the UI.
        handle
            .send(PlaybackCommand::SetVolume(f32::NAN))
            .await
            .unwrap();
        assert_eq!(
            handle.events.recv().await.unwrap(),
            PlaybackEvent::VolumeChanged {
                level: 0.4,
                muted: true
            }
        );
    }

    #[tokio::test]
    async fn transport_commands_produce_no_events() {
        let mut handle = NullEngine::handle();
        for command in [
            PlaybackCommand::Pause,
            PlaybackCommand::Resume,
            PlaybackCommand::SeekTo(1_000),
            PlaybackCommand::Stop,
            PlaybackCommand::SetPlaybackRate(1.5),
            PlaybackCommand::SetFullscreen(true),
        ] {
            handle.send(command).await.unwrap();
        }
        // A following volume echo proves the actor drained all of them in order.
        handle.send(PlaybackCommand::SetVolume(1.0)).await.unwrap();
        assert_eq!(
            handle.events.recv().await.unwrap(),
            PlaybackEvent::VolumeChanged {
                level: 1.0,
                muted: false
            }
        );
        assert!(
            handle.events.try_recv().is_err(),
            "no other event may follow"
        );
    }

    #[test]
    fn capabilities_are_empty_and_the_trait_reports_the_same_set() {
        let engine = NullEngine::new();
        assert_eq!(engine.capabilities(), null_capabilities());
        assert!(engine.capabilities().containers.is_empty());
        let boxed: Box<dyn PlaybackEngine> = Box::new(NullEngine);
        assert_eq!(boxed.capabilities(), null_capabilities());
        let _handle = boxed.into_handle();
    }
}
