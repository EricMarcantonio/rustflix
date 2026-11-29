//! Pure translation of the playback contract into mpv actions.
//!
//! The mapping is a pure function of a [`PlaybackCommand`]. Keeping it free of libmpv is what
//! makes it testable on a machine with no mpv installed, and it pins down exactly which mpv
//! property or command implements each contract message.
//!
//! | `PlaybackCommand` | mpv |
//! |---|---|
//! | `Play(..)` | `start` (option, when resuming), `http-header-fields` (when headers exist), `loadfile <uri> replace` |
//! | `Pause` / `Resume` | `pause` = `yes` / `no` |
//! | `SeekTo(ticks)` | `seek <seconds> absolute+exact` |
//! | `SetVolume(0.0..=1.0)` | `volume` = `0..=100` |
//! | `SetMuted(bool)` | `mute` = `yes` / `no` |
//! | `SelectTracks(..)` | `aid` / `sid` (never `no`, which would disable a track) |
//! | `SetPlaybackRate(r)` | `speed` = `r` |
//! | `Stop` | `stop` |
//! | `SetFullscreen(bool)` | rejected: fullscreen belongs to the app window, not the engine |
//!
//! Nothing here logs. Where a value is sensitive (request headers, the media URI) the type's
//! `Debug` implementation redacts it, so an accidental `{:?}` in a log line cannot leak a token
//! (`PlaybackSource` headers are never logged — `docs/PLAYBACK.md`).

use std::fmt;

use rustflix_domain::time::TICKS_PER_SECOND;
use rustflix_domain::{PlaybackCommand, PlaybackRequest, PlaybackSource, Ticks, TrackSelection};

/// Highest value mpv's `volume` property accepts (100 is unity gain).
pub const MPV_VOLUME_MAX: f64 = 100.0;

/// Lowest playback rate the adapter accepts, mirroring `playback-core`'s controller check.
pub const RATE_MIN: f64 = 0.25;
/// Highest playback rate the adapter accepts.
pub const RATE_MAX: f64 = 4.0;

/// One imperative action on an mpv handle.
///
/// The actor executes these; nothing else constructs mpv calls, so the surface that touches the
/// C API stays in one place.
#[derive(Clone, PartialEq)]
pub enum MpvAction {
    /// Set a property to a scalar.
    SetProperty {
        name: &'static str,
        value: PropertyValue,
    },
    /// Set a string-valued property. Always redacted in `Debug`.
    SetStringProperty { name: &'static str, value: String },
    /// Run an mpv command (`stop`, `seek`, …).
    Command {
        name: &'static str,
        args: Vec<String>,
    },
    /// Load a media URI. Redacted in `Debug`.
    LoadFile { uri: String, replace: bool },
}

/// A scalar mpv property value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PropertyValue {
    Flag(bool),
    Int(i64),
    Double(f64),
}

impl fmt::Debug for MpvAction {
    /// Redacting `Debug`: this type is the one likely to be logged, and two of its variants carry
    /// secrets by construction (the media URI's query string and the auth headers).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SetProperty { name, value } => f
                .debug_struct("SetProperty")
                .field("name", name)
                .field("value", value)
                .finish(),
            Self::SetStringProperty { name, value } => {
                let len = value.len();
                f.debug_struct("SetStringProperty")
                    .field("name", name)
                    .field("value", &format!("<{len} bytes redacted>"))
                    .finish()
            }
            Self::Command { name, args } => f
                .debug_struct("Command")
                .field("name", name)
                .field("args", args)
                .finish(),
            Self::LoadFile { uri, replace } => f
                .debug_struct("LoadFile")
                .field("uri", &redact_uri(uri))
                .field("replace", replace)
                .finish(),
        }
    }
}

