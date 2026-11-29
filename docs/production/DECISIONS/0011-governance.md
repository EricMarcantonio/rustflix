# ADR-0011: Production governance rides on the existing docs and protected main

Status: **accepted**

## Context

The repository already has `docs/ARCHITECTURE.md`, ADRs 0001–0009, `docs/STATUS.md`,
`docs/AGENT_TASKS.md` and a protected `main` (signed commits, two required CI checks). A second,
parallel governance system would duplicate truth and drift.

## Decision

- `docs/production/` holds the *production* view: baseline, roadmap, status, gates, test strategy,
  release process, platform support, security plan, agent operations, risk register, and the
  readiness report.
- Existing project docs remain authoritative for architecture, per-subsystem contracts and historical
  checkpoints. Production docs link to them instead of copying them.
- ADRs are numbered continuously: `docs/ADR/0001–0009` (design) and
  `docs/production/DECISIONS/0010+` (production). No renumbering, no duplicates.
- `main` protection is the enforcement mechanism for the merge gate: signed commits, required checks,
  no force-push, no deletion. Review requirement is left off until a second maintainer exists (owner
  action; recorded as risk R11).
- Issues + milestones are the task system; markdown status is a summary, not a backlog.

## Consequences

- One source of truth per question: "how does X work" → existing docs; "is X production ready" →
  production docs.
- Historical `docs/STATUS.md` checkpoints stay valid and are not rewritten.
- Adding a production process means adding an ADR here, so the reason survives.
