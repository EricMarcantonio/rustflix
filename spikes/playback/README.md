# Playback spike (T4) — probe crates and the unrun measurement plan

Owned by task T4 (`docs/AGENT_TASKS.md`). Companion to `docs/ADR/0003-playback-engine.md`.

**These crates are not workspace members.** The root `Cargo.toml` lists `members` explicitly and
does not include `spikes/**`; each probe also carries an empty `[workspace]` table so cargo does not
try to attach it to the RustFlix workspace. If the coordinator ever wants them in the workspace,
that is a root-`Cargo.toml` change and therefore coordinator-only.

## What is here

| Path | Purpose | State |
|---|---|---|
| `HOST_PROBE.md` | Raw, verbatim output of every host command run on 2026-11-28 | measured |
| `mpv-probe/` | Minimal `libmpv2` 7.0.1 binary: create an mpv handle, read `mpv-version` | **builds only up to the link step** — fails `ld: library 'mpv' not found` |
| `gst-probe/` | Minimal `gstreamer` 0.25 binary: `gstreamer::init()` + `version_string()` | **fails in `glib-sys` build script** — no `pkg-config`, no GLib/GStreamer dev install |

Both probes exist to turn "we assume this is hard to package" into a recorded compiler error.
Neither can play a file: this host has no libmpv, no GStreamer, no media file, no server and no
display.

## Building a probe standalone

```sh
# libmpv probe (needs a system libmpv first: `brew install mpv`, or build mpv with -Dlibmpv=true)
cd spikes/playback/mpv-probe
cargo run            # prints PROBE: libmpv initialised, mpv-version = ...

# GStreamer probe (needs a system GStreamer + pkg-config first; see the gstreamer-rs README,
# which recommends the official .pkg installers over Homebrew)
cd spikes/playback/gst-probe
cargo run            # prints PROBE: gstreamer initialised, version = ...
```

Do **not** run `cargo build` on these from the repository root; that would fail, because they are
deliberately outside the workspace.

## The measurement plan that was NOT run

Every row below requires a system media stack that this host does not have, a media file that does
not exist here, and (for most rows) a GUI session. They are listed so the follow-up run is
mechanical, not so they can be claimed now.

1. **Surface integration.** With mpv installed, embed into the `winit` window from
   `blitz-shell` (`View::window`, `anyrender::WindowRenderer::resume` takes an
   `Arc<dyn WindowHandle>`): pass `raw_window_handle()` as mpv `wid` and confirm video appears,
   scales with the window and survives resize/minimise.
2. **hw decode actually engaged.** `mpv --hwdec=videotoolbox --vo=...` and read
   `video-params/*` + `hwdec-current` / `hwdec-active` properties; a green "hwdec=yes" in the log
   is not enough — record `hwdec-current` on a 1080p H.264 and a 4K HEVC file.
3. **Codec matrix.** Direct-play a library-shaped sample set: H.264, HEVC 8/10-bit, AV1, VP9, MPEG-2,
   VC-1 in MKV, MP4, TS and WebM, plus AAC/AC3/E-AC3/TrueHD/DTS-HD audio.
4. **Subtitle and track switching.** External SRT/ASS, embedded ASS with styling, forced subs;
   audio track switch without a full restart.
5. **Seek latency.** Measure time from `PlaybackCommand::SeekTo` to `Position` reflecting the new
   position: 10 seeks forward/backward on a local file and on a remote direct-play URL; report
   p50/p95.
6. **Memory.** RSS/`vmmap` at steady state for 1080p and 4K with hw decode on, and the delta
   contributed by the engine above the Dioxus/wgpu baseline.
7. **Packaging.** What a macOS `.app` must ship (libmpv + FFmpeg dylibs, code signing, hardened
   runtime entitlements), and the Windows/Linux equivalents.
8. **macOS presentation path.** Resolve the documentation conflict recorded in ADR-0003
   (`--wid` NSView vs render-API-only), and confirm whether the mpv overlay view survives
   Dioxus/wgpu redraws, z-order changes and multi-window.

Record each result in the ADR's evidence section **with the command that produced it**. Until then
the ADR stays `proposed`.
