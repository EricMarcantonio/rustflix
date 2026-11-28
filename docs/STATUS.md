# Status Ledger

Updated by the coordinator at every meaningful handoff. "Verified" means the command was run
and passed on the recorded host — never an assumption.

## Environment baseline (recorded 2026-11-28)

| Item | Value |
|---|---|
| Host | macOS 27.2.1, arm64 (Apple M-series), 16 GiB RAM |
| Rust | `rustc 1.99.1` / `cargo 1.99.1`, toolchain `stable-aarch64-apple-darwin` |
| Git / gh | git 2.54.0; gh 2.104.0, authenticated as `EricMarcantonio` (SSH key agent unusable → HTTPS via `gh auth setup-git`) |
| Free disk | ~51 GiB |
| Build policy | `CARGO_BUILD_JOBS=2`, `.cargo/config.toml` jobs = 2, one heavy build at a time, shared `target/` across worktrees |
| Repo | private `github.com/EricMarcantonio/rustflix`, default branch `main` |
| Worktrees | `RustFlix/.agent-worktrees/{ui-foundation,api-auth,downloads,playback-spike}` |

## Milestone ledger

| Milestone | State | Evidence |
|---|---|---|
| M0 workspace foundation | **verified** | checkpoint C1 below (fmt, clippy, workspace tests); `dioxus-native` shell links |
| M1 Ferrofin connect/auth | **implemented, mock-verified** | `crates/app-core/tests/service.rs`, `crates/auth/tests/auth_flow.rs`; live server **not** available on this host |
| M2 browse libraries/media | **implemented, mock-verified** | `service.rs` tests: views/items/latest/resume/search/details/cache; season browser not implemented yet |
| M3 home + visual polish | **implemented (UI), mock-verified** | `home_data()` mapping + per-section errors; screens render but were never displayed (headless host) |
| M4 playback proof | **blocked / spike done** | `docs/ADR/0003-playback-engine.md` (proposed); no engine crate, no mpv/GStreamer installed on host |
| M5 downloads/offline | **in progress** | `crates/downloads` transfer/manager landing; storage tables + offline catalogue already verified |
| M6 cross-platform input | **partially verified** | `domain::input` focus graph/`InputAction` tested; Dioxus native 0.7.10 has no keyboard event plumbing → mouse/click path only |
| M7 release candidate | not started | — |

## Task board snapshot

| Task | Branch | Worktree | Status | Last commit | Checks | Blockers | Next |
|---|---|---|---|---|---|---|---|
| Coordinator | `main` | `RustFlix/` | active | see `git log` | fmt/clippy/test green | — | integrate downloads, docs |
| T1 UI/Foundation | `agent/ui-foundation` | `.agent-worktrees/ui-foundation` | merged (`59bb49f`) + wired to app-core on `main` | `719ee11` | 44 tests | renderer has no keyboard events | TV/focus polish |
| T2 API/Auth | `agent/api-auth` | `.agent-worktrees/api-auth` | merged (`d25ecf1`) | `b55adf0` | 72 + 9 + 6 tests | no live Ferrofin | verify legacy routes if a 10.8 server is targeted |
| T3 Downloads | `agent/downloads` | `.agent-worktrees/downloads` | in progress (transfer + manager, tests) | — | running | turn budget | merge after green |
| T4 Playback spike | `agent/playback-spike` | `.agent-worktrees/playback-spike` | completed, **not merged** (branch pushed by agent) | `f9217c3` | research only | GPL/licensing decision for libmpv; no media/display | coordinator review of ADR-0003 |

## Integration checkpoints

### C1 — workspace foundation (2026-11-28)

```
cargo fmt --all -- --check                                    PASS
CARGO_BUILD_JOBS=2 cargo clippy --workspace --all-targets -- -D warnings   PASS
CARGO_BUILD_JOBS=2 cargo test --workspace                     PASS (domain 25, storage 15,
    playback-core 18, ferrofin-api 72, auth 9 + 6, app-core 10 + 7, desktop 44, doc tests)
CARGO_BUILD_JOBS=2 cargo build -p rustflix-desktop            PASS (T1, ~108 MB debug binary)
```

`dioxus 0.7.10` with the `native` feature compiles on this host (cold build measured 2m41s in a
throwaway probe project).

### C2 — service layer (2026-11-28)

```
cargo test -p rustflix-app-core        PASS (10 unit + 7 integration, real HTTP against the
                                       loopback mock server: connect, token file mode 0600,
                                       no password persisted, home, cache, playback prep)
cargo test -p rustflix-desktop         PASS (44)
cargo clippy --workspace --all-targets -- -D warnings   PASS
```

## Known limitations / gaps

- **No live Ferrofin server on this host**, so M1/M2 API behaviour is verified against the
  documented Jellyfin contract + loopback mocks only. `tests/integration` must record a live run
  before those milestones become `verified`.
- **No playback engine**: `crates/playback-core` has the controller, state machine and session
  reporting, but nothing implements `PlaybackEngine`. `AppCore::start_playback` returns
  `NoPlaybackEngine` and the UI reports it honestly.
- **Downloads UI is not wired**: the download manager integration into `app-core` and the queue
  screen lands after `crates/downloads` is green.
- **Series season/episode browser** returns an empty season list from `service.rs`
  (`Update::Details`); the details screen renders it as empty rather than pretending.
- **Keyboard input on `dioxus-native` 0.7.10** does not deliver `KeyboardEvent`s; the focus graph
  is unit-tested and every control is also clickable. Re-check on renderer upgrade.
- Design fixtures remain reachable only in `debug` builds and are labelled `design_fixture_*`;
  release builds show the disconnected snapshot.
- `dioxus-native`/blitz is pre-1.0 upstream (ADR-0001).
- Credential storage is the owner-only file fallback, not an OS keychain (ADR-0006).
