//! Desktop playback engine adapters for RustFlix.
//!
//! This crate is the only place allowed to touch a media engine. It sits behind the frozen
//! contract in `rustflix-domain` and the actor boundary in `rustflix-playback-core`, so nothing
//! above it — not `app-core`, not the UI — links a media library directly.
//!
//! # Engines
//!
//! * [`NullEngine`] — always available, reports no capabilities, refuses `Play` with a recoverable
//!   failure. Used by tests and on platforms with no engine.
//! * [`MpvEngine`] — libmpv, behind the non-default `libmpv` cargo feature. Requires a system
//!   libmpv (`brew install mpv` on macOS).
//!
//! # Licensing
//!
//! libmpv built with mpv's defaults is **GPLv2+**, and RustFlix ships MIT. That is why the engine
//! is behind a feature that is off by default, and why neither this crate nor any document may
//! describe playback as supported until
//! `docs/production/DECISIONS/0012-playback-licensing.md` is decided. With the feature off, no
//! GPL code is compiled or linked: `cargo tree` shows no `libmpv2` at all.
//!
//! # What is not implemented
//!
//! Stated here so it is not discovered later:
//!
//! * track **enumeration** — `PlaybackEvent::TracksAvailable` is never emitted. Track *selection*
//!   is implemented (`aid`/`sid`), but the engine does not yet parse mpv's `track-list` to tell the
//!   UI which tracks exist;
//! * hardware-decode verification — `--hwdec` is forwarded, `hwdec-current` is not observed, so the
//!   `hardware_decode` capability is a declaration;
//! * subtitles — external SRT/ASS files can be attached once we add the command surface; the
//!   generated `.srt`/`.ass` fixtures exist but nothing loads them yet;
//! * presenting frames into the Dioxus/wgpu window — this adapter embeds mpv's own window via
//!   `wid` or renders to a null output; the macOS presentation question in ADR-0003 §4.2 is still
//!   open;
//! * playback of a real file by the application — `app-core` does not reference this crate yet.

#![forbid(unsafe_code)]

pub mod capabilities;
pub mod events;
pub mod mapping;
pub mod null_engine;

#[cfg(feature = "libmpv")]
mod mpv_engine;

pub use capabilities::{
    declared_capabilities, demuxer_for_container, narrow_containers, null_capabilities,
    probe_capabilities, CapabilityReport, ContainerProbe, EngineKind,
};
pub use null_engine::{NullEngine, UNAVAILABLE_MESSAGE};

#[cfg(feature = "libmpv")]
pub use mpv_engine::{MpvEngine, MpvOptions};
