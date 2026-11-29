//! Pure translation of engine events into the playback contract.
//!
//! libmpv is an event source: `wait_event` yields `FileLoaded`, `PlaybackRestart`, `EndFile`,
//! `PropertyChange` and friends. This module turns them into [`PlaybackEvent`]s, and it does so
//! through a neutral [`MpvEventKind`] rather than through the binding's borrowed `Event<'_>`
//! type. Two reasons, both practical:
//!
//! * the mapping is testable on a host with no libmpv installed and no file to play;
//! * the actor's state (current position, known duration) is plain data, so the reduction can be
//!   checked step by step in a unit test.
//!
//! ## Failure text is fixed on purpose
//!
//! `EndFile(error)` carries mpv's own message, which can contain the file path or the media URL.
//! [`EventMapper`] never copies that text into a [`PlaybackFailure`]: the contract string is a
//! fixed user-facing sentence, and the engine's detail goes to the log after [`crate::mapping::redact_uri`].

use rustflix_domain::{PlaybackEvent, PlaybackFailure, PlaybackState, Ticks};
use tracing::warn;

use crate::mapping::{redact_uri, seconds_to_ticks, PropertyValue};

/// User-facing text for a decoder/demuxer failure. Fixed, so no path or URL can reach the UI.
pub const FAILURE_MESSAGE: &str = "The media engine could not open or decode this file.";

/// Why mpv stopped playing the current file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EndFile {
    /// Played to the end.
    Eof,
    /// We asked it to stop.
    Stop,
    /// The player is shutting down.
    Quit,
    /// The file was redirected; mpv reloads it itself.
    Redirect,
    /// Demux or decode failure. Holds mpv's raw text for the log only — never for the UI.
    Error(String),
}

/// The engine events this adapter reacts to, freed of libmpv's borrows.
#[derive(Clone, Debug, PartialEq)]
pub enum MpvEventKind {
    /// The file was loaded and playback is about to start.
    FileLoaded,
    /// Playback (re)started, e.g. after a seek.
    PlaybackRestart,
    /// The current file stopped, for whatever reason.
    EndFile(EndFile),
    /// An observed property changed.
    Property {
        name: &'static str,
        value: PropertyValue,
    },
    /// Anything this adapter does not care about (`VideoReconfig`, `LogMessage`, …).
    Ignored,
}

/// Reduces engine events into contract events while remembering what the engine last said.
///
/// State is deliberately minimal: what the contract needs to emit an honest `Position`, and the
/// last state the controller was told, so identical `pause` values do not produce duplicate
/// transitions the controller would reject as illegal.
#[derive(Debug, Default)]
pub struct EventMapper {
    position: Ticks,
    duration: Option<Ticks>,
    reported_state: Option<PlaybackState>,
    /// True between `FileLoaded` and the end of that file. Property changes that arrive before a
    /// file is loaded describe the handle, not a session, and must not be reported as playback.
    loaded: bool,
}

impl EventMapper {
    pub fn new() -> Self {
        Self::default()
    }

    /// Last position the engine reported, in ticks.
    pub fn position(&self) -> Ticks {
        self.position
    }

    /// Last duration the engine reported, if it has seen one.
    pub fn duration(&self) -> Option<Ticks> {
        self.duration
    }

    /// Maps one engine event. `None` means "nothing the controller needs to hear".
    pub fn map(&mut self, kind: MpvEventKind) -> Option<PlaybackEvent> {
        match kind {
            MpvEventKind::FileLoaded => {
                self.position = 0;
                self.loaded = true;
                self.state_changed(PlaybackState::Playing)
            }
            MpvEventKind::PlaybackRestart => None,
            MpvEventKind::EndFile(reason) => self.map_end_file(reason),
            MpvEventKind::Property { name, value } => self.map_property(name, value),
            MpvEventKind::Ignored => None,
        }
    }

    fn map_end_file(&mut self, reason: EndFile) -> Option<PlaybackEvent> {
        self.loaded = false;
        match reason {
            EndFile::Eof => {
                self.position = self.duration.unwrap_or(self.position);
                self.reported_state = Some(PlaybackState::Ended);
                Some(PlaybackEvent::Ended)
            }
            // We asked for it; the controller already moved to `Idle`.
            EndFile::Stop | EndFile::Quit => None,
            // mpv reloads the target itself; the next event of interest is `FileLoaded`.
            EndFile::Redirect => None,
            EndFile::Error(detail) => {
                warn!(
                    detail = %redact_uri(&detail),
                    "mpv reported a demux or decode failure"
                );
                Some(PlaybackEvent::Failed(PlaybackFailure::recoverable(
                    FAILURE_MESSAGE,
                )))
            }
        }
    }

    fn map_property(&mut self, name: &'static str, value: PropertyValue) -> Option<PlaybackEvent> {
        match (name, value) {
            ("time-pos", PropertyValue::Double(seconds)) if self.loaded => {
                self.position = seconds_to_ticks(seconds);
                Some(PlaybackEvent::Position {
                    position_ticks: self.position,
                    duration_ticks: self.duration,
                })
            }
            ("duration", PropertyValue::Double(seconds)) => {
                // A file with no duration (a live stream) reports 0; keep "unknown" instead of
                // claiming a zero-length item.
                let duration = seconds_to_ticks(seconds);
                self.duration = (duration > 0).then_some(duration);
                None
            }
            ("pause", PropertyValue::Flag(paused)) if self.loaded => {
                let next = if paused {
                    PlaybackState::Paused
                } else {
                    PlaybackState::Playing
                };
                self.state_changed(next)
            }
            _ => None,
        }
    }