/// The mpv actions that implement one contract command, or the reason the engine refuses it.
#[derive(Clone, Debug, PartialEq)]
pub struct MappedCommand {
    pub actions: Vec<MpvAction>,
    /// `Some(reason)` when the adapter cannot express the command at all. The reason is static,
    /// user-safe text with no path and no URL in it; the actor turns it into a recoverable
    /// failure so the UI can say something true instead of nothing happening.
    pub rejected: Option<&'static str>,
}

impl MappedCommand {
    fn actions(actions: Vec<MpvAction>) -> Self {
        Self {
            actions,
            rejected: None,
        }
    }

    fn rejected(reason: &'static str) -> Self {
        Self {
            actions: Vec::new(),
            rejected: Some(reason),
        }
    }

    fn single(action: MpvAction) -> Self {
        Self::actions(vec![action])
    }
}

/// Reason text used when the adapter refuses a command. Kept as constants so tests assert the
/// exact wording that reaches the UI.
pub mod rejections {
    pub const NON_FINITE_VOLUME: &str = "volume must be a finite number";
    pub const NEGATIVE_SEEK: &str = "seek target must not be negative";
    pub const RATE_OUT_OF_RANGE: &str = "playback rate must be between 0.25 and 4.0";
    pub const HEADER_CONTROL_CHARACTER: &str =
        "a request header contains a control character and was not sent";
    pub const HEADER_COMMA: &str =
        "a request header value contains a comma, which the engine's header list cannot carry";
    pub const NEGATIVE_TRACK_INDEX: &str = "track index must not be negative";
    pub const FULLSCREEN_IS_APP_OWNED: &str = "fullscreen is owned by the application window";
}

/// Converts ticks to the seconds mpv speaks, clamping negatives to zero.
pub fn ticks_to_seconds(ticks: Ticks) -> f64 {
    ticks.max(0) as f64 / TICKS_PER_SECOND as f64
}

/// Converts mpv's seconds back to ticks, treating non-finite and negative input as zero.
pub fn seconds_to_ticks(seconds: f64) -> Ticks {
    if !seconds.is_finite() || seconds <= 0.0 {
        return 0;
    }
    // Saturating: a bogus duration from a server must not overflow the contract type.
    let ticks = seconds * TICKS_PER_SECOND as f64;
    if ticks >= Ticks::MAX as f64 {
        Ticks::MAX
    } else {
        ticks.round() as Ticks
    }
}

/// mpv needs seconds as text in command arguments. Three decimals is 1 ms, finer than any tick
/// the UI can show.
fn seconds_arg(seconds: f64) -> String {
    format!("{seconds:.3}")
}

/// Strips everything that must never reach a log line or an error message: userinfo, query string
/// and fragment.
///
/// Scheme, host, port and path survive so a log line can still be matched to a request. The
/// markers `?<redacted>` / `#<redacted>` record that something was removed, which is the useful
/// part of the signal. Pure, allocation-light, no `url` dependency.
pub fn redact_uri(uri: &str) -> String {
    let (without_query, had_query) = match uri.find('?') {
        Some(at) => (&uri[..at], true),
        None => (uri, false),
    };
    let (without_fragment, had_fragment) = match without_query.find('#') {
        Some(at) => (&without_query[..at], true),
        None => (without_query, false),
    };

    let mut out = String::with_capacity(without_fragment.len() + 24);
    let mut userinfo_redacted = false;
    if let Some(scheme_end) = without_fragment.find("://") {
        let authority_start = scheme_end + 3;
        let authority_end = without_fragment[authority_start..]
            .find('/')
            .map_or(without_fragment.len(), |at| authority_start + at);
        let authority = &without_fragment[authority_start..authority_end];
        if let Some(at) = authority.rfind('@') {
            out.push_str(&without_fragment[..authority_start]);
            out.push_str("***@");
            out.push_str(&authority[at + 1..]);
            out.push_str(&without_fragment[authority_end..]);
            userinfo_redacted = true;
        }
    }
    if !userinfo_redacted {
        out.push_str(without_fragment);
    }
    if had_query {
        out.push_str("?<redacted>");
    }
    if had_fragment {
        out.push_str("#<redacted>");
    }
    out
}

