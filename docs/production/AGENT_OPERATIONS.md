# Agent Operations

## Roles

| Role | Owns | Cannot |
|---|---|---|
| Coordinator/integrator | workspace manifests, `Cargo.lock`, shared contracts (`crates/domain`), CI, docs, merges, release authority | implement a feature it also approves without flagging self-review |
| Platform/build agent | CI, test lab, packaging foundations, platform abstractions | product features in `app-core`/`apps` |
| API/product agent | `crates/ferrofin-api`, `crates/auth`, live-server compatibility | UI, engine, downloads internals |
| Playback/download agent | `crates/playback-core`/engine crates, `crates/downloads` | UI screens, API client internals |
| QA/security reviewer | test design, threat model, review | being the sole implementer of what it approves |

Tasks are tracked as GitHub issues; a branch without an issue is out of process.

## Worktree lifecycle

1. Issue created with scope, acceptance criteria, dependencies, required tests, owned paths.
2. Coordinator creates `prod/<slug>` from the latest green `main` and a worktree under
   `.agent-worktrees/<slug>` (gitignored). Recorded in `docs/production/STATUS.md`.
3. Agent works only in that worktree, commits small signed commits, runs scoped gates, pushes the
   branch, opens a PR, and reports: commit SHAs, files, commands, results, limitations.
4. Coordinator reviews the diff, runs integration gates on a merge, and merges through the protected
   branch (`required_signatures` + CI checks are enforced).
5. Worktree is removed only after the branch is merged or explicitly abandoned with the reason
   recorded. Unfinished work is never deleted.

## Resource limits (16 GB machine)

- At most **3** concurrent implementation agents; add a fourth only if `vm_stat`/swap shows headroom.
- `CARGO_BUILD_JOBS=2` everywhere; shared `target/` directory to avoid duplicate dependency builds.
- One full-workspace build/test at a time; the coordinator owns the integration run.
- No `cargo clean` without a written reason; disk must stay above 10 GiB (baseline is 19 GiB).
- No emulators, VMs, large models, or media transcoding in parallel with a workspace build.

## Dispatch record template

```
Task: <issue #>  Branch: prod/<slug>  Worktree: .agent-worktrees/<slug>
Owner: <role>  Base: <sha>
Files: <owned>   Forbidden: <paths>
Acceptance: <bullets>   Tests: <commands>
Report: shas, files, commands+results, limitations, blockers
```

## Communication rules

- No agent pushes to `main`; no force-push anywhere.
- No secret values in prompts, commits, issues or reports; environment variables are never printed.
- Shared-contract changes are proposed to the coordinator, applied centrally, then agents rebase.
- If subagents are unavailable, work proceeds sequentially and the limitation is recorded — never
  simulated.