    /// Emits a state transition only when it differs from the last one reported.
    fn state_changed(&mut self, next: PlaybackState) -> Option<PlaybackEvent> {
        if self.reported_state.as_ref() == Some(&next) {
            return None;
        }
        self.reported_state = Some(next.clone());
        Some(PlaybackEvent::StateChanged(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loaded_file_starts_playing_once() {
        let mut mapper = EventMapper::new();
        assert_eq!(
            mapper.map(MpvEventKind::FileLoaded),
            Some(PlaybackEvent::StateChanged(PlaybackState::Playing))
        );
        // A second FileLoaded without an intervening state change must not repeat the transition:
        // the controller rejects `Playing -> Playing` from an engine.
        assert_eq!(mapper.map(MpvEventKind::FileLoaded), None);
    }

    #[test]
    fn position_events_carry_the_last_known_duration() {
        let mut mapper = EventMapper::new();
        // Position samples before a file is loaded describe the idle handle, not a session.
        assert_eq!(
            mapper.map(MpvEventKind::Property {
                name: "time-pos",
                value: PropertyValue::Double(4.0)
            }),
            None
        );
        mapper.map(MpvEventKind::FileLoaded);
        assert_eq!(
            mapper.map(MpvEventKind::Property {
                name: "duration",
                value: PropertyValue::Double(6.0)
            }),
            None,
            "a duration alone is not a contract event"
        );
        assert_eq!(
            mapper.map(MpvEventKind::Property {
                name: "time-pos",
                value: PropertyValue::Double(2.5)
            }),
            Some(PlaybackEvent::Position {
                position_ticks: 25_000_000,
                duration_ticks: Some(60_000_000)
            })
        );
        assert_eq!(mapper.position(), 25_000_000);
        assert_eq!(mapper.duration(), Some(60_000_000));
    }

    #[test]
    fn a_zero_duration_is_treated_as_unknown() {
        let mut mapper = EventMapper::new();
        mapper.map(MpvEventKind::Property {
            name: "duration",
            value: PropertyValue::Double(0.0),
        });
        assert_eq!(mapper.duration(), None);
    }

    #[test]
    fn pause_changes_become_state_transitions_and_repeats_are_dropped() {
        let mut mapper = EventMapper::new();
        mapper.map(MpvEventKind::FileLoaded);
        assert_eq!(
            mapper.map(MpvEventKind::Property {
                name: "pause",
                value: PropertyValue::Flag(true)
            }),
            Some(PlaybackEvent::StateChanged(PlaybackState::Paused))
        );
        assert_eq!(
            mapper.map(MpvEventKind::Property {
                name: "pause",
                value: PropertyValue::Flag(true)
            }),
            None
        );
        assert_eq!(
            mapper.map(MpvEventKind::Property {
                name: "pause",
                value: PropertyValue::Flag(false)
            }),
            Some(PlaybackEvent::StateChanged(PlaybackState::Playing))
        );
    }

    #[test]
    fn end_of_file_reports_the_final_position_as_ended() {
        let mut mapper = EventMapper::new();
        mapper.map(MpvEventKind::FileLoaded);
        mapper.map(MpvEventKind::Property {
            name: "duration",
            value: PropertyValue::Double(6.0),
        });
        assert_eq!(
            mapper.map(MpvEventKind::EndFile(EndFile::Eof)),
            Some(PlaybackEvent::Ended)
        );
        assert_eq!(mapper.position(), 60_000_000);
    }

    #[test]
    fn our_own_stop_and_shutdown_are_not_reported_as_endings_the_user_did_not_cause() {
        for reason in [EndFile::Stop, EndFile::Quit, EndFile::Redirect] {
            let mut mapper = EventMapper::new();
            assert_eq!(mapper.map(MpvEventKind::EndFile(reason)), None);
        }
    }

    #[test]
    fn a_decode_error_is_recoverable_and_never_quotes_the_engine() {
        let mut mapper = EventMapper::new();
        let event = mapper.map(MpvEventKind::EndFile(EndFile::Error(
            "Failed to open https://media.local/Videos/a/stream?api_key=SECRET".to_owned(),
        )));
        match event {
            Some(PlaybackEvent::Failed(failure)) => {
                assert!(failure.recoverable);
                assert_eq!(failure.message, FAILURE_MESSAGE);
                assert!(!failure.message.contains("http"));
                assert!(!failure.message.contains("SECRET"));
            }
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn a_pause_change_before_a_file_loads_is_not_playback() {
        // `observe_property` delivers the current value immediately, so a handle with no file
        // reports `pause=false` at start-up. Reporting that as `Playing` would be a lie.
        let mut mapper = EventMapper::new();
        assert_eq!(
            mapper.map(MpvEventKind::Property {
                name: "pause",
                value: PropertyValue::Flag(false)
            }),
            None
        );
        assert_eq!(
            mapper.map(MpvEventKind::FileLoaded),
            Some(PlaybackEvent::StateChanged(PlaybackState::Playing))
        );
        // After the file ends the handle is idle again: a later `pause` change is not a session.
        mapper.map(MpvEventKind::EndFile(EndFile::Eof));
        assert_eq!(
            mapper.map(MpvEventKind::Property {
                name: "pause",
                value: PropertyValue::Flag(true)
            }),
            None
        );
    }

    #[test]
    fn uninteresting_events_and_properties_are_dropped() {
        let mut mapper = EventMapper::new();
        assert_eq!(mapper.map(MpvEventKind::Ignored), None);
        assert_eq!(mapper.map(MpvEventKind::PlaybackRestart), None);
        assert_eq!(
            mapper.map(MpvEventKind::Property {
                name: "video-params",
                value: PropertyValue::Int(1)
            }),
            None
        );
    }
}
