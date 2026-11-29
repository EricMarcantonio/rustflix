//! Playback contract: the messages exchanged between the controller (which owns state) and a
//! platform engine (which only decodes and renders).
//!
//! The controller never blocks on the engine: commands are sent into a channel and progress
//! comes back as events. This keeps the trait surface small enough for both a native engine
//! (libmpv / GStreamer) and a platform bridge (AVPlayer / Media3) to implement.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::ids::ItemId;
use crate::media::MediaStreamKind;
use crate::time::Ticks;

/// How a stream is delivered to the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackMode {
    /// Original file, decoded by the client.
    DirectPlay,
    /// Server remuxes (container change only).
    DirectStream,
    /// Server re-encodes.
    Transcode,
}

impl PlaybackMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DirectPlay => "Direct Play",
            Self::DirectStream => "Direct Stream",
            Self::Transcode => "Transcode",
        }
    }
}

/// Where the bytes come from. Offline sources must be playable with no network access, so they
/// never require a token, refresh or metadata request.
///
/// `Debug` is hand-written: a server-provided stream URL can carry `ApiKey=<token>` (measured on
/// Ferrofin v1.5.3) and `headers` carries the `Authorization` value, so both are redacted.
#[derive(Clone, PartialEq, Eq)]
pub enum PlaybackSource {
    Remote {
        item_id: ItemId,
        media_source_id: String,
        url: Url,
        /// Headers the engine must send (e.g. the `Authorization` header). The token never
        /// appears in the URL itself, and this list is never logged.
        headers: Vec<(String, String)>,
    },
    Offline {
        item_id: ItemId,
        path: PathBuf,
    },
}

impl PlaybackSource {
    pub fn item_id(&self) -> &ItemId {
        match self {
            Self::Remote { item_id, .. } | Self::Offline { item_id, .. } => item_id,
        }
    }

    pub fn is_offline(&self) -> bool {
        matches!(self, Self::Offline { .. })
    }
}

impl std::fmt::Debug for PlaybackSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Remote {
                item_id,
                media_source_id,
                url,
                headers,
            } => f
                .debug_struct("Remote")
                .field("item_id", item_id)
                .field("media_source_id", media_source_id)
                .field("url", &RedactedUrl(url))
                .field("headers", &RedactedHeaders(headers))
                .finish(),
            Self::Offline { item_id, path } => f
                .debug_struct("Offline")
                .field("item_id", item_id)
                .field("path", path)
                .finish(),
        }
    }
}

/// Prints a URL without its query, except for the path/keys that carry no secret. Query strings on
/// media-server URLs routinely contain `ApiKey` or `api_key`; the whole query is dropped.
struct RedactedUrl<'a>(&'a Url);

impl std::fmt::Debug for RedactedUrl<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut clone = self.0.clone();
        if clone.query().is_some() {
            clone.set_query(Some("<redacted>"));
        }
        f.write_str(clone.as_str())
    }
}

/// Prints header names only. Values are credentials (`Authorization: MediaBrowser … Token="…"`).
struct RedactedHeaders<'a>(&'a [(String, String)]);

impl std::fmt::Debug for RedactedHeaders<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.0.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_tuple("headers").field(&names).finish()
    }
}

/// Declared capabilities of an engine, used to choose direct play / direct stream / transcode.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EngineCapabilities {
    /// Lower-case container names, e.g. `mkv`, `mp4`.
    pub containers: Vec<String>,
    /// Lower-case video codec names, e.g. `h264`, `hevc`, `vp9`.
    pub video_codecs: Vec<String>,
    /// Lower-case audio codec names, e.g. `aac`, `eac3`, `flac`.
    pub audio_codecs: Vec<String>,
    /// Lower-case subtitle codecs, e.g. `subrip`, `ass`, `webvtt`.
    pub subtitle_codecs: Vec<String>,
    pub hardware_decode: bool,
    pub hdr: bool,
    pub audio_passthrough: bool,
    pub seek: bool,
    pub picture_in_picture: bool,
}

impl EngineCapabilities {
    fn contains_ignore_case(list: &[String], value: &str) -> bool {
        list.iter().any(|entry| entry.eq_ignore_ascii_case(value))
    }

