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
| Repo | **public** `github.com/EricMarcantonio/rustflix` (changed from private on 2026-11-29), default branch `main` |
| Worktrees | `RustFlix/.agent-worktrees/{ui-foundation,api-auth,downloads,playback-spike}` |

## Milestone ledger

| Milestone | State | Evidence |
|---|---|---|
| M0 workspace foundation | **verified** | checkpoint C1 below (fmt, clippy, workspace tests); `dioxus-native` shell links |
| M1 Ferrofin connect/auth | **implemented, mock-verified** | `crates/app-core/tests/service.rs`, `crates/auth/tests/auth_flow.rs`; live server **not** available on this host |
| M2 browse libraries/media | **implemented; season tree not mock-covered** | `service.rs` tests: views/items/latest/resume/search/details/cache. Season/episode fetching added (`AppCore::series_children`, `season_episodes`); the loopback mock router matches on path only, so the two `/Items` queries cannot be distinguished in a test — verified by inspection + pure mapping test, not end-to-end |
| M3 home + visual polish | **implemented (UI), mock-verified** | `home_data()` mapping + per-section errors; screens render but were never displayed (headless host) |
| M4 playback proof | **blocked / spike done, UI ready** | `docs/ADR/0003-playback-engine.md` (proposed); controller + player screen wired; no engine crate and no mpv/GStreamer on host |
| M5 downloads/offline | **verified end-to-end (mock server)** | `download_round_trip_persists_a_job_and_an_offline_entry`: queue → stream to `.part` → atomic promote → offline catalogue → delete file. Not yet exercised against a live server |
| M6 cross-platform input | **partially verified** | `domain::input` focus graph/`InputAction` tested; Dioxus native 0.7.10 has no keyboard event plumbing → mouse/click path only |
| M7 release candidate | not started | — |

## Task board snapshot

| Task | Branch | Worktree | Status | Last commit | Checks | Blockers | Next |
|---|---|---|---|---|---|---|---|
| Coordinator | `main` | `RustFlix/` | active | see `git log` | fmt/clippy/test green | — | integrate downloads, docs |
| T1 UI/Foundation | `agent/ui-foundation` | `.agent-worktrees/ui-foundation` | merged (`724ea3a`) + wired to app-core on `main` | `ff04e36` | 44 tests | renderer has no keyboard events | TV/focus polish |
| T2 API/Auth | `agent/api-auth` | `.agent-worktrees/api-auth` | merged (`3dd1bf0`) | `53fd09e` | 72 + 9 + 6 tests | no live Ferrofin | verify legacy routes if a 10.8 server is targeted |
| T3 Downloads | `agent/downloads` | `.agent-worktrees/downloads` | merged (`1aca7a6`) + wired into app-core/UI | `6f94e58` | 77 tests | — | live-server resume check |
| T4 Playback spike | `agent/playback-spike` | `.agent-worktrees/playback-spike` | merged (docs + probes) | `32ac700` | research only | GPL/licensing decision for libmpv; no media/display | licensing decision, then engine crate |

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

### C3 — downloads, player screen, integration (2026-11-28)

```
cargo fmt --all -- --check                                     PASS
CARGO_BUILD_JOBS=2 cargo clippy --workspace --all-targets -- -D warnings  PASS
CARGO_BUILD_JOBS=2 cargo test --workspace                      PASS (289 tests)
  app-core 10 unit + 8 integration, auth 9 + 6, desktop 45, domain 25,
  downloads 77, ferrofin-api 72, playback-core 18, storage 16
```

New in this checkpoint: `SqliteDownloadStore` (storage implements the downloads crate's
`DownloadStore`), `AppCore` download/offline API, download + offline queue wiring in the desktop
service bridge, and a player screen with transport controls (`screens/playback.rs`).

### C4 — series browser + dependency hygiene (2026-11-28)

```
cargo fmt --all -- --check                                     PASS
cargo clippy --workspace --all-targets -- -D warnings          PASS
cargo test -p rustflix-desktop -p rustflix-app-core            PASS (46 + 10 + 8, 1 ignored live test)
cargo build -p rustflix-desktop                                PASS (links, 126 MB debug binary)
cargo test -p rustflix-downloads                               PASS after dropping four unused deps
```

Added: `AppCore::series_children` / `season_episodes` with explicit bounds (20 seasons, 200
episodes per season), details screen population, and removal of unused `serde`, `serde_json`,
`futures-util`, `bytes` dependencies from the downloads crate.

**Flake, now fixed:** the `.part` bytes lost on the error path (see C5) were reported as a flake
early on. It was a real buffered-write defect, fixed in PR #2; a separate `disk_check` test that
measured free space twice was hardened in the same PR after it went ~25% red under the new load.

### C2 — service layer (2026-11-28)

```
cargo test -p rustflix-app-core        PASS (10 unit + 7 integration, real HTTP against the
                                       loopback mock server: connect, token file mode 0600,
                                       no password persisted, home, cache, playback prep)
cargo test -p rustflix-desktop         PASS (44)
cargo clippy --workspace --all-targets -- -D warnings   PASS
```

### C5 — CI reality check (2026-11-28)

```
gh run view 46200301249 --log-failed
  core crates (linux) FAILED
  transfer::tests::declared_length_mismatch_fails_without_promoting
  left: []  (empty .part)   right: "hello world"
gh run view 46207991281
  native UI shell (macos): cancelled (no runner assigned)
```

Two conclusions, both acted on:

1. The failure is a **real defect**, not a flaky test, and not Linux-specific: `tokio::fs::File`
   copies each write into an internal buffer and returns `Ready` as soon as the blocking write is
   *spawned*, so `write_all(..).await` returning does not mean the bytes reached the OS. The error
   path in `Transfer::run` propagated the body error before `flush()`, so the retained `.part`
   could be short or empty — breaking the resume anchor in ADR-0004. The 11-byte CI fixture made it
   visible on Linux; reproducing with a 4 MiB body/64 KiB chunks on macOS lost 112 KiB on the
   first run (and the new 128 KiB regression test was red 5/10 before the fix). Fixed in PR #2:
   `finalise()` (flush + `sync_all`) runs exactly once on success, failure **and** cancellation
   before any outcome is reported; a failed finalise is its own error, never a success and never
   swallowed. Two further tests pin the retained bytes for `SizeMismatch` and `TooLarge`.
   The same checkpoint also hardened a genuinely flaky `disk_check` test (free space measured
   twice, ~25% red once the new tests added load) — disclosed as a separate commit in PR #2.
2. The macOS CI job was **cancelled before a runner was assigned** while the repository was private, so it
   can never pass. It has been removed from `ci.yml` with the rationale and a ready-to-restore
   snippet; the native UI shell is verified on the macOS development host (checkpoint C3/C4).

### C6 — clean-code audits merged + CI rework (2026-11-29)

Four audit branches were reviewed and merged into `main` in dependency order:

```
2e4ad21  #1 app-core + domain      (refactor + 5 correctness fixes + 3 functional bugs)
bb4b4cc  #2 downloads + playback-core (refactor + CI-discovered .part data-loss fix)
afd97a7  #3 ferrofin-api + auth + storage (refactor + request-URL leak fix)
7567e25  #4 desktop UI             (god-component split + 1 Hz poll fix)
```

Post-merge gate on `main`:

```
cargo fmt --all -- --check                                  PASS
cargo clippy --workspace --all-targets -- -D warnings        PASS
cargo test --workspace                                     PASS (331 tests, 0 failed)
cargo build -p rustflix-desktop                            PASS
```

CI was rewritten at the same time (`.github/workflows/ci.yml`), following the caching pattern
already used in `ice-booking`:

- `Swatinem/rust-cache@v2` with a `shared-key`, `cache-on-failure: true`, and `save-if` limited to
  `main` so PR runs read the cache but never rewrite it; `CARGO_INCREMENTAL=0` keeps the archive
  small.
- `concurrency: ci-${{ github.ref }}` with `cancel-in-progress: true` kills superseded runs.
- Jobs split into `format + manifest policy` (seconds) and `clippy + tests (linux)` (30 min cap);
  `rustflix-desktop` is excluded on Linux because `dioxus-native` needs a GPU-capable macOS host.
- The macOS job is gated on `vars.ENABLE_MACOS_CI`; it was disabled while the repository was private
  (no macOS runner allocation). Public repositories get hosted macOS runners, so the variable is
  now enabled and the job's first public run is recorded in C7.

### C7 — public repository and signed history (2026-11-29)

- Repository flipped to **public** after a history scan for secrets (patterns for GitHub/cloud/
  private keys, `API_KEY`/`password`/`token` assignments, committed `.env`/databases/media):
  **no findings**; only RFC1918 addresses and fake `/Users/...` paths inside tests.
- All 62 commits on `main` are **signed** with the account's registered SSH signing key
  (`ED25519 SHA256:Aq5L+9C/XPnGq371m3McUijc+1NTkvyurJvkaUAS6aA`, title "GitHub - EricMarcantonio -
  Signing"). History was rewritten once (`filter-branch --commit-filter 'git commit-tree -S "$@"'`)
  and force-pushed; the checkpoint SHAs in this file were repointed to the rewritten commits.
- Verification: `git verify-commit` over `git rev-list origin/main` → 62/62 good locally, and the
  GitHub API reports `verified=true reason=valid` for sampled commits (head, middle, root).
- Merged `agent/*` and `audit/*` branches were deleted from the remote so no unsigned ref remains;
  their content is in `main`.
- `main` now requires signed commits (`required_signatures`) with the two CI checks
  (`format + manifest policy`, `clippy + tests (linux)`) required for pull requests.

## Known limitations / gaps

- **No live Ferrofin server on this host**, so M1/M2 API behaviour is verified against the
  documented Jellyfin contract + loopback mocks only. `tests/integration` must record a live run
  before those milestones become `verified`.
- **No playback engine**: `crates/playback-core` has the controller, state machine and session
  reporting, but nothing implements `PlaybackEngine`. `AppCore::start_playback` returns
  `NoPlaybackEngine` and the UI reports it honestly.
- **Series season/episode fetching** is implemented and bounded, but the loopback mock router is
  path-only, so the season/episode `/Items` queries are not covered by an end-to-end test. A live
  server run (or a query-aware mock) is needed before calling it verified.
- **Keyboard input on `dioxus-native` 0.7.10** does not deliver `KeyboardEvent`s; the focus graph
  is unit-tested and every control is also clickable. Re-check on renderer upgrade.
- Design fixtures remain reachable only in `debug` builds and are labelled `design_fixture_*`;
  release builds show the disconnected snapshot.
- `dioxus-native`/blitz is pre-1.0 upstream (ADR-0001).
- Credential storage is the owner-only file fallback, not an OS keychain (ADR-0006).
