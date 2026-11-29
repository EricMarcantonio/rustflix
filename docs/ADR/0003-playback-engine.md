# ADR-0003: Playback engine selection

Status: **proposed** (engine-level playback only, never inside the app — see §3.1 and
*Validation status*; licensing open in ADR-0012)
Owner: T4 playback spike, branch `agent/playback-spike`
Last evidence update: 2026-11-29 (playback adapter, §3.1)
Supersedes: nothing. Related: ADR-0001 (Dioxus `native` renderer), `docs/PLAYBACK.md`,
`crates/domain/src/playback.rs` (playback contract).

## 1. Context

- Playback must support **direct play**, **direct stream** and **transcode** for a Jellyfin-shaped
  library, i.e. Matroska/MP4/TS/WebM containers and H.264/HEVC/AV1/VP9/MPEG-2/VC-1 video with
  AAC/AC3/E-AC3/TrueHD/DTS audio, plus embedded and external subtitles
  (`docs/PLAYBACK.md`).
- The UI is Dioxus 0.7 with the **`native` renderer** (ADR-0001): `dioxus-native` → `blitz-shell`
  (winit) → `anyrender` → vello/wgpu. On macOS, wgpu is **Metal**; OpenGL only exists there through
  the ANGLE translation layer (wgpu README, *Supported Platforms*). So the app's own GPU surface on
  macOS is Metal, full stop.
- The engine contract already exists in `crates/domain/src/playback.rs`: `PlaybackCommand`,
  `PlaybackEvent`, `PlaybackRequest`, `TrackSelection`, `EngineCapabilities`. Engines are
  command/event actors; the controller owns state and server session reporting
  (`docs/ARCHITECTURE.md` §3.4). **`PlaybackEngine` itself is not yet declared** in
  `crates/playback-core` — only the domain contract exists, so this ADR constrains the trait
  shape rather than amending it.
- Constraint: the UI crate may not do playback work directly, and no engine may be reachable from
  `domain`. Whatever is chosen must sit behind the trait in `playback-core`.
- Time-box: this spike is report-only and had **no media stack, media file, server or display** on
  the host (see §3). It therefore produces a decision with a documented risk, not a verified one —
  exactly as `docs/AGENT_TASKS.md` T4 requires.

## 2. Options

1. **libmpv via a Rust binding** (`libmpv2`, or the older `libmpv-sys`/`libmpv-rs` lineage).
   mpv is a full player: FFmpeg-based demux/decode, subtitle rendering (ASS/SSA), track switching,
   `--hwdec`, and a C client API with an embedding story on every desktop platform.
2. **GStreamer via `gstreamer-rs`.** Pipeline-level control, per-platform sinks, hardware decode via
   `vtdec`/`d3d11va`/`vaapi`, plugin-based codec coverage.
3. **Platform engines behind small bridges** — AVFoundation/`AVPlayer` on iOS, AndroidX Media3
   (ExoPlayer) on Android, and a desktop engine for desktop.
4. **Pure-Rust decode** (Symphonia + a video decoder). Rejected: Symphonia is a *pure Rust audio
   decoding and media demuxing* library (its README lists only audio codecs), and there is no
   maintained Rust hardware-accelerated video decoder covering the required codec matrix.

## 3. Measured evidence on this host (2026-11-28)

Full verbatim output: `spikes/playback/HOST_PROBE.md`. Summary of what was actually run:

| Check | Command | Result |
|---|---|---|
| libmpv runtime | `brew list --versions mpv`, `which mpv`, `ls /opt/homebrew/lib/libmpv*` | **absent** (no binary, no headers, no dylib) |
| GStreamer runtime | `brew list --versions gstreamer`, `gst-inspect-1.0 --version`, `ls /opt/homebrew/lib/libgstreamer*` | **absent** |
| GStreamer dev headers | `ls -d /opt/homebrew/include/gstreamer-1.0` | **absent** |
| `pkg-config` | `pkg-config --modversion mpv` | **absent** (`command not found`, exit 127) |
| FFmpeg (present) | `brew list --versions ffmpeg`, `ffmpeg -version` | `ffmpeg 9.0.2_1`, `libavcodec.63` headers + dylibs present |
| Toolchain | `rustc -vV`, `cargo --version` | `rustc 1.99.1`, `cargo 1.99.1`, host `aarch64-apple-darwin` |
| Registry reachable | `curl https://index.crates.io/config.json` | HTTP 200 |
| Media file present | `find . -name '*.mp4' -o -name '*.mkv' …` | **none** |
| Live server | `$RUSTFLIX_LIVE_SERVER` | **unset** |
| Display | `$DISPLAY` | **unset** |
| Probe A: `libmpv2` 7.0.1 build | `cd spikes/playback/mpv-probe && cargo build` | **fails at link**: `ld: library 'mpv' not found` (exit 101). Rust side compiles in seconds; graph = **3 packages**, 4.4 MB `target/` |
| Probe B: `gstreamer` 0.25.4 build | `cd spikes/playback/gst-probe && cargo build` | **fails in `glib-sys` build script**: `The pkg-config command could not be found.` (exit 101). Graph = **62 packages**, 30 MB `target/` |

