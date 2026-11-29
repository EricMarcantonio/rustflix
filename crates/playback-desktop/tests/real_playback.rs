//! Real playback against the generated fixtures (feature `libmpv` only).
//!
//! The fixtures are gitignored binaries produced by `scripts/media/make-media.sh`, so these tests
//! **skip** rather than fail when `.media/` is missing: a checkout that has not generated media
//! must still get a green run. Set `RUSTFLIX_MEDIA_DIR` to point at another fixture directory.
//!
//! Everything runs headless (`vo=null`, `ao=null`): decoding is real, presentation and audio
//! output are not exercised. What is observable here is the contract trace — the engine reaches
//! `Playing`, reports advancing positions, accepts a seek, and reports `Ended` at the end of the
//! file. Frame decode and RSS are recorded separately with the `mpv` CLI; see ADR-0003.
//!
//! Run with output:
//!
//! ```text
//! CARGO_TARGET_DIR=... cargo test --features libmpv -- --nocapture
//! ```

#![cfg(feature = "libmpv")]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use rustflix_domain::time::TICKS_PER_SECOND;
use rustflix_domain::{
    ItemId, PlaybackCommand, PlaybackEvent, PlaybackMode, PlaybackRequest, PlaybackSource,
    PlaybackState, TrackSelection,
};
use rustflix_playback_core::EngineHandle;
use rustflix_playback_desktop::{MpvEngine, MpvOptions};

/// Hard ceiling for one fixture. The fixtures are 6 s; this is the "something is wedged" limit,
/// not an expected duration.
const PLAYBACK_TIMEOUT: Duration = Duration::from_secs(40);

fn media_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("RUSTFLIX_MEDIA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.media"));
    if dir.is_dir() {
        Some(dir)
    } else {
        eprintln!(
            "skipped: no fixture directory at {} — run scripts/media/make-media.sh first",
            dir.display()
        );
        None
    }
}

fn fixture(name: &str) -> Option<PathBuf> {
    let path = media_dir()?.join(name);
    if path.is_file() {
        Some(path)
    } else {
        eprintln!(
            "skipped: {} is missing — run scripts/media/make-media.sh",
            path.display()
        );
        None
    }
}

fn request(path: PathBuf, duration_ticks: Option<i64>) -> PlaybackRequest {
    PlaybackRequest {
        item_id: ItemId::new("fixture"),
        title: "Generated fixture".into(),
        source: PlaybackSource::Offline {
            item_id: ItemId::new("fixture"),
            path,
        },
        mode: PlaybackMode::DirectPlay,
        start_position_ticks: 0,
        duration_ticks,
        tracks: TrackSelection::default(),
    }
}

/// What the contract side of one playback run actually saw.
#[derive(Default)]
struct Trace {
    events: usize,
    reached_playing: bool,
    ended: bool,
    failure: Option<String>,
    positions: Vec<i64>,
}

impl Trace {
    fn record(&mut self, event: &PlaybackEvent) {
        self.events += 1;
        match event {
            PlaybackEvent::StateChanged(PlaybackState::Playing) => self.reached_playing = true,
            PlaybackEvent::Position { position_ticks, .. } => self.positions.push(*position_ticks),
            PlaybackEvent::Ended => self.ended = true,
            PlaybackEvent::Failed(failure) => self.failure = Some(failure.message.clone()),
            _ => {}
        }
    }

    fn max_position(&self) -> i64 {
        self.positions.iter().copied().max().unwrap_or(0)
    }

    /// Seconds for a tick count, rounded to milliseconds, for the evidence table.
    fn seconds(ticks: i64) -> f64 {
        (ticks as f64 / TICKS_PER_SECOND as f64 * 1000.0).round() / 1000.0
    }
}

/// Drives the engine until `Ended`, a failure, or the deadline; `on_event` may inject one command.
async fn play_through(
    handle: &mut EngineHandle,
    mut on_event: impl FnMut(&PlaybackEvent) -> Option<PlaybackCommand>,
) -> Trace {
    let deadline = Instant::now() + PLAYBACK_TIMEOUT;
    let mut trace = Trace::default();
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let next = tokio::time::timeout(remaining, handle.events.recv()).await;
        let Ok(Some(event)) = next else {
            eprintln!("engine event stream ended or timed out after {remaining:?}");
            break;
        };
        trace.record(&event);
        if let Some(command) = on_event(&event) {
            if handle.commands.send(command).await.is_err() {
                eprintln!("engine command channel closed");
                break;
            }
        }
        if trace.ended || trace.failure.is_some() {
            break;
        }
    }
    trace
}

/// Sends the play command for one fixture. The engine is idle until this happens: starting it
/// only creates the mpv handle.
async fn send_play(handle: &EngineHandle, path: PathBuf) {
    let request = request(path, Some(6 * TICKS_PER_SECOND));
    handle
        .commands
        .send(PlaybackCommand::Play(Box::new(request)))
        .await
        .expect("the engine command channel must be open");
}

fn start_headless() -> (rustflix_playback_desktop::CapabilityReport, EngineHandle) {
    MpvEngine::start(MpvOptions::headless()).expect("libmpv must start when the feature is enabled")
}

fn report_line(report: &rustflix_playback_desktop::CapabilityReport) {
    println!(
        "engine={} version={} containers={} probe={:?} seek={} hwdec_declared={}",
        report.engine.as_str(),
        report.engine_version.as_deref().unwrap_or("unknown"),
        report.capabilities.containers.len(),
        report.containers,
        report.capabilities.seek,
        report.capabilities.hardware_decode,
    );
}

