//! libmpv adapter, compiled only with the `libmpv` cargo feature.
//!
//! # Shape
//!
//! `MpvEngine::new` creates an mpv handle, asks it what it has, and then hands the handle to a
//! **dedicated OS thread** that owns it for the rest of its life. The controller only ever sees a
//! [`EngineHandle`]: a bounded command channel in, a bounded event channel out. Nothing on the UI
//! thread calls into libmpv, and nothing here awaits.
//!
//! ```text
//! controller ──PlaybackCommand──▶ [bounded channel] ──▶ actor thread ──▶ libmpv
//! controller ◀──PlaybackEvent──── [bounded channel] ◀── actor thread ◀── mpv events
//! ```
//!
//! # Blocking rules
//!
//! * Commands are drained with `try_recv` and mpv is polled with
//!   [`EVENT_POLL_INTERVAL`]; the thread never sleeps longer than that, so a command takes at most
//!   one poll interval to be applied.
//! * Position events are dropped when the controller falls behind: losing one sample is better
//!   than stalling the decoder. Terminal events (`Failed`, `Ended`) are never dropped — they block
//!   until the controller takes them or is gone, because losing them would leave the state machine
//!   stuck in `Playing`.
//!
//! # Secrets
//!
//! The media URI and the request headers reach mpv, and nothing else. They are never formatted
//! into a log line or an error message: [`crate::mapping::MpvAction`]'s `Debug` redacts them, mpv's
//! own error text goes through [`redact_uri`], and the failure the user sees is a fixed sentence.

use libmpv2::events::{mpv_event_id, Event, PropertyData};
use libmpv2::{mpv_end_file_reason, EndFileReason, Format, Mpv};
use rustflix_domain::{EngineCapabilities, PlaybackCommand, PlaybackEvent, PlaybackFailure};
use rustflix_playback_core::{EngineHandle, PlaybackEngine, PlaybackError};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::capabilities::{
    declared_capabilities, narrow_containers, CapabilityReport, ContainerProbe, EngineKind,
};
use crate::events::{EndFile, EventMapper, MpvEventKind};
use crate::mapping::{map_command, redact_uri, MpvAction, PropertyValue};

/// How long the actor waits for an mpv event before checking the command channel again.
///
/// This is the worst-case latency for a command to be applied, and the reason the adapter can
/// claim it never blocks the UI. 20 ms is under one frame at 50 Hz.
pub const EVENT_POLL_INTERVAL: f64 = 0.02;

/// Name of the actor thread, so a stuck engine is identifiable in a sample or a crash report.
const ACTOR_THREAD: &str = "rustflix-libmpv";

/// Hardware-decode request forwarded to mpv's `hwdec` option.
///
/// `--hwdec` engagement is **not observed** by this adapter, so this is a request, not a promise;
/// see `docs/ADR/0003-playback-engine.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwDec {
    /// `hwdec=no`: software decode only.
    Off,
    /// `hwdec=auto`: let mpv pick, falling back to software.
    Auto,
    /// `hwdec=videotoolbox`: macOS VideoToolbox.
    VideoToolbox,
}

impl HwDec {
    fn as_mpv(self) -> &'static str {
        match self {
            Self::Off => "no",
            Self::Auto => "auto",
            Self::VideoToolbox => "videotoolbox",
        }
    }
}

/// How the host wants the engine configured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MpvOptions {
    /// Value for mpv's `vo`. `None` keeps mpv's default. `Some("null")` decodes and discards,
    /// which is how a headless playback check runs.
    pub vo: Option<String>,
    /// Value for mpv's `ao`. `None` keeps mpv's default. `Some("null")` sends audio nowhere,
    /// which is how a headless check runs without touching an audio device.
    pub ao: Option<String>,
    pub hwdec: HwDec,
    /// Window id to embed mpv into (`wid`). `None` leaves mpv without a video window, which is
    /// what `vo=null` wants. The UI supplies an `NSView`/`HWND`/X11 window here once the
    /// presentation path in ADR-0003 §4.2 is decided.
    pub window_id: Option<i64>,
    /// Ask the live handle for its demuxer list and narrow the declared container set. On by
    /// default; a probe failure leaves the declared list in place.
    pub probe_containers: bool,
}