What that buys the decision, and what it does not:

- **Measured:** packaging/CI cost asymmetry (3 vs 62 crates, link-vs-system-dev failure modes), the
  exact dependency that must be shipped, and the fact that `libmpv2-sys` needs no `bindgen` at build
  time (pre-generated bindings, `cargo:rustc-link-lib=mpv`).
- **Not measured — and not claimed:** anything about decode, hw acceleration, seeking, subtitles,
  memory, or presenting a frame into the app window. No frame was decoded on this host.

## 3.1 Measured on this host (2026-11-29): the playback adapter

Status stays **proposed**. This section adds *engine-level* evidence gathered by issue #6 (P3-B);
it does not settle the licensing question, which is
[ADR-0012](../production/DECISIONS/0012-playback-licensing.md)'s to answer, and it does not verify
presentation inside the app, which §4.2 leaves open.

Host: macOS arm64 (`aarch64-apple-darwin`), 16 GiB RAM, `rustc`/`cargo` 1.99.1,
`ffmpeg 9.0.2_1` (Homebrew). Engine: `mpv 0.42.0_1` installed with `brew install mpv`
(2026-11-28 22:11 EST), libmpv client API 2.2, binding `libmpv2` 7.0.1 / `libmpv2-sys` 4.0.1.
Adapter: `crates/playback-desktop` behind the non-default `libmpv` feature, not yet referenced by
the desktop app. Fixtures: `scripts/media/make-media.sh` (ffmpeg-generated, no third-party input).

### Measured

| # | Claim | Command / source |
|---|---|---|
| 1 | The binding builds **and links** on macOS arm64 once a library search path is supplied | `cargo test --features libmpv` in `crates/playback-desktop`; 3-package graph (`libmpv2`, `libmpv2-sys`, nothing else new). `libmpv2-sys` emits `cargo:rustc-link-lib=mpv` with **no** search path, so the crate's `build.rs` adds `/opt/homebrew/lib` plus an rpath; `LIBMPV_LIB_DIR` overrides it |
| 2 | A live handle answers the capability probe | `MpvEngine::start()` reported `mpv-version = "mpv v0.42.0"`, `probe=Confirmed`, 14 container spellings (declared list narrowed by `demuxer-lavf-list`) |
| 3 | A real file plays through the adapter, headless | `h264_aac.mp4`, `vo=null`/`ao=null`: reached `Playing`, 60 `Position` samples, max **5.867 s**, `Ended` at EOF, no failure event |
| 4 | Seek works and lands on the requested tick | `seek 3.000 absolute+exact` issued at 1.0 s; first sample at/after the target was exactly **3.000 s**; playback continued to EOF |
| 5 | Track switching does not restart playback | `two_audio.mp4`, `aid=2` mid-playback: playback continued, `Ended`, no failure and no second load |
| 6 | Every generated fixture plays in libmpv | `h264_aac.mp4` (H.264/AAC), `hevc_aac.mkv` (HEVC/AAC), `vp9_opus.webm` (VP9/Opus), `awkward.mpegts` (H.264/AAC in MPEG-TS) — all four reached `Ended`, max 5.867–5.888 s |
| 7 | Decoding really happened (library level, **mpv CLI, not the adapter**) | `mpv -v --vo=null --ao=null h264_aac.mp4` logged `Selected decoder: h264 - H.264 / AVC …`, `h264: Reinit context to 320x192, pix_fmt: yuv420p`, `VO: [null] 320x180 yuv420p` |
| 8 | Process memory for a 6 s 320x180 file, **mpv CLI** | `/usr/bin/time -l mpv --vo=null --ao=null`: `maximum resident set size 125 566 976 B` (≈120 MiB), `peak memory footprint 47 367 392 B` (≈45 MiB). Process-level, not adapter-only; no 1080p/4K figure exists |
| 9 | A window and audio output *are* possible on this host — **mpv CLI only** | `mpv --vo=gpu-next --ao=coreaudio --hwdec=videotoolbox`: `VO: [gpu-next] 320x180 videotoolbox[nv12]`, `AO: [coreaudio] 48000Hz stereo 2ch floatp`, `hwdec-current=videotoolbox` steady for 3 s |
| 10 | The fixtures are what they claim to be | `ffprobe` per file (codecs, language tags, 6 s durations) and `make-media.sh --verify` (sha256 manifest, all OK) |
| 11 | Licensing constraint is real on this host, not hypothetical | `brew info mpv` → `License: GPL-2.0-or-later AND LGPL-2.1-or-later`; `otool -L …/libmpv.2.dylib` shows Homebrew `ffmpeg` (`libavcodec.63`) built with `--enable-gpl --enable-libx264 --enable-libx265`. The installed engine is the GPL variant ADR-0012 §1 warns about |