#[tokio::test]
async fn headless_playback_of_the_generated_mp4_records_what_can_be_observed() {
    let Some(path) = fixture("h264_aac.mp4") else {
        return;
    };
    let (report, mut handle) = start_headless();
    report_line(&report);
    send_play(&handle, path).await;
    assert!(
        report.containers.is_confirmed(),
        "a live handle should answer the container probe, got {:?}",
        report.containers
    );
    assert!(
        report.capabilities.supports_container("mp4"),
        "mp4 must survive the probe: {:?}",
        report.capabilities.containers
    );
    // A probe may only remove support: the confirmed set is a subset of the declaration.
    for container in &report.capabilities.containers {
        assert!(
            rustflix_playback_desktop::declared_capabilities()
                .containers
                .contains(container),
            "{container} was invented by the probe"
        );
    }

    let mut seek_sent_at: Option<f64> = None;
    let trace = play_through(&mut handle, |event| {
        if seek_sent_at.is_none() {
            if let PlaybackEvent::Position { position_ticks, .. } = event {
                // Seek only once playback has actually advanced, so the seek has a real origin.
                if *position_ticks >= TICKS_PER_SECOND {
                    seek_sent_at = Some(Trace::seconds(*position_ticks));
                    return Some(PlaybackCommand::SeekTo(3 * TICKS_PER_SECOND));
                }
            }
        }
        None
    })
    .await;

    // First position sample at or after the 3 s seek target: how far the seek overshot.
    let seek_settled = trace
        .positions
        .iter()
        .copied()
        .find(|position| *position >= 25 * TICKS_PER_SECOND / 10)
        .map(Trace::seconds);
    println!(
        "trace: events={} playing={} ended={} failure={:?} positions={} first={}s max={}s seek_from={:?}s seek_settled={:?}s",
        trace.events,
        trace.reached_playing,
        trace.ended,
        trace.failure,
        trace.positions.len(),
        Trace::seconds(trace.positions.first().copied().unwrap_or(0)),
        Trace::seconds(trace.max_position()),
        seek_sent_at,
        seek_settled,
    );

    assert_eq!(trace.failure, None, "playback must not fail");
    assert!(trace.reached_playing, "the engine must report `Playing`");
    assert!(trace.ended, "the engine must report `Ended` at EOF");
    assert!(
        trace.positions.len() >= 5,
        "expected repeated position samples, got {}",
        trace.positions.len()
    );
    assert!(
        trace.max_position() > 5 * TICKS_PER_SECOND,
        "playback must advance past 5 s, reached {} s",
        Trace::seconds(trace.max_position())
    );
    // The seek was issued from < 1.5 s and must be visible as a jump towards 3 s.
    assert!(
        trace
            .positions
            .iter()
            .any(|position| *position >= 25 * TICKS_PER_SECOND / 10
                && *position <= 4 * TICKS_PER_SECOND),
        "the seek to 3 s must show up in the position samples"
    );
}

#[tokio::test]
async fn the_two_audio_fixture_switches_track_without_a_restart() {
    let Some(path) = fixture("two_audio.mp4") else {
        return;
    };
    let (_report, mut handle) = start_headless();
    send_play(&handle, path).await;
    let mut switch_sent = false;
    let trace = play_through(&mut handle, |event| {
        if switch_sent {
            return None;
        }
        if let PlaybackEvent::Position { position_ticks, .. } = event {
            if *position_ticks >= TICKS_PER_SECOND {
                switch_sent = true;
                // mpv track ids are 1-based and include the video track, so 2 is the first audio
                // track of a one-video/two-audio file.
                return Some(PlaybackCommand::SelectTracks(TrackSelection {
                    audio_index: Some(2),
                    subtitle_index: None,
                }));
            }
        }
        None
    })
    .await;

    println!(
        "track switch: sent={switch_sent} events={} ended={} failure={:?} max={}s",
        trace.events,
        trace.ended,
        trace.failure,
        Trace::seconds(trace.max_position())
    );
    assert!(switch_sent, "the track switch must have been sent");
    assert_eq!(
        trace.failure, None,
        "switching audio tracks must not fail or restart"
    );
    assert!(
        trace.ended,
        "playback must continue to the end after the switch"
    );
}

#[tokio::test]
async fn every_generated_fixture_plays_through_the_adapter() {
    // One row per fixture: the container/codec combination each one covers, and whether libmpv
    // played it to EOF. The MPEG-TS entry matters most: that fixture is "awkward" for a limited
    // engine, so it must play here and be refused there (see `tests/capability_filtering.rs`).
    const FIXTURES: &[&str] = &[
        "h264_aac.mp4",
        "hevc_aac.mkv",
        "vp9_opus.webm",
        "awkward.mpegts",
    ];
    for name in FIXTURES {
        let Some(path) = fixture(name) else {
            return;
        };
        let (report, mut handle) = start_headless();
        send_play(&handle, path).await;
        let trace = play_through(&mut handle, |_| None).await;
        println!(
            "fixture={name} engine={} containers={} probe={:?} ended={} failure={:?} max={}s events={}",
            report.engine.as_str(),
            report.capabilities.containers.len(),
            report.containers,
            trace.ended,
            trace.failure,
            Trace::seconds(trace.max_position()),
            trace.events,
        );
        assert_eq!(trace.failure, None, "{name} must not fail");
        assert!(trace.ended, "{name} must play to the end");
        assert!(
            trace.max_position() > 5 * TICKS_PER_SECOND,
            "{name} must advance past 5 s, reached {} s",
            Trace::seconds(trace.max_position())
        );
    }
}