    pub fn supports_container(&self, container: &str) -> bool {
        Self::contains_ignore_case(&self.containers, container)
    }

    pub fn supports_video_codec(&self, codec: &str) -> bool {
        Self::contains_ignore_case(&self.video_codecs, codec)
    }

    pub fn supports_audio_codec(&self, codec: &str) -> bool {
        Self::contains_ignore_case(&self.audio_codecs, codec)
    }

    pub fn supports_subtitle_codec(&self, codec: &str) -> bool {
        Self::contains_ignore_case(&self.subtitle_codecs, codec)
    }
}

/// Requested track selection; `None` means "engine default" and never "disable".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackSelection {
    pub audio_index: Option<i32>,
    pub subtitle_index: Option<i32>,
}

/// Everything an engine needs to start playback.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackRequest {
    pub item_id: ItemId,
    pub title: String,
    pub source: PlaybackSource,
    pub mode: PlaybackMode,
    pub start_position_ticks: Ticks,
    pub duration_ticks: Option<Ticks>,
    pub tracks: TrackSelection,
}

/// A selectable track as reported by the engine (indices match the server stream indices where
/// the engine preserves them).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub index: i32,
    pub kind: MediaStreamKind,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
}

impl TrackInfo {
    /// Track menu label: title, else language, else `Track {index}`, plus `(default)`.
    pub fn label(&self) -> String {
        let name = self
            .title
            .clone()
            .or_else(|| self.language.clone())
            .unwrap_or_else(|| format!("Track {}", self.index));
        if self.is_default {
            format!("{name} (default)")
        } else {
            name
        }
    }
}

/// Terminal playback failure. Carries a user-facing message only; internal detail is logged by
/// the engine, never merged into this string.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackFailure {
    pub message: String,
    pub recoverable: bool,
}

impl PlaybackFailure {
    pub fn fatal(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            recoverable: false,
        }
    }

    pub fn recoverable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            recoverable: true,
        }
    }
}

/// Controller-owned playback state machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PlaybackState {
    #[default]
    Idle,
    Preparing,
    Playing,
    Paused,
    Buffering,
    Ended,
    Failed(PlaybackFailure),
}

impl PlaybackState {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Preparing => "preparing",
            Self::Playing => "playing",
            Self::Paused => "paused",
            Self::Buffering => "buffering",
            Self::Ended => "ended",
            Self::Failed(_) => "failed",
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Playing | Self::Paused | Self::Buffering
        )
    }

    /// Legal transitions. Anything outside this table is an error, not a silent no-op.
    pub fn can_transition_to(&self, next: &PlaybackState) -> bool {
        use PlaybackState::*;
        match (self, next) {
            (Idle, Preparing) => true,
            (Preparing, Playing | Buffering | Paused | Ended | Failed(_)) => true,
            (Preparing, Idle) => true,
            (Playing, Paused | Buffering | Ended | Idle | Failed(_)) => true,
            (Paused, Playing | Buffering | Idle | Ended | Failed(_)) => true,
            (Buffering, Playing | Paused | Idle | Ended | Failed(_)) => true,
            (Ended, Idle | Preparing) => true,
            (Failed(_), Idle | Preparing) => true,
            (a, b) if a == b => true,
            _ => false,
        }
    }
}

/// Commands accepted by an engine. Sent over a bounded channel so a slow engine cannot grow
/// memory without bound.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaybackCommand {
    Play(Box<PlaybackRequest>),
    Pause,
    Resume,
    SeekTo(Ticks),
    SetVolume(f32),
    SetMuted(bool),
    SelectTracks(TrackSelection),
    SetFullscreen(bool),
    SetPlaybackRate(f32),
    Stop,
}