### Not measured — and therefore not claimed

- **The adapter driving a real video output.** Every adapter run used `vo=null`. The windowed run
  in row 9 went through the `mpv` binary, not through `MpvEngine`. Nothing here says the adapter
  can put a frame into a window, and nothing here touches §4.2's macOS compositing question.
- **Hardware decode as observed by the adapter.** `hwdec=videotoolbox` is forwarded as an option,
  but `hwdec-current` is not observed by the adapter, so `EngineCapabilities::hardware_decode`
  remains a declaration even though row 9 shows VideoToolbox engaging for 320x180 H.264.
- **Subtitles.** `subs.srt` and `subs.ass` are generated and checksummed; no command surface loads
  them yet, so no subtitle rendering claim exists.
- **Track enumeration.** `PlaybackEvent::TracksAvailable` is never emitted. `aid`/`sid` selection is
  implemented, but the adapter assumes the server's stream index is mpv's track id, which is false
  in general (mpv ids include the video track) — a recorded follow-up, not a supported behaviour.
- **Seek latency distribution.** One local `absolute+exact` seek at 3.0 s on one 6 s file, once. No
  p50/p95, no `DirectStream`/HTTP source, no buffering-bound case.
- **The 1080p/4K matrix, AV1/MPEG-2/VC-1, `DirectStream` over HTTP, A/V sync, and a packaged
  `.app`.** Unchanged from §9: still `proposed`.

## 4. How each option would put video into a wgpu/winit window

### 4.1 What the UI actually exposes

`dioxus-native` renders through `blitz-shell`, whose `View` is public with
`pub window: Arc<dyn Window>` and `pub renderer: Rend` (`packages/blitz-shell/src/window.rs`). The
renderer is any `anyrender::WindowRenderer`, whose `RenderContext` offers
`renderer_specific_context() -> Option<Box<dyn Any>>` and `try_register_custom_resource(...)`
specifically "to enable them to render renderer-specific content" (`anyrender/src/lib.rs`).

Two consequences, both documentation-derived:

- The app can obtain a native window handle (winit) → `raw_window_handle()` → `HWND` (Windows),
  `Window` (X11), `NSView` (macOS). That is the handle needed for mpv's `wid` embedding.
- There is **no ready-made "draw this texture" path**: getting a decoder's frames *into* the
  Dioxus/wgpu scene means implementing a custom `WindowRenderer` (or custom widget) and owning the
  wgpu device yourself. That is real integration work, not a config flag.

### 4.2 libmpv — mechanism per platform

mpv documents exactly two embedding methods (`include/mpv/render.h`, `include/mpv/client.h`):
**render API** and **`wid` window embedding**.

- **Render API.** Supported backends are `opengl`, `d3d11`, and `sw` — the header lists only
  `MPV_RENDER_API_TYPE_D3D11`, `MPV_RENDER_API_TYPE_OPENGL`, `MPV_RENDER_API_TYPE_SW`. There is
  **no Metal and no Vulkan render-API backend** in mpv 0.42.0. Note also that the C binding this ADR
  names, `libmpv2` 7.0.1, exposes `RenderParamApiType::OpenGl` **only** (confirmed by reading the
  published crate source): using the D3D11 backend on Windows would need extra binding work or a
  different binding. A maintainer states the reason
  plainly: "Clients using the render API are unable to use Metal" (mpv PR #18818, merged
  2026-11-14). The software backend is documented as "an extremely simple (but slow) renderer …
  everything, including color conversion, scaling, and OSD rendering, is done on the CPU,
  single-threaded", and "You probably don't want to use this".
