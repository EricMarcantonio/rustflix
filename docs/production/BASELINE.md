# RustFlix — Production Baseline

Captured 2026-11-29 from the real checkout. Every claim below was produced by a command in this
repository; nothing is inherited from earlier design documents.

## 1. Repository identity

| Item | Verified value | How |
|---|---|---|
| Local root | `/Users/eric/Developer/RustFlix` | `git rev-parse --show-toplevel` |
| GitHub | `EricMarcantonio/rustflix` (**public**, owner-approved 2026-11-29) | `gh repo view` |
| Default branch | `main`, tracking `origin/main` | `git branch -vv` |
| HEAD | `8545e18` `docs(status): record the public switch, signed history and branch protection` | `git log` |
| Working tree | clean; no tags; no extra branches; one worktree | `git status`, `git tag`, `git worktree list` |
| Protection | signed commits required; checks `format + manifest policy`, `clippy + tests (linux)`; force-push and deletion disabled; no review requirement | `gh api …/branches/main/protection` |
| Secrets / variables | none configured | `gh secret list`, `gh variable list` |
| Releases / tags / issues | none | `gh release list`, `gh issue list` |
| Last CI on `main` | run `46218288404` success (format, core); macOS job skipped by design | `gh run view` |

History is fully signed: 62/62 commits verify locally and GitHub reports
`verified=true reason=valid` (checkpoint C7 in `docs/STATUS.md`).

## 2. Codebase

7 library crates + 1 desktop app, ~24.8k lines of Rust, one Cargo workspace, `Cargo.lock` committed,
toolchain pinned to `stable` via `rust-toolchain.toml`.

```
crates/domain          pure types + cross-crate contracts (65 tests)
crates/ferrofin-api    typed Jellyfin-compatible HTTP client (73 tests, mock server)
crates/auth            login/logout, owner-only file credential store (15 tests)
crates/storage         SQLite migrations + repositories (17 tests)
crates/downloads       queue, resumable streamed transfer, offline catalogue (79 tests)
crates/playback-core   controller state machine, engine boundary, session reporting (18 tests)
crates/app-core        use cases, home/search/details/download orchestration (30 tests)
apps/desktop           Dioxus 0.7.10 native (blitz) UI, 53 tests
```

`cargo test --workspace` → **331 passed, 0 failed**. `cargo clippy --workspace --all-targets --
-D warnings` clean. `cargo build -p rustflix-desktop` links.

## 3. Capabilities with evidence

| Capability | State | Evidence |
|---|---|---|
| Server URL validation, HTTPS/TLS, explicit HTTP acknowledgement | implemented | `domain::server` tests; `app-core/tests/service.rs::plain_http_requires_explicit_acknowledgement` |
| Login, token persisted owner-only (0600), password never stored | implemented | `auth/tests/auth_flow.rs`; `service.rs::connect_persists_profile_and_token_but_not_password` |
| Library list, items, latest, resume, search, details, cache-through | implemented | `app-core/tests/service.rs` |
| Season/episode tree, bounded paging | implemented, not exercised end-to-end (mock router is path-only) | `core.rs::fetch_children_up_to` + unit tests |
| Playback info → direct play / direct stream / transcode decision | implemented | `playback-core/src/selection.rs` tests |
| Playback controller state machine, resume, session reporting | implemented | `playback-core` 18 tests |
| **Actual media playback** | **absent** — no engine implements `PlaybackEngine` | `start_playback` → `NoPlaybackEngine`; ADR-0003 `proposed` |
| Downloads: queue, pause/resume/cancel/retry/remove, atomic promote, validated 206 | implemented | `downloads` 79 tests; `service.rs::download_round_trip_…` |
| Offline catalogue + local playback path | implemented (playback blocked by engine) | `offline_files.rs`, `play_offline` |
| Desktop navigation with mouse/touch | implemented | `apps/desktop` 53 tests |
| **Keyboard/D-pad input** | **absent at runtime** — `dioxus-native` 0.7.10 delivers no key events | README/renderer note; focus graph unit-tested only |
| Settings persistence | implemented (`SettingsRepo`), UI form presentational; "clear cache" has no handler | `settings_repo` tests; audit finding S7 |
| Packaging, updater, SBOM, release pipeline | absent | no tags, no release workflow |
| Security scanning (audit/deny/secret scan), dependency pinning in CI | absent | `.github/workflows/ci.yml` |