impl Default for MpvOptions {
    fn default() -> Self {
        Self {
            vo: None,
            ao: None,
            hwdec: HwDec::Auto,
            window_id: None,
            probe_containers: true,
        }
    }
}

impl MpvOptions {
    /// Options for a headless playback check: decode, discard video, discard audio, no display.
    pub fn headless() -> Self {
        Self {
            vo: Some("null".to_owned()),
            ao: Some("null".to_owned()),
            hwdec: HwDec::Off,
            window_id: None,
            probe_containers: true,
        }
    }
}

/// libmpv behind the `PlaybackEngine` trait.
///
/// The struct only exists between [`MpvEngine::new`] and the actor thread taking ownership of the
/// handle; it is public because it implements [`PlaybackEngine`], which is what proves this crate
/// satisfies the frozen boundary.
pub struct MpvEngine {
    capabilities: EngineCapabilities,
    mpv: Option<Mpv>,
}

impl MpvEngine {
    /// Creates the mpv handle, probes it, and starts the actor thread.
    ///
    /// Fails with [`PlaybackError::EngineUnavailable`] when libmpv cannot be initialised (no
    /// library, wrong client API version, no audio/video device requested by the options). The
    /// reason string holds the binding's error, which contains no path and no URL.
    // Deliberately not `Self`: creating the engine *is* handing over the running actor, and the
    // controller drives the `EngineHandle`, not the builder. `start` is the variant that also
    // returns the capability report.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(options: MpvOptions) -> Result<EngineHandle, PlaybackError> {
        Self::start(options).map(|(_report, handle)| handle)
    }

    /// Like [`MpvEngine::new`], but also returns what the probe found.
    ///
    /// The report is what a diagnostic screen and the evidence table in ADR-0003 need: engine
    /// version, whether the container probe actually ran, and the capability set the controller
    /// will be given. `EngineHandle` is frozen in `playback-core` and carries only the capability
    /// set, so this is the only way to see the rest.
    pub fn start(options: MpvOptions) -> Result<(CapabilityReport, EngineHandle), PlaybackError> {
        let (report, engine) = Self::prepare(options)?;
        let handle = Box::new(engine).into_handle();
        Ok((report, handle))
    }

    /// The capability set this handle reported, before the actor thread owns it.
    pub fn capabilities(&self) -> &EngineCapabilities {
        &self.capabilities
    }

    fn prepare(options: MpvOptions) -> Result<(CapabilityReport, Self), PlaybackError> {
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("terminal", false)?;
            init.set_option("audio-display", false)?;
            init.set_option("osc", false)?;
            init.set_option("input-default-bindings", false)?;
            // EOF ends the file instead of freezing on the last frame, so the controller gets
            // `EndFile(Eof)` and can advance the queue.
            init.set_option("keep-open", false)?;
            init.set_option("hwdec", options.hwdec.as_mpv())?;
            if let Some(vo) = &options.vo {
                init.set_option("vo", vo.as_str())?;
            }
            if let Some(ao) = &options.ao {
                init.set_option("ao", ao.as_str())?;
            }
            if let Some(wid) = options.window_id {
                init.set_option("wid", wid)?;
            }
            Ok(())
        })
        .map_err(|error| engine_unavailable("mpv initialisation failed", &error))?;

        let mut capabilities = declared_capabilities();
        let version = mpv
            .get_property::<String>("mpv-version")
            .map_err(|error| engine_unavailable("mpv version query failed", &error))?;
        info!(version = %version, "libmpv handle created");

        let (containers, probe) = if options.probe_containers {
            probe_containers(&mpv)
        } else {
            (capabilities.containers.clone(), ContainerProbe::NotRun)
        };
        if containers.is_empty() {
            // Nothing can direct-play with no containers; worth one log line rather than silent
            // transcoding everywhere.
            warn!("the libmpv handle reported no usable containers");
        }
        capabilities.containers = containers;
        debug!(
            probe = ?probe,
            containers = capabilities.containers.len(),
            "container capability probe finished"
        );

        observe(&mpv).map_err(|error| engine_unavailable("mpv event setup failed", &error))?;

        let report = CapabilityReport {
            engine: EngineKind::LibMpv,
            capabilities: capabilities.clone(),
            containers: probe,
            engine_version: Some(version),
        };
        Ok((
            report,
            Self {
                capabilities,
                mpv: Some(mpv),
            },
        ))
    }
}