- **`wid` embedding.** mpv creates its own window as a child of yours. Official statements:
  `client.h` says `wid` "works on X11, win32, and macOS only"; the **manual's** `--wid` section
  documents X11, win32 and Android and does not describe macOS; mpv's own example
  `mpv-examples/libmpv/cocoa/cocoabasic.m` passes an `NSView*` as `wid`
  (`mpv_set_option(mpv, "wid", MPV_FORMAT_INT64, &wid)`). The two official sources disagree about
  macOS — recorded as an open question, not resolved here.
- mpv's own guidance prefers the render API in general: "using the render API is recommended,
  because window embedding can cause various issues, especially with GUI toolkits and certain
  platforms", and the examples README adds that raw embedding "seems to have stability problems on
  OSX when using the Qt toolkit".

Platform verdict for a wgpu app:

| Platform | Viable mechanism | Status |
|---|---|---|
| Windows | `wid` = `HWND` from `raw_window_handle`, **or** `MPV_RENDER_API_TYPE_D3D11` into the app's D3D11 device | documentation-only |
| Linux (X11) | `wid` = X11 `Window`, **or** `MPV_RENDER_API_TYPE_OPENGL` (the binding also carries `X11Display`/`WaylandDisplay` params) | documentation-only |
| Linux (Wayland) | render API with `WaylandDisplay` (no `wid` documented) | documentation-only |
| **macOS** | **No zero-copy path into Metal.** Options are (a) `wid` = `NSView`: mpv renders with *its own* renderer into a child view layered inside the winit window — this relies on the `wid` path that `client.h` and mpv's `cocoa` example describe for macOS but the manual's `--wid` section does not, and the video stays a separate native surface the UI cannot composite; or (b) render API with a legacy OpenGL context (`NSOpenGLView`/CGL) plus a GL→Metal interop step the ADR author has not confirmed exists in wgpu; or (c) `sw` render API → RGBA in RAM → upload into a wgpu texture, documented as too slow for realtime at video resolutions | **the hard part; unverified** |

**What fails on macOS, concretely:** mpv cannot hand you a Metal texture, wgpu cannot take an OpenGL
texture on macOS without ANGLE, and window embedding on macOS is not mentioned in the manual's
`--wid` documentation at all. Any claim that "libmpv renders into our wgpu surface on macOS" is
false until a spike shows otherwise.

### 4.3 GStreamer — mechanism per platform

- `gstreamer-rs` needs a **system** GStreamer ≥ 1.14 plus `pkg-config`; its README explicitly warns
  that "GStreamer in Homebrew is currently broken" for this purpose and recommends the official
  `.pkg`/`.msi` installers, with `pkg-config` from GStreamer first on `PATH`. Measured here: the
  build dies at `glib-sys` for exactly that reason.
- macOS has first-party elements for hardware decode and display (`applemedia`: `vtdec`,
  `vtdec_hw`, `avsamplebufferlayersink`), and Windows/Linux have `d3d11*`/`gl*` sinks. Coverage is a
  **plugin-installation question**, not a framework property: mpv-style codec breadth requires
  `gst-libav`/`gst-plugins-{base,good,bad,ugly}` to be present at runtime.
- Getting frames into wgpu means either an `appsink` → CPU copy → texture upload (simple, expensive),
  or GL/DMABuf interop through a GL context — which runs into the same Metal-vs-OpenGL wall on macOS.
- Precedent worth noting: none of the three Jellyfin clients checked here use GStreamer — the
desktop client uses libmpv, Android uses Media3, Swiftfin uses libmpv *and* AVPlayer (§10).

### 4.4 Mobile

Shared-Rust decoding is not viable on mobile for a Jellyfin codec matrix: hardware decoders are
reachable only through the platform media stack (VideoToolbox/AVFoundation, MediaCodec), and
pure-Rust decode would be software-only and thermally unacceptable. So mobile is a **bridge**, as
`docs/PLATFORM_SUPPORT.md` already anticipates:

