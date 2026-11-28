# Platform Support Matrix

Cross-platform support is **verified per target**, never presumed. Add a row only with the
command that produced it.

| Target | UI renderer | Compiles | Notes |
|---|---|---|---|
| macOS aarch64 (primary dev) | `dioxus-native` (blitz/wgpu) | pending | see Integration checkpoints in `STATUS.md` |
| Linux x86_64 | `dioxus-native` | pending | requires Vulkan/Wayland or X11 surface |
| Windows x86_64 | `dioxus-native` | pending | requires DX12 capable GPU |
| Android / Android TV | `dioxus-native` (wgpu backend) or platform media engine | not started | playback likely needs Media3 bridge (ADR-0003) |
| iOS / iPadOS | `dioxus-native` or AVPlayer bridge | not started | playback likely needs AVFoundation bridge |

## Component notes

- `domain`, `storage` (rusqlite `bundled`), `ferrofin-api` (reqwest + rustls) are
  platform-neutral Rust and expected to build on every listed target; each target row must
  still record an actual build.
- `downloads` uses `tokio::fs` only; no platform-specific path logic beyond the app-data dir.
- Playback engines are platform-specific by nature and live behind `PlaybackEngine`
  (ADR-0003).

## Known exceptions (must stay small and documented)

None implemented yet. Any future native bridge must state: platform, API used, why Rust-only is
insufficient, memory cost, and how it is tested.