impl PlaybackEngine for MpvEngine {
    fn capabilities(&self) -> EngineCapabilities {
        self.capabilities.clone()
    }

    fn into_handle(mut self: Box<Self>) -> EngineHandle {
        let mpv = self
            .mpv
            .take()
            .expect("MpvEngine::into_handle called twice; the handle is consumed once");
        let capabilities = self.capabilities.clone();
        let (handle, mut commands, events) = EngineHandle::channel_pair(capabilities);
        std::thread::Builder::new()
            .name(ACTOR_THREAD.to_owned())
            .spawn(move || run(mpv, &mut commands, &events))
            .expect("failed to spawn the libmpv actor thread");
        handle
    }
}

/// Maps a libmpv error into the contract's "engine unavailable" variant.
///
/// `libmpv2::Error`'s `Display` is its `Debug`, which prints a binding error or an
/// `mpv_error` code — never a path and never a URL.
fn engine_unavailable(context: &'static str, error: &libmpv2::Error) -> PlaybackError {
    PlaybackError::EngineUnavailable {
        reason: format!("{context}: {error}"),
    }
}

/// Asks the live handle which demuxers it has and narrows the declared container list.
///
/// Returns the declared list with [`ContainerProbe::Unavailable`] when the property cannot be
/// read: an unanswered probe must not remove support, and must not be reported as confirmed.
fn probe_containers(mpv: &Mpv) -> (Vec<String>, ContainerProbe) {
    let declared = declared_capabilities().containers;
    match mpv.get_property::<String>("demuxer-lavf-list") {
        Ok(list) => {
            let demuxers: Vec<String> = list
                .split(',')
                .map(|entry| entry.trim().to_owned())
                .filter(|entry| !entry.is_empty())
                .collect();
            if demuxers.is_empty() {
                warn!("demuxer-lavf-list was empty; keeping the declared container list");
                return (declared, ContainerProbe::Unavailable);
            }
            (narrow_containers(&demuxers), ContainerProbe::Confirmed)
        }
        Err(error) => {
            warn!(
                error = %error,
                "could not read demuxer-lavf-list; keeping the declared container list"
            );
            (declared, ContainerProbe::Unavailable)
        }
    }
}

/// Subscribes to the events and properties the contract needs.
fn observe(mpv: &Mpv) -> Result<(), libmpv2::Error> {
    for event in [
        mpv_event_id::FileLoaded,
        mpv_event_id::EndFile,
        mpv_event_id::PlaybackRestart,
        mpv_event_id::Shutdown,
    ] {
        mpv.enable_event(event)?;
    }
    // Property ids are arbitrary and only need to be unique within this handle.
    mpv.observe_property("time-pos", Format::Double, PropertyId::TIME_POS)?;
    mpv.observe_property("duration", Format::Double, PropertyId::DURATION)?;
    mpv.observe_property("pause", Format::Flag, PropertyId::PAUSE)?;
    Ok(())
}

/// Stable ids for the observed properties, kept in one place so the mapping cannot drift.
struct PropertyId;

impl PropertyId {
    const TIME_POS: u64 = 1;
    const DURATION: u64 = 2;
    const PAUSE: u64 = 3;
}

/// The actor: owns the mpv handle for its whole life.
fn run(
    mpv: Mpv,
    commands: &mut mpsc::Receiver<PlaybackCommand>,
    events: &mpsc::Sender<PlaybackEvent>,
) {
    let mut mapper = EventMapper::new();
    loop {
        if !drain_commands(&mpv, commands, events) {
            break;
        }
        if !pump_events(&mpv, events, &mut mapper) {
            break;
        }
    }
    info!("libmpv actor thread exiting");
}