- **iOS/iPadOS — AVPlayer.** `AVPlayer` "provides the interface to control the player's transport
  behavior" and `AVPlayerLayer` "presents the visual contents of a player object" (Apple docs;
  AVPlayer iOS 4.0+/macOS 10.7+, AVPlayerLayer iOS 4.0+/macOS 10.7+). `AVSampleBufferDisplayLayer`
  ("displays compressed or uncompressed video frames", iOS 8.0+) is the escape hatch if frames must
  be fed manually. Container coverage is narrow — the Swiftfin player comparison lists AVPlayer as
  ❌ for MKV, MPEG-TS and WebM vs ✅ for MPV — which is why that project ships **both** engines
  (MPV default, AVPlayer selectable) and notes MPV's costs: no AirPlay video handoff and higher
  energy use through software decode of VC-1/VP9.
- **Android / Android TV — AndroidX Media3 (ExoPlayer).** Media3's own docs: "By default ExoPlayer
  uses Android's platform decoders. Hence the supported sample formats depend on the underlying
  platform rather than on ExoPlayer", with optional software decoder extensions (AV1, VP9, FLAC,
  Opus, FFmpeg, …) that must be built into the app. `jellyfin-android` pins `androidx.media3 = 1.11.1`,
  which is the strongest available precedent that this is the right mobile surface.
- Both bridges are small: a native view/`SurfaceView`/`AVPlayerLayer` for output, and a command/event
  shim mapping `PlaybackCommand`/`PlaybackEvent` (`play/pause/seek/track select/position`) onto the
  platform player. Neither shares Rust decode code with desktop, and neither can express mpv's
  codec breadth — the server's transcode path absorbs the difference (`docs/PLAYBACK.md` step 2).

## 5. Decision matrix

Legend: **M** = measured on this host, **D** = documentation-only, **N** = not tested anywhere in
this spike. Confidence is in the *rating*, not in the option working end to end.

| Criterion | libmpv (`libmpv2`) | GStreamer (`gstreamer-rs`) | AVPlayer (iOS) | Media3 (Android) |
|---|---|---|---|---|
| Codec/container coverage | **Very high** — D (mpv "supports a wide variety of media file formats, audio and video codecs"; FFmpeg-based) · conf **high** | High *if* plugins shipped — D (needs `gst-libav` + plugins) · conf **med** | Low: MP4/MOV/HLS; ❌ MKV/TS/WebM — D (Swiftfin comparison table) · conf **med-high** | Device-dependent by design — D (Media3 docs quote) · conf **high** |
| Hardware decode | `--hwdec` per platform; `videotoolbox` requires `--vo=gpu`/`gpu-next` (macOS) or `--vo=libmpv` (iOS 9.0+) — D · Actual engagement **N** | `vtdec`/`d3d11va`/`vaapi` elements — D · **N** | Native VideoToolbox — D · **N** | MediaCodec via platform decoders — D · **N** |
| Subtitles (incl. ASS) | In-engine libass rendering — D, conf **high** | `subtitleoverlay`/`subparse`, ASS via plugin — D, conf **low-med** | Limited styling; Swiftfin marks secondary subs ❌ — D · conf **med** | `SubtitleView`/Media3 subtitle support — D · conf **low** |
| Track switch without restart | Yes (`aid`/`sid` properties) — D, conf **high** | Yes (pad renegotiation) — D, conf **med** | Yes — D (Swiftfin ✅) | Yes (`TrackSelectionParameters`) — D, conf **high** |
| Seek latency | Not measured. Expected low on local files, buffering-bound on remote — **N** | **N** | **N** | **N** |
| Memory | Not measured. mpv is a full player in-process; no data — **N** | Not measured; historically heavier (62-crate/GLib stack on the build side, measured) — **N** for runtime | Out-of-process-ish/native, lowest — **N** | Native decoders, lowest — **N** |
| Packaging cost | 1 native lib (libmpv + FFmpeg) per platform; cargo side is **3 packages** — **M** for build graph, **D/N** for shipping/signing | System GStreamer + plugin set + `pkg-config`; **62 packages**, fails without system dev install — **M** for build graph | Zero (OS framework) — D, conf **high** | Zero beyond the Media3 AAR — D, conf **high** |
| Integration effort into the wgpu UI | Medium-high: `wid` child surface (Win/X11/macOS-NSView) or custom `WindowRenderer` + render API; macOS has no Metal path — **D**, conf **med** | Medium-high: `appsink` CPU copy or GL interop; same macOS wall — **D**, conf **med** | Low: `AVPlayerLayer` in a native view; no Rust-wgpu interop — **D**, conf **high** | Low: `PlayerView`/`SurfaceView` in a native view — **D**, conf **high** |
| Overall risk for MVP | Medium: native library shipping + macOS presentation | High: install/plugin matrix + macOS wall | Low on iOS, but codec coverage forces transcode | Low on Android, codec coverage forces transcode |

