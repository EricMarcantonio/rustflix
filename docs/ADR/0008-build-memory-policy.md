# ADR-0008: Build concurrency and memory policy

Status: **accepted**

## Context

Development happens on a 16 GB machine with 3–4 coding agents. `dioxus-native` pulls wgpu/vello;
parallel full-workspace builds would thrash memory and disk.

## Decision

- `.cargo/config.toml` sets `build.jobs = 2`; agents export `CARGO_BUILD_JOBS=2`.
- One heavy build at a time. Agents use scoped commands: `cargo check -p <crate>`,
  `cargo test -p <crate>`, `cargo fmt -p <crate> -- --check`.
- Workspace-wide gates (`cargo check --workspace`, `cargo test --workspace`, clippy across the
  workspace) run only at coordinator integration checkpoints.
- No `cargo clean` without a recorded reason; no repeated clean rebuilds.
- `[profile.dev] debug = 1` for the workspace and `debug = false` for dependencies keeps
  `target/` small.
- Each agent worktree uses the shared workspace `target/` directory only when explicitly told
  to; otherwise worktrees keep their own `target/` and builds are serialised.

## Consequences

- Slower wall-clock single builds, but stable memory footprint and no swap storms.
- Integration checkpoints cost more and are therefore batched.