## 4. Environment

| Item | Value |
|---|---|
| Host | macOS 27.2.1, arm64, 16 GiB RAM |
| Rust | 1.99.1; targets installed: aarch64/x86_64 darwin, x86_64-unknown-linux-gnu, x86_64-pc-windows-msvc, wasm32 |
| Free disk | **19 GiB** (down from 51 GiB at project start — `target/` dominates; watch this) |
| Ferrofin | latest release **v1.5.3** publishes `aarch64-apple-darwin` binary + sha256 → a local test server needs no Docker |
| Docker | CLI present, daemon **not running** |
| ffmpeg | 9.0.2 present → redistributable test media can be generated |
| mpv / GStreamer | **absent** (no engine dependency installed) |
| Coverage/audit tooling | `cargo-llvm-cov` present; `cargo-audit`, `cargo-deny`, `cargo-sbom`, `gitleaks` absent |

## 5. CI as it stands

`.github/workflows/ci.yml`: `format + manifest policy` (fmt, wildcard-dependency ban) and
`clippy + tests (linux)` (`--exclude rustflix-desktop`), `Swatinem/rust-cache` with `shared-key`,
`cache-on-failure`, `save-if: main`, concurrency cancellation. macOS job gated on
`vars.ENABLE_MACOS_CI` (private-repo runner allocation was unavailable; repository is now public —
re-evaluate). No audit, deny, secret scan, SBOM, packaging or release jobs.

## 6. Platform support

| Platform | Build | Runtime evidence |
|---|---|---|
| macOS arm64 | yes (dev host, `cargo build`) | app launches only on a desktop session; not automated; playback absent |
| Linux x86_64 | CI compile + core tests | no run |
| Windows x86_64 | target installed, cross-check not in CI | none |
| Android / iOS / TV | not started | none |

"Compiles" is the only current claim for non-macOS targets.

## 7. Top risks (ordered)

1. **Playback is not delivered.** No engine, no media fixtures, GPL implications of libmpv
   unresolved. Highest product risk; blocks M4/M5 acceptance and the "reliable client" claim.
2. **No live-server verification.** All API behaviour is validated against a path-only mock and the
   documented contract, never against a real Ferrofin/Jellyfin. Ferrofin v1.5.3 aarch64 binary is
   available, so this is now cheap to close.
3. **Keyboard/TV input absent at runtime.** The renderer drops key events; the accessibility and TV
   story cannot be claimed.
4. **No security/supply-chain gates.** No audit, deny, secret scan, SBOM, pinned actions, or
   dependency review; repository is public.
5. **No packaging or release path.** No installer, no signing, no updater decision, no release
   automation, no version tags.
6. **Disk headroom.** 19 GiB free with multi-target builds and a server binary to come.
7. **Test harness limits.** Mock server matches on path only, so paging, playback-info variants and
   resume flows cannot be asserted; no fault injection (latency, disconnect, truncation).
8. **Maintainability drift.** Deferred audit items (UI keyboard drift, dead seams), 8 ADRs but no
   governance/docs set for production.

## 8. Recommended phase ordering (evidence-based)

1. Live Ferrofin lab (closes risk 2, unblocks API compatibility matrix and download/playback tests).
2. Playback engine spike + adapter (closes risk 1; needs an owner licensing decision for libmpv).
3. Test harness upgrade (query-aware mock, fixtures, fault injection) — enables regression tests for
   everything else.
4. CI/security gates (audit, deny, secret scan, SBOM, pinned actions) — cheap, high value.
5. Keyboard/input path + accessibility pass.
6. Packaging + release candidate; updater decision.
7. Production sign-off report.

Phases 4–7 are gated on 1–3 producing evidence.