## 6. Decision

**Desktop: adopt libmpv behind the `PlaybackEngine` trait, with the display path chosen per platform
at build time; mobile: platform engines (AVPlayer on iOS, Media3 on Android) behind the same trait.
Do not adopt GStreamer for the MVP.**

Rationale, in order of weight:

1. **Codec breadth is the product requirement.** Direct play is what removes server transcoding;
   mpv's FFmpeg-based coverage is the closest single-engine match to a mixed Jellyfin library, and
   it is what the reference Jellyfin desktop client ships.
2. **Cheapest cargo-side integration.** Measured: 3-package dependency graph, no `bindgen`/`clang`,
   seconds to compile. GStreamer needs a system install plus `pkg-config` before it can even build
   (measured failure), and then a per-platform plugin matrix.
3. **The API surface maps 1:1 onto the contract we already own.** libmpv is a property/command
   interface: `TrackSelection` → `aid`/`sid`, `SeekTo` → `seek`, position → `time-pos`; the client
   API's event loop feeds `PlaybackEvent` directly. It is an actor, which is what `playback-core`
   wants.
4. **GStreamer's advantages (pipeline control, per-platform sinks) are not needed** for a
   play-a-URL client, and its costs (runtime dependency, plugin discovery, memory) are exactly the
   failure modes the project cannot afford on a 16 GiB dev machine.
5. **Mobile is a bridge either way**, so sharing "one Rust decoder everywhere" buys nothing; keeping
   one *contract* and three implementations is the honest shape.

Presentation mechanism, explicitly chosen:

- **Windows / Linux/X11:** embed mpv's own window via `wid` (HWND / X11 `Window` from
  `raw_window_handle()`), video as a child surface. Render API (`d3d11`/`opengl`) is the alternative
  if child-surface z-order or overlay compositing turns out to matter more than effort.
- **macOS:** the spike found **no supported zero-copy path into the wgpu/Metal surface**. The
  tentative choice is `wid` = `NSView` child view (mpv renders itself, as in mpv's official
  `cocoa` example), falling back to the OpenGL render API if embedding proves unstable. **The video
  is therefore not part of the wgpu scene on any desktop platform** — UI chrome cannot be composited
  over it by wgpu; anything over the video (controls, OSD) is drawn by mpv or by a separate
  transparent window layer.
- Consequence to design around now: the video region must be a **rectangular, opaque hole** in the
  UI layout. Playback screens must be laid out so that all interactive chrome lives outside that
  rect or in a transparent overlay layer.

## 7. What is deliberately not decided here

- Whether mpv's OpenGL render API is acceptable on macOS long term: wgpu there is Metal, the only
  OpenGL route wgpu documents is via ANGLE, and a GL↔Metal bridge between mpv's context and a wgpu
  texture is **unverified and may not exist in a usable form**.
- Windows `d3d11` render API vs `wid`: both documented, neither measured.
- Audio passthrough / HDR tone mapping behaviour in each engine — `EngineCapabilities` already has
  `audio_passthrough` and `hdr` flags, but nothing here establishes their values.
- Licensing posture: mpv is **GPLv2+ by default**, LGPLv2.1+ only when built with GPL-only files
  excluded ("`-Dgpl=false` … does not in itself create a LGPLv2.1+ license grant", mpv `Copyright`);
  `libmpv2`/`libmpv2-sys` are **LGPL-2.1**, `gstreamer-rs` is **MIT OR Apache-2.0**, `mpv-client` is
  **GPL-3.0** (and is a *plugin*-oriented crate, not an embedder — it is not a candidate). RustFlix
  is MIT: shipping a GPL libmpv build would impose GPL obligations on the whole binary. **This must
  be resolved by the coordinator before any engine code lands**, and it is the strongest argument
  for planning an LGPL (`-Dgpl=false`) libmpv build or accepting GPL distribution terms.

