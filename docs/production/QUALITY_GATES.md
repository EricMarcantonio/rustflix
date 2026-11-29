# Quality Gates

Three gates. A gate is passed only with recorded commands/results; "works on my machine" is not
evidence. Gates are enforced by `main` protection plus the checklist below.

## 1. Merge gate (every PR)

- [ ] Scope matches the linked issue; no unrelated files.
- [ ] `cargo fmt --all -- --check` clean.
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` clean (or the crate set the PR touches,
      plus the workspace before merge).
- [ ] `cargo test --workspace` green; new/changed behaviour has tests.
- [ ] No new `unwrap`/`expect`/panic on non-test paths; errors are typed and actionable.
- [ ] No secret, token, personal path or server URL-with-query added to code, logs or docs.
- [ ] Public API changes are listed in the PR body with their rationale.
- [ ] Commits are signed (enforced: `required_signatures`), conventional subject, small and logical.
- [ ] CI green on the PR's merge commit.
- [ ] Docs updated when behaviour, platform support or guarantees change.

Reviewer: the coordinator or an agent that did not write the change. Self-approval is recorded as
such and is a risk, not a substitute.

## 2. Feature gate (a user-visible capability is "supported")

- [ ] Acceptance criteria from the issue met and demonstrated (test or recorded manual run).
- [ ] Error, loading, empty and offline states exist for the feature.
- [ ] Platform limitation stated in `docs/production/PLATFORM_SUPPORT.md` and surfaced in the UI where
      the user can hit it.
- [ ] No silent fallback that changes meaning (e.g. transcode claimed as direct play).
- [ ] Security review for anything touching URLs, paths, tokens, downloaded files, subtitles or
      metadata.
- [ ] At least one regression test for a fixed defect.

## 3. Release gate (a build is a release candidate)

- [ ] Release-blocking journeys in `TEST_STRATEGY.md` §5 pass for each claimed platform, or are
      recorded as owner-accepted exceptions.
- [ ] `cargo audit` and `cargo deny` clean of unmitigated critical/high findings.
- [ ] Secret scan clean over history and artifacts.
- [ ] SBOM + checksums generated; signatures where credentials exist.
- [ ] Changelog reviewed by a human; version follows `RELEASE_PROCESS.md`.
- [ ] Upgrade from the previous release tested with preserved profiles, settings and downloads.
- [ ] Rollback path documented and exercised at least once on paper.
- [ ] Owner approval recorded before publishing (not before drafting).

## Warning policy

`clippy -D warnings` for our crates. Third-party future-incompatibility notes are recorded, not
silenced; if one becomes actionable, pin or replace the dependency. Test-only code may use
`expect` with a message that explains the invariant.