/// True when a header name or value would let a caller inject extra header lines.
fn header_is_safe(name: &str, value: &str) -> Result<(), &'static str> {
    let has_control = |text: &str| text.chars().any(|c| c.is_control());
    if name.is_empty() || has_control(name) || has_control(value) {
        return Err(rejections::HEADER_CONTROL_CHARACTER);
    }
    if value.contains(',') {
        // mpv's header list is comma-separated, so a comma inside a value would silently split
        // one header into two.
        return Err(rejections::HEADER_COMMA);
    }
    Ok(())
}

fn map_tracks(tracks: &TrackSelection) -> Result<Vec<MpvAction>, &'static str> {
    let mut actions = Vec::new();
    // `None` means "engine default", never "disable": a negative or zero index in mpv means
    // "no track", so a negative selection is refused rather than forwarded.
    if let Some(index) = tracks.audio_index {
        if index < 0 {
            return Err(rejections::NEGATIVE_TRACK_INDEX);
        }
        actions.push(MpvAction::SetProperty {
            name: "aid",
            value: PropertyValue::Int(i64::from(index)),
        });
    }
    if let Some(index) = tracks.subtitle_index {
        if index < 0 {
            return Err(rejections::NEGATIVE_TRACK_INDEX);
        }
        actions.push(MpvAction::SetProperty {
            name: "sid",
            value: PropertyValue::Int(i64::from(index)),
        });
    }
    Ok(actions)
}

fn map_play(request: &PlaybackRequest) -> Result<Vec<MpvAction>, &'static str> {
    let mut actions = Vec::new();

    // A resume position is mpv's `start` option, which is applied when the *next* file loads.
    // Seeking after `loadfile` would race the demuxer, and seeking before it is a command error.
    if request.start_position_ticks > 0 {
        actions.push(MpvAction::SetProperty {
            name: "start",
            value: PropertyValue::Double(ticks_to_seconds(request.start_position_ticks)),
        });
    }

    let uri = match &request.source {
        PlaybackSource::Remote { url, headers, .. } => {
            for (name, value) in headers {
                header_is_safe(name, value)?;
            }
            if !headers.is_empty() {
                let joined = headers
                    .iter()
                    .map(|(name, value)| format!("{name}: {value}"))
                    .collect::<Vec<_>>()
                    .join(",");
                actions.push(MpvAction::SetStringProperty {
                    name: "http-header-fields",
                    value: joined,
                });
            }
            url.as_str().to_owned()
        }
        PlaybackSource::Offline { path, .. } => path.to_string_lossy().into_owned(),
    };

    actions.push(MpvAction::LoadFile { uri, replace: true });
    actions.extend(map_tracks(&request.tracks)?);
    Ok(actions)
}

