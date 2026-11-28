# Agent Task Board

Coordinator-owned. Every task lists owned paths, forbidden paths, contract, acceptance
criteria, required checks and reporting format. Agents never edit another task's paths and
never rewrite shared history.

## Ownership map

| Task | Branch | Worktree | Owned paths | Forbidden |
|---|---|---|---|---|
| Coordinator/Integrator | `main` | main checkout | root `Cargo.toml`, `.cargo/`, `docs/`, `crates/domain/**`, `crates/app-core/**`, `apps/desktop/**` (integration only) | agents' task files while they are active |
| T1 UI/Foundation | `agent/ui-foundation` | `.agent-worktrees/ui-foundation` | `apps/desktop/**`, `crates/ui/**` | `crates/ferrofin-api/**`, `crates/downloads/**`, `crates/playback-*/**`, `crates/domain/**` |
| T2 API/Auth | `agent/api-auth` | `.agent-worktrees/api-auth` | `crates/ferrofin-api/**`, `crates/auth/**`, `tests/fixtures/**` | UI, `crates/domain/**`, `crates/storage/**` |
| T3 Downloads/Offline | `agent/downloads` | `.agent-worktrees/downloads` | `crates/downloads/**`, `docs/DOWNLOADS.md` | UI, API internals, `crates/domain/**`, `crates/storage/**` |
| T4 Playback spike (time-boxed) | `agent/playback-spike` | `.agent-worktrees/playback-spike` | `docs/ADR/0003-playback-engine.md`, `spikes/playback/**` | `apps/desktop/**`, `crates/playback-core/**` |

## Shared-contract discipline

- `crates/domain/**` is coordinator-only. If a task needs a contract change, it proposes the
  change in its report with a diff sketch; the coordinator applies it on `main` and tells
  affected agents to rebase.
- New cross-crate dependency edges require coordinator approval (root `Cargo.toml`).

## Task briefs

### T1 — UI/Foundation (Dioxus shell)

**Objective**: native Dioxus shell with app layout, navigation skeleton, design tokens, and
reusable presentational components (poster card, media row, progress bar, focus ring, loading
skeleton, error/empty state, dialog, toast).

**Acceptance**: `cargo check -p rustflix-desktop` passes; components take props only (no HTTP,
no storage); every placeholder dataset is named `design_fixture` and used only behind
`#[cfg(debug_assertions)]`; keyboard focus moves with arrow keys and `Enter` activates.

**Checks**: `cargo fmt -p rustflix-desktop -- --check`, `cargo clippy -p rustflix-desktop
--all-targets -- -D warnings`, `cargo check -p rustflix-desktop`.

### T2 — API/Auth foundation

**Objective**: typed Jellyfin-compatible client (system info, `AuthenticateByName`, user views,
items, latest, resume, search, images, playback info, playstate/favorite, sessions), token
lifecycle, secure-storage abstraction. Wire models are separate from domain models; conversion
functions live in the API crate.

**Acceptance**: every endpoint used has a cited source (Jellyfin OpenAPI / Ferrofin docs) in
`crates/ferrofin-api/ENDPOINTS.md`; mock-HTTP tests cover auth success/failure, decoding errors,
pagination, token redaction; no token or password appears in `Debug` output or logs.

**Checks**: `cargo test -p rustflix-ferrofin-api`, `cargo test -p rustflix-auth`,
`cargo clippy -p rustflix-ferrofin-api --all-targets -- -D warnings`.

### T3 — Downloads/Offline

**Objective**: download queue with bounded concurrency, `.part` files and atomic promotion,
verified range/resume, path sanitization, pause/cancel/retry, persisted job state, offline
catalog, startup reconciliation, disk accounting.

**Acceptance**: streamed writes (no full-body buffering), traversal-proof filenames, resume only
after a validated `206` + `Content-Range`, deterministic state machine tests, reconciliation
tests for missing/truncated files.

**Checks**: `cargo test -p rustflix-downloads`, `cargo clippy -p rustflix-downloads
--all-targets -- -D warnings`.

### T4 — Playback spike (time-boxed, report only)

**Objective**: bounded comparison of Rust-first desktop playback options (libmpv bindings,
GStreamer bindings) against the Dioxus native renderer: video surface integration, hw decode,
codec coverage, subtitle/track switching, seek latency, memory. Produce ADR-0003 with measured
notes and a recommendation; prototype code under `spikes/playback/` only.

**Acceptance**: ADR has validation status `proposed` unless a prototype actually ran; the report
lists what was *not* tested.

## Reporting format (every agent)

```
Task: T?  Branch: agent/?  Commit: <sha>
Files changed: <list>
Commands run: <command> -> <pass/fail + counts>
Decisions: <contract proposals, if any>
Blockers: <none | description>
Integration notes: <what coordinator must do>
```