/// Applies every queued command. Returns `false` when the controller is gone.
fn drain_commands(
    mpv: &Mpv,
    commands: &mut mpsc::Receiver<PlaybackCommand>,
    events: &mpsc::Sender<PlaybackEvent>,
) -> bool {
    loop {
        match commands.try_recv() {
            Ok(command) => {
                if !apply_command(mpv, &command, events) {
                    return false;
                }
            }
            Err(mpsc::error::TryRecvError::Empty) => return true,
            Err(mpsc::error::TryRecvError::Disconnected) => return false,
        }
    }
}

/// Applies one contract command. Returns `false` when the event receiver is gone.
fn apply_command(
    mpv: &Mpv,
    command: &PlaybackCommand,
    events: &mpsc::Sender<PlaybackEvent>,
) -> bool {
    let mapped = map_command(command);
    if let Some(reason) = mapped.rejected {
        warn!(reason, "the adapter refused a playback command");
        // Only a refused `Play` is fatal to the session. Refusing a later command (a seek while
        // idle, a fullscreen request the window owns) must not tear down playback.
        if matches!(command, PlaybackCommand::Play(_)) {
            return emit(
                events,
                PlaybackEvent::Failed(PlaybackFailure::recoverable(reason)),
            );
        }
        return true;
    }

    for action in mapped.actions {
        // `Debug` on `MpvAction` redacts the URI's query and the header values.
        debug!(action = ?action, "applying mpv action");
        if let Err(error) = execute(mpv, action) {
            warn!(error = %error, "mpv rejected an action");
            // A load failure means nothing will ever play: report it. Anything else is a
            // property that is not available in the current state, which mpv itself recovers
            // from at the next file.
            if matches!(command, PlaybackCommand::Play(_)) {
                return emit(
                    events,
                    PlaybackEvent::Failed(PlaybackFailure::recoverable(
                        crate::events::FAILURE_MESSAGE,
                    )),
                );
            }
        }
    }
    true
}

/// Executes one mpv action. The only place in the crate that calls into the C API.
fn execute(mpv: &Mpv, action: MpvAction) -> Result<(), libmpv2::Error> {
    match action {
        MpvAction::SetProperty { name, value } => match value {
            PropertyValue::Flag(flag) => mpv.set_property(name, flag),
            PropertyValue::Int(int) => mpv.set_property(name, int),
            PropertyValue::Double(double) => mpv.set_property(name, double),
        },
        MpvAction::SetStringProperty { name, value } => mpv.set_property(name, value),
        MpvAction::Command { name, args } => {
            let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
            mpv.command(name, &borrowed)
        }
        MpvAction::LoadFile { uri, replace } => {
            let mode = if replace { "replace" } else { "append" };
            mpv.command("loadfile", &[uri.as_str(), mode])
        }
    }
}

/// Drains the mpv event queue. Returns `false` when the actor must stop.
fn pump_events(mpv: &Mpv, events: &mpsc::Sender<PlaybackEvent>, mapper: &mut EventMapper) -> bool {
    // `wait_event` returns `None` only when the timeout elapses with an empty queue, which is the
    // signal to go back and check the command channel.
    let Some(result) = mpv.wait_event(EVENT_POLL_INTERVAL) else {
        return true;
    };

    let kind = match result {
        Ok(Event::Shutdown) => return false,
        Ok(event) => convert(event),
        Err(error) => {
            // libmpv reports a failed `EndFile` (demux error, decode error) as an error result
            // rather than as `EndFile`. The detail is logged redacted; the user gets fixed text.
            warn!(error = %redact_uri(&error.to_string()), "mpv event reported an error");
            MpvEventKind::EndFile(EndFile::Error(error.to_string()))
        }
    };

    match mapper.map(kind) {
        Some(event) => emit(events, event),
        None => true,
    }
}

/// Translates one borrowed libmpv event into the adapter's owned, testable form.
fn convert(event: Event<'_>) -> MpvEventKind {
    match event {
        Event::FileLoaded => MpvEventKind::FileLoaded,
        Event::PlaybackRestart => MpvEventKind::PlaybackRestart,
        Event::EndFile(reason) => MpvEventKind::EndFile(end_file(reason)),
        Event::PropertyChange { name, change, .. } => property(name, change),
        _ => MpvEventKind::Ignored,
    }
}

