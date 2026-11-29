# Platform Support (production)

Evidence levels, used literally:

- **E0** — not attempted.
- **E1** — compiles (`cargo check`/`build`) on the target.
- **E2** — automated tests run on the target in CI.
- **E3** — a human ran the app on the target and executed the manual journey list.
- **E4** — release artifact installed and the release-blocking journeys passed, including playback.

| Platform | Build | Tests | Runtime | Playback | Level | Notes |
|---|---|---|---|---|---|---|
| macOS arm64 (dev host) | yes | local | manual, limited | **none in the app**; engine adapter measured headless | E1 | primary development target. `crates/playback-desktop` (feature `libmpv`, off by default) compiles, links against mpv 0.42.0 and played the generated fixtures headless to EOF; nothing is presented in the app window and licensing is open (ADR-0012), so playback is still not supported |
| Linux x86_64 | CI | core crates in CI | none | none | E2 | UI excluded from Linux CI (`dioxus-native` needs a GPU context); the playback adapter is not in the workspace yet and its `libmpv` feature is never built in CI |
| Windows x86_64 | target installed | none | none | none | E0/E1 | cross-check not in CI |
| Android / Android TV | no | no | no | no | E0 | not started |
| iOS / iPadOS | no | no | no | no | E0 | not started |

Additional rules:

- A platform may not be advertised in README or release notes above its level.
- "It compiles" is E1 and must never be described as supported.
- TV/focus claims require an input-path proof on the renderer; that proof does not exist yet.
- Playback support is per codec/container, not per platform: the engine capability probe and the
  measured matrix live in `docs/ADR/0003-playback-engine.md` and are surfaced in the UI.

## Backend compatibility

| Server | Version | Status |
|---|---|---|
| Ferrofin | v1.5.3 (pinned for the lab) | live verification in progress |
| Jellyfin | 10.11.x API contract | contract-level only; no live run |
| Older Jellyfin (pre-10.11 route style) | 10.8-era aliases exist behind a flag | unverified, documented as such |

## Local data locations

`RUSTFLIX_DATA_DIR` overrides; otherwise `~/Library/Application Support/rustflix` (macOS),
`$XDG_DATA_HOME/rustflix` (Linux), `%APPDATA%\rustflix` (Windows). Downloads and artwork cache are
separate directories so each can be cleared independently. Credentials are owner-only files today;
an OS keychain backend is planned behind the same trait (ADR-0006).
