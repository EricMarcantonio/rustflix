# Production Roadmap

Derived from `docs/production/BASELINE.md`. Each phase has an exit gate; a phase is only closed
when the gate evidence is linked from `docs/production/STATUS.md` and the tracking issue.

Live TV, music, casting, SyncPlay and plugins are out of scope and are not dependencies of any
phase below.

| Phase | Scope | Exit gate |
|---|---|---|
| **P0 Discovery** | Baseline report, environment inventory, risk list | `BASELINE.md` exists with command-backed evidence; no user work lost |
| **P1 Governance** | This document set, issues/milestones, labels, templates, CODEOWNERS, branch rules | Roadmap + status + gates + test strategy published; issues created; `main` protected (signatures + CI checks already on) |
| **P2 Agent model** | Worktree/branch protocol, ownership map, dispatch records | `AGENT_OPERATIONS.md` published; first three tasks dispatched in isolated worktrees |
| **P3 Architecture + playback proof** | Live Ferrofin compatibility lab; playback engine decision with measurements | Compatibility matrix recorded; ADR-0003 evidence table filled; engine adapter compiles; unsupported combinations listed |
| **P4 Core product** | Close the gaps in BASELINE §3: live API behaviour, season tree verified, keyboard/D-pad path, settings, offline progress sync | Release-blocking journeys (TEST_STRATEGY §5) pass or are explicitly deferred by the owner |
| **P5 Test lab** | Ferrofin fixtures, media fixtures, fault injection, query-aware mock, CI test jobs | Lab starts from a clean checkout with one documented command; regression suite covers journeys 1–10 |
| **P6 Security + supply chain** | Threat model controls, cargo-audit/deny, secret scanning, SBOM, pinned actions, licence notices | Gates active in CI; no untriaged critical/high advisory; SBOM generated for a build |
| **P7 CI + packaging** | Platform compile matrix, Linux/macOS packaging, install docs | Artifacts build in clean CI, install and launch on each claimed platform |
| **P8 Release candidate** | Tag, changelog, checksums, signatures where available, draft GitHub Release | Draft release installs and upgrades from the previous version; owner approval only for publishing |
| **P9 Maintenance** | Diagnostics bundle, support policy, dependency cadence, rollback | Support runbook + policies published; first triage cycle completed |
| **P10 Sign-off** | `PRODUCTION_READINESS_REPORT.md` | Every gate pass / explicit owner-accepted exception |

## Current position

P0 and P1 are complete (this commit). P2 starts with three dispatched tasks:

1. **P3-A — Ferrofin live lab** (API compatibility + download/resume against a real server).
2. **P3-B — Playback engine adapter + media fixtures** (licensing decision recorded, not assumed).
3. **P5-A — Query-aware test harness** (mock server + fault injection).

## Ordering rules

- No packaging or release work before P3 evidence: a client that cannot play media is not a
  release candidate.
- Security gates (P6) may start in parallel with P4 because they are cheap and non-conflicting; they
  must be green before any release branch is cut.
- Keyboard/D-pad work depends on the renderer investigation in P3-B; do not promise TV support
  before that evidence exists.

## Definition of done (applies to every phase item)

Mirrors the mandate: acceptance criteria met, scoped fmt/clippy/tests run and reported, security and
privacy reviewed, docs/platform claims updated, coordinator reviewed the diff, CI green on the
integrated commit, issue and status updated.
