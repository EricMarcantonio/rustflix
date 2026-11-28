# Status Ledger

Updated by the coordinator at every meaningful handoff. "Verified" means the command was run
and passed on the recorded host — never an assumption.

## Environment baseline (recorded 2026-11-28)

| Item | Value |
|---|---|
| Host | macOS 27.2.1, arm64 (Apple M-series), 16 GiB RAM |
| Rust | `rustc 1.99.1` / `cargo 1.99.1`, toolchain `stable-aarch64-apple-darwin` |
| Git / gh | git 2.54.0; gh 2.104.0, authenticated as `EricMarcantonio` (SSH protocol) |
| Free disk | ~51 GiB |
| Build policy | `CARGO_BUILD_JOBS=2`, `.cargo/config.toml` jobs = 2, one heavy build at a time |
| Repo | private `github.com/EricMarcantonio/rustflix`, default branch `main` |

## Milestone ledger

| Milestone | State | Evidence |
|---|---|---|
| M0 workspace foundation | in progress | see Integration checkpoints below |
| M1 Ferrofin connect/auth | pending | — |
| M2 browse libraries/media | pending | — |
| M3 home + visual polish | pending | — |
| M4 playback proof | pending (spike dispatched) | — |
| M5 downloads/offline | pending | — |
| M6 cross-platform input | pending | — |
| M7 release candidate | pending | — |

## Task board snapshot

| Task | Branch | Worktree | Status | Last commit | Checks | Blockers | Next |
|---|---|---|---|---|---|---|---|
| Coordinator | `main` | `RustFlix/` | active | bootstrap | pending | — | shared contracts, domain + app-core |
| T1 UI/Foundation | `agent/ui-foundation` | `.agent-worktrees/ui-foundation` | dispatched | — | — | — | shell + components |
| T2 API/Auth | `agent/api-auth` | `.agent-worktrees/api-auth` | dispatched | — | — | — | endpoints + client |
| T3 Downloads | `agent/downloads` | `.agent-worktrees/downloads` | dispatched | — | — | — | queue + transfer |
| T4 Playback spike | `agent/playback-spike` | `.agent-worktrees/playback-spike` | dispatched | — | — | — | ADR-0003 |

## Integration checkpoints

_(append; include exact commands and outcomes)_

## Known limitations / gaps

- Native Dioxus renderer (`dioxus-native`/blitz) is pre-1.0 upstream; UI behaviour must be
  re-verified per renderer upgrade (ADR-0001).
- OS keychain integration is abstracted but only the owner-only file fallback is implemented so
  far (ADR-0006).
- No live Ferrofin server available on this host yet; API behaviour is validated against mocks
  and the documented Jellyfin contract until one is provisioned.
