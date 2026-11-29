# Production Status

Updated by the coordinator at every phase transition. Facts only; evidence means a command was run
and its result recorded.

## Phase

**P0 complete, P1 complete, P2 starting.** P3/P5 work dispatched.

## Evidence of record

| Item | Value |
|---|---|
| HEAD at baseline | `8545e18` (signed, verified) |
| Workspace tests | 331 passed / 0 failed (`cargo test --workspace`, 2026-11-29) |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` clean |
| Desktop build | `cargo build -p rustflix-desktop` links |
| CI on main | run `46218288404` success; macOS job skipped by design |
| Repo | public (owner-approved), signed history, protected `main` |
| Live Ferrofin lab | v1.5.3 (`11a2854…`, sha256 verified), 72-movie ffmpeg library; `cargo test -p rustflix-app-core --test live_server -- --ignored` → 2 passed / 0 failed (2026-11-29). Measured matrix in `PLATFORM_SUPPORT.md`: 16 endpoints verified, one server defect (resume state is never persisted), one token-in-URL risk in server-supplied transcode URLs |

## Active tasks

| Task | Issue | Branch | Worktree | Owner | Gate |
|---|---|---|---|---|---|
| P3-A Ferrofin live lab | #5 | `prod/ferrofin-lab` | `.agent-worktrees/prod-ferrofin-lab` | API agent | live compatibility matrix + tests run against v1.5.3 |
| P3-B playback engine + fixtures | #6 | `prod/playback-engine` | `.agent-worktrees/prod-playback` | playback agent | adapter compiles, capability probe, ADR evidence, licensing decision recorded |
| P5-A test harness | #7 | `prod/test-harness` | `.agent-worktrees/prod-test-harness` | platform agent | query-aware mock + fault injection + tests |

## Coordinator work in flight

| Task | Issue | Branch | State |
|---|---|---|---|
| P6 security/supply-chain gates | #8 | `ci/security-gates` | PR open, gates being exercised in CI |

## Blockers

- **Owner decision required (P3-B):** libmpv is GPLv2+ by default. Shipping it makes the distributed
  binary GPL. Options: (a) ship an LGPL `-Dgpl=false` libmpv build, (b) accept GPL, (c) fund a
  different engine. Until decided, the engine adapter must stay behind a non-default cargo feature
  and must not be advertised as supported.
- GitHub Projects board creation requires the `project` token scope (not granted to `gh` here):
  **owner action**. Issues and milestones are populated instead.
- macOS CI runner allocation has not been re-tested since the repository became public; re-enable
  `ENABLE_MACOS_CI` only after a run proves the runner is assigned.

## Next actions

1. Land P3-A/P3-B/P5-A evidence; review and merge in that order (API first, then harness, then engine).
2. Start P6 security gates (cargo-audit/deny, secret scan, SBOM, pinned actions) as coordinator work.
3. Re-evaluate macOS CI availability on the now-public repository.
4. Decide keyboard-input approach from the P3-B renderer findings; only then schedule the
   accessibility pass.