## 8. Consequences

Positive:

- One engine covers the desktop codec matrix; transcode is the exception, not the default.
- Small dependency surface; the engine sits completely behind `PlaybackEngine`, so an engine swap
  touches `playback-core` only.
- Mobile keeps native decode quality (energy, AirPlay, PiP) with a small, documented bridge each.

Negative / accepted costs:

- A native library must be built and shipped per desktop platform, including code signing and
  hardened-runtime implications on macOS, and a licensing decision (see §7).
- `unsafe` FFI at the engine boundary; the engine must never be reachable from `domain` or the UI.
- Video is a separate native surface: no wgpu compositing, no rounded corners/transforms on video,
  overlays need their own layer, and window resize/minimise/full-screen must be driven explicitly.
- On macOS the presentation path has **no documented zero-copy story**: the OpenGL route needs a
  GL↔Metal step that wgpu does not document, and the `wid` route is described inconsistently between
  mpv's own header and its manual.

## 9. Validation status

**`proposed`.** *Updated 2026-11-29:* an engine now exists and has played files. §3.1 records a
headless, engine-level run — libmpv 0.42.0 built and linked, four generated fixtures played to EOF
headless through `crates/playback-desktop`, one seek landing exactly on its target, one audio-track
switch. That is **not** app playback: nothing was presented in a window, no subtitle was rendered,
hardware decode was not observed by the adapter, and licensing is still open (ADR-0012). Every cell
in §5 about presentation, subtitle rendering, seek latency distribution, the 1080p/4K matrix and
memory under those conditions therefore remains documentation-derived or untested, exactly as
labelled. `docs/production/PLATFORM_SUPPORT.md` keeps macOS at E1 for playback.

To move `proposed → accepted`, then `→ verified`:

1. **Accepted** requires: the licensing decision in §7, and a recorded `libmpv2` build that links on
   at least macOS (i.e. libmpv installed or built), plus agreement that "video is a separate native
   surface" is acceptable product UX.
2. **Verified** requires, each recorded with its command in `docs/STATUS.md` and quoted here:
   - a real file plays in the app window at 1080p and 4K with `hwdec-current` showing hardware decode;
   - direct-play success on H.264, HEVC 10-bit, AV1, VP9, MPEG-2 and VC-1 in MKV/MP4/TS/WebM;
   - external SRT + embedded ASS subtitles render and switch without a restart; audio tracks switch
     without a restart;
   - seek p50/p95 recorded for local and remote direct-play sources;
   - steady-state RSS recorded for 1080p and 4K;
   - the macOS presentation path (NSView `wid` vs OpenGL render API) is decided by measurement, not
     by reading the manual;
   - a packaged `.app`/`.msi`/AppImage starts and plays.
3. Mobile rows stay `proposed` until each bridge plays a direct-play and a transcoded item on a
   physical device.

## 10. Sources

Fetched 2026-11-28 (each URL was actually retrieved; nothing below is reconstructed from memory).

mpv / libmpv

- mpv manual (`--wid`, `--hwdec`, `--vo`, `--gpu-context`): <https://mpv.io/manual/master/>
- `include/mpv/render.h` (render API backends, SW renderer caveat):
  <https://github.com/mpv-player/mpv/blob/master/include/mpv/render.h>
- `include/mpv/client.h` (embedding section; `wid` on "X11, win32, and macOS only"):
  <https://github.com/mpv-player/mpv/blob/master/include/mpv/client.h>
- `include/mpv/render_gl.h` (OpenGL state/context rules):
  <https://github.com/mpv-player/mpv/blob/master/include/mpv/render_gl.h>
- `Copyright` (GPLv2+ by default, LGPLv2.1+ with `-Dgpl=false`):
  <https://github.com/mpv-player/mpv/blob/master/Copyright>
- README ("wide variety of media file formats, audio and video codecs"):
  <https://github.com/mpv-player/mpv/blob/master/README.md>
- Release v0.42.0 (2026-11-05): <https://github.com/mpv-player/mpv/releases>
- PR #18818 "mac/view: fix a libmpv build failure under macOS with Vulkan disabled" — "Clients using
  the render API are unable to use Metal": <https://github.com/mpv-player/mpv/pull/18818>