/// Events emitted by an engine towards the controller.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaybackEvent {
    StateChanged(PlaybackState),
    Position {
        position_ticks: Ticks,
        duration_ticks: Option<Ticks>,
    },
    TracksAvailable {
        audio: Vec<TrackInfo>,
        subtitles: Vec<TrackInfo>,
    },
    VolumeChanged {
        level: f32,
        muted: bool,
    },
    Ended,
    Failed(PlaybackFailure),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_machine_rejects_impossible_transitions() {
        use PlaybackState::*;
        assert!(Idle.can_transition_to(&Preparing));
        assert!(Preparing.can_transition_to(&Playing));
        assert!(Playing.can_transition_to(&Paused));
        assert!(Paused.can_transition_to(&Idle));
        assert!(!Idle.can_transition_to(&Playing));
        assert!(!Ended.can_transition_to(&Playing));
        assert!(!Playing.can_transition_to(&Preparing));
        assert!(Playing.can_transition_to(&Playing));
    }

    #[test]
    fn capabilities_match_case_insensitively_and_ignore_unknown() {
        let caps = EngineCapabilities {
            containers: vec!["mkv".into(), "mp4".into()],
            video_codecs: vec!["H264".into()],
            ..EngineCapabilities::default()
        };
        assert!(caps.supports_container("MKV"));
        assert!(caps.supports_video_codec("h264"));
        assert!(!caps.supports_audio_codec("aac"));
    }

    #[test]
    fn track_labels() {
        let track = TrackInfo {
            index: 3,
            kind: MediaStreamKind::Audio,
            language: Some("eng".into()),
            title: None,
            is_default: true,
        };
        assert_eq!(track.label(), "eng (default)");
        let bare = TrackInfo {
            index: 5,
            kind: MediaStreamKind::Subtitle,
            language: None,
            title: None,
            is_default: false,
        };
        assert_eq!(bare.label(), "Track 5");
    }

    #[test]
    fn debug_never_prints_tokens_from_urls_or_headers() {
        let source = PlaybackSource::Remote {
            item_id: ItemId::new("i"),
            media_source_id: "src".into(),
            url: Url::parse(
                "http://127.0.0.1:8096/videos/abc/master.m3u8?ApiKey=super-secret-token",
            )
            .unwrap(),
            headers: vec![(
                "Authorization".to_owned(),
                "MediaBrowser Token=\"super-secret-token\"".to_owned(),
            )],
        };
        let rendered = format!("{source:?}");
        assert!(!rendered.contains("super-secret-token"), "{rendered}");
        assert!(rendered.contains("Authorization"), "{rendered}");
        assert!(rendered.contains("127.0.0.1"), "{rendered}");
    }

    #[test]
    fn offline_sources_are_identified() {
        let source = PlaybackSource::Offline {
            item_id: ItemId::new("i"),
            path: PathBuf::from("/tmp/a.mkv"),
        };
        assert!(source.is_offline());
        assert_eq!(source.item_id().as_str(), "i");
    }

    #[test]
    fn states_report_activity_and_labels() {
        for (state, label) in [
            (PlaybackState::Idle, "idle"),
            (PlaybackState::Preparing, "preparing"),
            (PlaybackState::Playing, "playing"),
            (PlaybackState::Paused, "paused"),
            (PlaybackState::Buffering, "buffering"),
            (PlaybackState::Ended, "ended"),
            (
                PlaybackState::Failed(PlaybackFailure::fatal("boom")),
                "failed",
            ),
        ] {
            assert_eq!(state.label(), label);
        }
        assert!(!PlaybackState::Idle.is_active());
        assert!(PlaybackState::Buffering.is_active());
        assert!(!PlaybackState::Ended.is_active());
        assert_eq!(PlaybackState::default(), PlaybackState::Idle);
        assert_eq!(PlaybackMode::Transcode.as_str(), "Transcode");
    }

    #[test]
    fn failures_record_whether_a_retry_can_help() {
        assert!(!PlaybackFailure::fatal("decoder").recoverable);
        assert!(PlaybackFailure::recoverable("stall").recoverable);
    }

    #[test]
    fn subtitle_codec_support_is_checked_like_the_other_kinds() {
        let caps = EngineCapabilities {
            subtitle_codecs: vec!["subrip".into()],
            ..EngineCapabilities::default()
        };
        assert!(caps.supports_subtitle_codec("SubRip"));
        assert!(!caps.supports_subtitle_codec("ass"));
    }

    #[test]
    fn track_selection_defaults_mean_engine_default() {
        let tracks = TrackSelection::default();
        assert_eq!(tracks.audio_index, None);
        assert_eq!(tracks.subtitle_index, None);
    }
}