fn end_file(reason: EndFileReason) -> EndFile {
    if reason == mpv_end_file_reason::Eof {
        EndFile::Eof
    } else if reason == mpv_end_file_reason::Stop {
        EndFile::Stop
    } else if reason == mpv_end_file_reason::Quit {
        EndFile::Quit
    } else if reason == mpv_end_file_reason::Redirect {
        EndFile::Redirect
    } else {
        // MPV_END_FILE_REASON_ERROR, whose detail libmpv already surfaced as an error result.
        EndFile::Error("end-of-file reported an error".to_owned())
    }
}

fn property(name: &str, change: PropertyData<'_>) -> MpvEventKind {
    // The property set is closed: only the three observed names can arrive. A name outside it
    // means the observation table and this mapping have drifted, so it is dropped rather than
    // guessed at.
    let static_name = match name {
        "time-pos" => "time-pos",
        "duration" => "duration",
        "pause" => "pause",
        _ => return MpvEventKind::Ignored,
    };
    let value = match change {
        PropertyData::Double(double) => PropertyValue::Double(double),
        PropertyData::Flag(flag) => PropertyValue::Flag(flag),
        // `None` means the property is unavailable right now (before a file is loaded, or after
        // it ended). Not an error, and not something the controller can use.
        _ => return MpvEventKind::Ignored,
    };
    MpvEventKind::Property {
        name: static_name,
        value,
    }
}

/// Sends one event. Returns `false` when the controller is gone.
fn emit(events: &mpsc::Sender<PlaybackEvent>, event: PlaybackEvent) -> bool {
    let terminal = matches!(event, PlaybackEvent::Failed(_) | PlaybackEvent::Ended);
    if terminal {
        // Blocking is correct here and only here: a dropped terminal event would strand the
        // controller's state machine in `Playing`. The channel is bounded, so this cannot grow
        // memory without bound either.
        return events.blocking_send(event).is_ok();
    }
    match events.try_send(event) {
        Ok(()) => true,
        Err(mpsc::error::TrySendError::Full(_)) => {
            // Position samples are periodic; the controller falling behind must never stall the
            // decoder. The next sample supersedes this one.
            debug!("dropping a position event: the controller is behind");
            true
        }
        Err(mpsc::error::TrySendError::Closed(_)) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hwdec_spellings_match_the_mpv_options() {
        assert_eq!(HwDec::Off.as_mpv(), "no");
        assert_eq!(HwDec::Auto.as_mpv(), "auto");
        assert_eq!(HwDec::VideoToolbox.as_mpv(), "videotoolbox");
    }

    #[test]
    fn headless_options_never_open_a_window_or_an_audio_device() {
        let options = MpvOptions::headless();
        assert_eq!(options.vo.as_deref(), Some("null"));
        assert_eq!(options.ao.as_deref(), Some("null"));
        assert_eq!(options.window_id, None);
        assert_eq!(options.hwdec, HwDec::Off);
    }

    #[test]
    fn default_options_leave_output_to_mpv_and_probe_the_handle() {
        let options = MpvOptions::default();
        assert!(options.vo.is_none());
        assert!(options.ao.is_none());
        assert!(options.probe_containers);
        assert_eq!(options.hwdec, HwDec::Auto);
    }

    #[test]
    fn end_file_reasons_map_without_guessing() {
        assert_eq!(end_file(mpv_end_file_reason::Eof), EndFile::Eof);
        assert_eq!(end_file(mpv_end_file_reason::Stop), EndFile::Stop);
        assert_eq!(end_file(mpv_end_file_reason::Quit), EndFile::Quit);
        assert_eq!(end_file(mpv_end_file_reason::Redirect), EndFile::Redirect);
        assert!(matches!(
            end_file(mpv_end_file_reason::Error),
            EndFile::Error(_)
        ));
    }

    #[test]
    fn unobserved_properties_are_ignored_rather_than_guessed() {
        assert_eq!(
            property("track-list", PropertyData::Str("[]")),
            MpvEventKind::Ignored
        );
        assert_eq!(
            property("time-pos", PropertyData::None),
            MpvEventKind::Ignored
        );
        assert_eq!(
            property("pause", PropertyData::Flag(true)),
            MpvEventKind::Property {
                name: "pause",
                value: PropertyValue::Flag(true)
            }
        );
    }
}
