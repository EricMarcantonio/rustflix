# Contributing

Rust-first project. No Electron, Node application runtime, or WebView-first architecture.

## Before you start

- Read `docs/ARCHITECTURE.md` (crate boundaries) and `docs/production/QUALITY_GATES.md`.
- Work is tracked as GitHub issues. Open or claim an issue before sending a PR; a PR without an issue
  needs a paragraph explaining why.
- Small, reviewable commits with conventional subjects (`feat:`, `fix:`, `refactor:`, `test:`,
  `docs:`, `ci:`, `chore:`). Commits must be **signed** — `main` rejects unsigned pushes.

## Local checks (scoped, 16 GB machine)

```bash
cargo fmt --all -- --check
CARGO_BUILD_JOBS=2 cargo clippy -p <crate> --all-targets -- -D warnings
CARGO_BUILD_JOBS=2 cargo test -p <crate>
```

The coordinator runs the workspace-wide gates at integration time. Use `CARGO_BUILD_JOBS=2` and a
shared `target/`; do not run parallel full-workspace builds.

## Boundaries

- `crates/domain` is the shared contract; propose changes to the coordinator rather than editing it
  in a feature branch.
- UI code never performs HTTP, filesystem or playback work directly.
- New dependencies need a stated reason (compile time, binary size, licence, maintenance).

## Reporting

A PR must state: what changed, why, the commands run with their results, behaviour a reviewer must
verify manually, and any platform limitation. Claims without commands are treated as unverified.