- PR #16818 "vo_libmpv: introduce 'gpu-next' render backend" (initial backend is OpenGL):
  <https://github.com/mpv-player/mpv/pull/16818>
- mpv-examples `libmpv` README (embedding methods, macOS warnings):
  <https://github.com/mpv-player/mpv-examples/blob/master/libmpv/README.md>
- mpv-examples `libmpv/cocoa/cocoabasic.m` (`wid` = `NSView*`):
  <https://github.com/mpv-player/mpv-examples/blob/master/libmpv/cocoa/cocoabasic.m>

Rust bindings

- `libmpv2` 7.0.1 (LGPL-2.1, 2026-11-07): <https://crates.io/crates/libmpv2> — render module is
  OpenGL-only (`RenderParamApiType::{OpenGl}`), confirmed by reading the published crate source.
- `libmpv2-sys` 4.0.1 (LGPL-2.1): <https://crates.io/crates/libmpv2-sys> — pre-generated bindings,
  `cargo:rustc-link-lib=mpv`.
- `mpv-client` 1.1.0 (GPL-3.0, 2025-06-28, 16 stars, plugin API):
  <https://crates.io/crates/mpv-client> · <https://github.com/TheCactusVert/mpv-client>
- `libmpv-sys` 3.1.0 (last release 2020-07-22 — stale): <https://crates.io/crates/libmpv-sys>
- `gstreamer` 0.25.4 / `gstreamer-video` 0.25.4 (MIT OR Apache-2.0, 2026-09-21):
  <https://crates.io/crates/gstreamer>
- `gstreamer-rs` README (install requirements; "GStreamer in Homebrew is currently broken"):
  <https://gitlab.freedesktop.org/gstreamer/gstreamer-rs/-/blob/main/README.md>
- `gstreamer::init` / `version_string` signatures (used by the probe, not invented):
  <https://docs.rs/gstreamer/latest/gstreamer/fn.init.html> ·
  <https://docs.rs/gstreamer/latest/gstreamer/fn.version_string.html>
- `symphonia` 0.6.1 (MPL-2.0) — "pure Rust audio decoding and media demuxing library":
  <https://github.com/pdeljanov/Symphonia>

UI / renderer

- wgpu README, *Supported Platforms* (Metal on macOS/iOS; OpenGL there only via ANGLE):
  <https://github.com/gfx-rs/wgpu/blob/trunk/README.md>
- `blitz-shell` `View` (`pub window: Arc<dyn Window>`, `pub renderer: Rend`):
  <https://github.com/DioxusLabs/blitz/blob/main/packages/blitz-shell/src/window.rs>
- `anyrender` `RenderContext`/`WindowRenderer` (`renderer_specific_context`, custom resources):
  <https://github.com/DioxusLabs/anyrender/blob/main/crates/anyrender/src/lib.rs>
- `dioxus-native` `Cargo.toml` (blitz + `anyrender_vello_gpu` + `wgpu_context`, winit):
  <https://github.com/DioxusLabs/dioxus/blob/main/packages/native/Cargo.toml>

Platform media stacks

- GStreamer `applemedia` plugin reference (`vtdec`, `vtdec_hw`, `avsamplebufferlayersink`):
  <https://gstreamer.freedesktop.org/documentation/applemedia/index.html>
- Apple `AVPlayer`: <https://developer.apple.com/documentation/avfoundation/avplayer>
- Apple `AVPlayerLayer`: <https://developer.apple.com/documentation/avfoundation/avplayerlayer>
- Apple `AVSampleBufferDisplayLayer`:
  <https://developer.apple.com/documentation/avfoundation/avsamplebufferdisplaylayer>
- AndroidX Media3, *Supported formats* ("By default ExoPlayer uses Android's platform decoders…"):
  <https://developer.android.com/media/media3/exoplayer/supported-formats>

Ecosystem precedent

- Jellyfin desktop client (Qt + libmpv, "hardware decoding, and playback of more formats without
  transcoding"): <https://github.com/jellyfin/jellyfin-media-player>
- Swiftfin player comparison (MPV vs AVPlayer: container/codec matrix, feature table, energy and
  AirPlay caveats): <https://github.com/jellyfin/Swiftfin/blob/main/Documentation/players.md>
- `jellyfin-android` pins `androidx.media3 = 1.11.1`:
  <https://github.com/jellyfin/jellyfin-android/blob/master/gradle/libs.versions.toml>
