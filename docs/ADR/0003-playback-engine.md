# ADR-0003: Playback engine selection

Status: **proposed** — depends on the time-boxed spike (`docs/AGENT_TASKS.md` T4)

## Context

Playback must support direct play, direct stream and transcoding, with track/subtitle
selection, seeking, hardware decode and low memory, inside a Rust-first app whose UI renders via
wgpu (`dioxus-native`). Pure-Rust demuxing/decoding stacks do not cover the codec matrix that a
Jellyfin library contains.

## Options

1. **libmpv via `libmpv2`/`mpv-client` bindings**, rendering into an external window or into a
   GPU texture shared with the UI. Broad codec/container coverage, hw decode, subtitle and track
   switching, small memory. Cost: native library dependency, unsafe FFI, platform packaging.
2. **GStreamer Rust bindings** — pure-ish Rust API over a native framework, excellent pipeline
   control and per-platform backends. Cost: heavy runtime dependency, plugin discovery issues on
   Windows/macOS, high memory on low-end machines.
3. **Platform engines** (AVFoundation/AVPlayer, Android Media3/ExoPlayer) behind a small bridge.
   Best mobile support; not shared Rust, requires per-platform bridges.
4. **Pure-Rust decode path** (symphonia + custom video decode). Rejected for MVP: no viable
   hardware-accelerated video decoder for the required codec matrix.

## Decision (provisional)

Desktop: libmpv behind `PlaybackEngine`, embedded via a native child surface owned by the app
window; mobile: platform engines behind the same trait. Final selection is gated on the spike
measuring (a) integration with the wgpu surface, (b) hw decode, (c) memory at 1080p/4K,
(d) subtitle/track switching, (e) packaging cost.

`PlaybackEngine` is defined in `playback-core` as an async command sink + event source so the
engine choice does not leak into the UI or the controller.

## Consequences / unverified

- Native dependency handling is documented per platform in `PLATFORM_SUPPORT.md`.
- Nothing in this ADR is `verified` until a real file plays and the measurement table is
  appended here by the spike owner.
