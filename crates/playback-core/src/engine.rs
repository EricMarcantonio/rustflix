//! Engine boundary.
//!
//! An engine is created by the platform layer, reports its capabilities synchronously, and is
//! then split into a command sender and an event receiver. Commands are bounded so a stalled
//! engine cannot grow the queue without bound.

use rustflix_domain::{EngineCapabilities, PlaybackCommand, PlaybackEvent};
use tokio::sync::mpsc;

use crate::error::PlaybackError;

/// Capacity of the command/event channels. Small on purpose: playback is interactive and a
/// backlog means the engine is wedged.
pub const CHANNEL_CAPACITY: usize = 32;

/// The two halves of a running engine.
pub struct EngineHandle {
    pub capabilities: EngineCapabilities,
    pub commands: mpsc::Sender<PlaybackCommand>,
    pub events: mpsc::Receiver<PlaybackEvent>,
}

impl EngineHandle {
    /// Creates a connected pair for tests or for adapters that own their own threads.
    pub fn channel_pair(
        capabilities: EngineCapabilities,
    ) -> (
        EngineHandle,
        mpsc::Receiver<PlaybackCommand>,
        mpsc::Sender<PlaybackEvent>,
    ) {
        let (command_tx, command_rx) = mpsc::channel(CHANNEL_CAPACITY);
        let (event_tx, event_rx) = mpsc::channel(CHANNEL_CAPACITY);
        (
            EngineHandle {
                capabilities,
                commands: command_tx,
                events: event_rx,
            },
            command_rx,
            event_tx,
        )
    }

    /// Sends one command, translating a closed channel into an explicit error.
    pub async fn send(&self, command: PlaybackCommand) -> Result<(), PlaybackError> {
        self.commands
            .send(command)
            .await
            .map_err(|_| PlaybackError::EngineUnavailable {
                reason: "command channel closed".to_owned(),
            })
    }
}

/// Implemented by platform engines (`playback-desktop`, iOS/Android bridges).
pub trait PlaybackEngine: Send {
    fn capabilities(&self) -> EngineCapabilities;
    /// Consumes the engine, returning the handles the controller drives.
    fn into_handle(self: Box<Self>) -> EngineHandle;
}