/// Translates one contract command into the mpv actions that implement it.
pub fn map_command(command: &PlaybackCommand) -> MappedCommand {
    match command {
        PlaybackCommand::Play(request) => match map_play(request) {
            Ok(actions) => MappedCommand::actions(actions),
            Err(reason) => MappedCommand::rejected(reason),
        },
        PlaybackCommand::Pause => MappedCommand::single(MpvAction::SetProperty {
            name: "pause",
            value: PropertyValue::Flag(true),
        }),
        PlaybackCommand::Resume => MappedCommand::single(MpvAction::SetProperty {
            name: "pause",
            value: PropertyValue::Flag(false),
        }),
        PlaybackCommand::SeekTo(ticks) => {
            if *ticks < 0 {
                return MappedCommand::rejected(rejections::NEGATIVE_SEEK);
            }
            // `absolute+exact` lands on the requested tick instead of the preceding keyframe.
            // It costs a decode from the keyframe before the target; recorded as a tradeoff, not a
            // measurement (no seek latency has been measured, see ADR-0003).
            MappedCommand::single(MpvAction::Command {
                name: "seek",
                args: vec![
                    seconds_arg(ticks_to_seconds(*ticks)),
                    "absolute+exact".to_owned(),
                ],
            })
        }
        PlaybackCommand::SetVolume(level) => {
            if !level.is_finite() {
                return MappedCommand::rejected(rejections::NON_FINITE_VOLUME);
            }
            // The contract is 0.0..=1.0; mpv's `volume` property is 0..=100.
            let clamped = f64::from(level.clamp(0.0, 1.0));
            let percent = clamped * MPV_VOLUME_MAX;
            MappedCommand::single(MpvAction::SetProperty {
                name: "volume",
                value: PropertyValue::Double(percent),
            })
        }
        PlaybackCommand::SetMuted(muted) => MappedCommand::single(MpvAction::SetProperty {
            name: "mute",
            value: PropertyValue::Flag(*muted),
        }),
        PlaybackCommand::SelectTracks(tracks) => match map_tracks(tracks) {
            Ok(actions) => MappedCommand::actions(actions),
            Err(reason) => MappedCommand::rejected(reason),
        },
        PlaybackCommand::SetPlaybackRate(rate) => {
            let rate = f64::from(*rate);
            if !rate.is_finite() || !(RATE_MIN..=RATE_MAX).contains(&rate) {
                return MappedCommand::rejected(rejections::RATE_OUT_OF_RANGE);
            }
            MappedCommand::single(MpvAction::SetProperty {
                name: "speed",
                value: PropertyValue::Double(rate),
            })
        }
        PlaybackCommand::SetFullscreen(_) => {
            MappedCommand::rejected(rejections::FULLSCREEN_IS_APP_OWNED)
        }
        PlaybackCommand::Stop => MappedCommand::single(MpvAction::Command {
            name: "stop",
            args: Vec::new(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustflix_domain::{ItemId, PlaybackMode};
    use url::Url;

    fn request(source: PlaybackSource, start: Ticks) -> PlaybackRequest {
        PlaybackRequest {
            item_id: ItemId::new("item"),
            title: "Generated fixture".into(),
            source,
            mode: PlaybackMode::DirectPlay,
            start_position_ticks: start,
            duration_ticks: Some(6 * TICKS_PER_SECOND),
            tracks: TrackSelection::default(),
        }
    }

    fn remote(headers: Vec<(&str, &str)>) -> PlaybackSource {
        PlaybackSource::Remote {
            item_id: ItemId::new("item"),
            media_source_id: "src".into(),
            url: Url::parse("https://media.local/Videos/a/stream?static=true&api_key=SECRET")
                .unwrap(),
            headers: headers
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect(),
        }
    }

    fn offline(path: &str) -> PlaybackSource {
        PlaybackSource::Offline {
            item_id: ItemId::new("item"),
            path: path.into(),
        }
    }

    #[test]
    fn play_loads_the_offline_path_without_a_start_option_at_zero() {
        let mapped = map_command(&PlaybackCommand::Play(Box::new(request(
            offline("/tmp/h264_aac.mp4"),
            0,
        ))));
        assert_eq!(mapped.rejected, None);
        assert_eq!(
            mapped.actions,
            vec![MpvAction::LoadFile {
                uri: "/tmp/h264_aac.mp4".to_owned(),
                replace: true
            }]
        );
    }

    #[test]
    fn play_sets_start_before_loading_and_sends_headers_before_the_file() {
        let mapped = map_command(&PlaybackCommand::Play(Box::new(request(
            remote(vec![("Authorization", "Bearer token")]),
            3 * TICKS_PER_SECOND,
        ))));
        assert_eq!(mapped.rejected, None);
        assert_eq!(mapped.actions.len(), 3, "{:?}", mapped.actions);
        // `start` must be set before the file loads, or mpv ignores it.
        assert_eq!(
            mapped.actions[0],
            MpvAction::SetProperty {
                name: "start",
                value: PropertyValue::Double(3.0)
            }
        );
        // Headers must be in place before the load, or the first HTTP request is unauthenticated.
        assert_eq!(
            mapped.actions[1],
            MpvAction::SetStringProperty {
                name: "http-header-fields",
                value: "Authorization: Bearer token".to_owned()
            }
        );
        match &mapped.actions[2] {
            MpvAction::LoadFile { replace, .. } => assert!(replace),
            other => panic!("expected a load, got {other:?}"),
        }
    }

    #[test]
    fn no_headers_means_no_header_property() {
        let mapped = map_command(&PlaybackCommand::Play(Box::new(request(remote(vec![]), 0))));
        assert!(mapped
            .actions
            .iter()
            .all(|action| !matches!(action, MpvAction::SetStringProperty { .. })));
    }

    #[test]
    fn header_injection_and_ambiguous_values_are_refused() {
        for headers in [
            vec![("Authorization", "Bearer x\r\nX-Evil: 1")],
            vec![("Bad\r\nName", "x")],
            vec![("Cookie", "a=1,b=2")],
        ] {
            let mapped = map_command(&PlaybackCommand::Play(Box::new(request(
                remote(headers),
                0,
            ))));
            assert!(mapped.actions.is_empty(), "nothing may be sent");
            assert!(mapped.rejected.is_some());
        }
    }

    #[test]
    fn pause_and_resume_use_the_pause_flag() {
        assert_eq!(
            map_command(&PlaybackCommand::Pause).actions,
            vec![MpvAction::SetProperty {
                name: "pause",
                value: PropertyValue::Flag(true)
            }]
        );
        assert_eq!(
            map_command(&PlaybackCommand::Resume).actions,
            vec![MpvAction::SetProperty {
                name: "pause",
                value: PropertyValue::Flag(false)
            }]
        );
    }

    #[test]
    fn seek_uses_absolute_exact_seconds_and_refuses_negative_targets() {
        let mapped = map_command(&PlaybackCommand::SeekTo(90 * TICKS_PER_SECOND + 5_000_000));
        assert_eq!(
            mapped.actions,
            vec![MpvAction::Command {
                name: "seek",
                args: vec!["90.500".to_owned(), "absolute+exact".to_owned()]
            }]
        );
        let negative = map_command(&PlaybackCommand::SeekTo(-1));
        assert_eq!(negative.rejected, Some(rejections::NEGATIVE_SEEK));
        assert!(negative.actions.is_empty());
    }

    #[test]
    fn volume_maps_the_unit_interval_onto_mpvs_percentage() {
        assert_eq!(
            map_command(&PlaybackCommand::SetVolume(0.5)).actions,
            vec![MpvAction::SetProperty {
                name: "volume",
                value: PropertyValue::Double(50.0)
            }]
        );
        // Out-of-range levels are clamped, not rejected: the controller already clamps, and a
        // rounding artefact must not turn into an error.
        assert_eq!(
            map_command(&PlaybackCommand::SetVolume(2.0)).actions,
            vec![MpvAction::SetProperty {
                name: "volume",
                value: PropertyValue::Double(100.0)
            }]
        );
        assert_eq!(
            map_command(&PlaybackCommand::SetVolume(f32::NAN)).rejected,
            Some(rejections::NON_FINITE_VOLUME)
        );
    }

    #[test]
    fn mute_and_rate_map_to_their_mpv_properties() {
        assert_eq!(
            map_command(&PlaybackCommand::SetMuted(true)).actions,
            vec![MpvAction::SetProperty {
                name: "mute",
                value: PropertyValue::Flag(true)
            }]
        );
        assert_eq!(
            map_command(&PlaybackCommand::SetPlaybackRate(1.5)).actions,
            vec![MpvAction::SetProperty {
                name: "speed",
                value: PropertyValue::Double(1.5)
            }]
        );
        assert_eq!(
            map_command(&PlaybackCommand::SetPlaybackRate(8.0)).rejected,
            Some(rejections::RATE_OUT_OF_RANGE)
        );
    }

    #[test]
    fn track_selection_maps_to_aid_and_sid_and_never_disables_a_track() {
        let mapped = map_command(&PlaybackCommand::SelectTracks(TrackSelection {
            audio_index: Some(3),
            subtitle_index: Some(7),
        }));
        assert_eq!(
            mapped.actions,
            vec![
                MpvAction::SetProperty {
                    name: "aid",
                    value: PropertyValue::Int(3)
                },
                MpvAction::SetProperty {
                    name: "sid",
                    value: PropertyValue::Int(7)
                },
            ]
        );
        // `None` is "engine default": no property is written at all.
        let untouched = map_command(&PlaybackCommand::SelectTracks(TrackSelection::default()));
        assert!(untouched.actions.is_empty());
        assert_eq!(untouched.rejected, None);
        // A negative index in mpv means "no track", so it must not be forwarded.
        let negative = map_command(&PlaybackCommand::SelectTracks(TrackSelection {
            audio_index: Some(-1),
            subtitle_index: None,
        }));
        assert_eq!(negative.rejected, Some(rejections::NEGATIVE_TRACK_INDEX));
    }

    #[test]
    fn fullscreen_is_refused_because_the_window_owns_it() {
        let mapped = map_command(&PlaybackCommand::SetFullscreen(true));
        assert_eq!(mapped.rejected, Some(rejections::FULLSCREEN_IS_APP_OWNED));
    }

    #[test]
    fn stop_maps_to_the_stop_command() {
        assert_eq!(
            map_command(&PlaybackCommand::Stop).actions,
            vec![MpvAction::Command {
                name: "stop",
                args: Vec::new()
            }]
        );
    }

    #[test]
    fn ticks_and_seconds_round_trip_and_clamp() {
        assert_eq!(ticks_to_seconds(90 * TICKS_PER_SECOND), 90.0);
        assert_eq!(seconds_to_ticks(90.5), 905_000_000);
        assert_eq!(seconds_to_ticks(-1.0), 0);
        assert_eq!(seconds_to_ticks(f64::NAN), 0);
        assert_eq!(seconds_to_ticks(f64::INFINITY), 0);
        assert_eq!(seconds_to_ticks(1e300), Ticks::MAX);
        assert_eq!(ticks_to_seconds(-5), 0.0);
    }

    #[test]
    fn uri_redaction_removes_query_fragment_and_userinfo() {
        assert_eq!(
            redact_uri("https://media.local/Videos/a/stream?static=true&api_key=SECRET"),
            "https://media.local/Videos/a/stream?<redacted>"
        );
        assert_eq!(
            redact_uri("https://user:pass@media.local:8096/x"),
            "https://***@media.local:8096/x"
        );
        assert_eq!(
            redact_uri("https://media.local/x#frag"),
            "https://media.local/x#<redacted>"
        );
        assert_eq!(
            redact_uri("/Users/eric/.media/a.mkv"),
            "/Users/eric/.media/a.mkv"
        );
        assert_eq!(
            redact_uri("http://h:1/V/a.m3u8?ApiKey=x"),
            "http://h:1/V/a.m3u8?<redacted>"
        );
    }

    #[test]
    fn debug_output_never_carries_a_token_or_a_query() {
        let mapped = map_command(&PlaybackCommand::Play(Box::new(request(
            remote(vec![("Authorization", "Bearer SECRET")]),
            0,
        ))));
        let rendered = format!("{mapped:?}");
        assert!(!rendered.contains("SECRET"), "{rendered}");
        assert!(!rendered.contains("api_key"), "{rendered}");
        assert!(rendered.contains("redacted"));
        // The scheme and host survive, so the log line is still useful.
        assert!(rendered.contains("media.local"));
    }
}
