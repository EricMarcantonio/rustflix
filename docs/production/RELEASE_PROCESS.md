# Release Process

## Versioning

Semantic versioning on the `0.y.z` line until the first production release; the public API here is
the on-disk database schema and the config format, not Rust APIs. Breaking data migrations require a
minor bump and a tested upgrade path.

## Branching and tags

- `main` is protected, signed, CI-gated, integration branch.
- Work happens on `prod/<task>` or `fix/<subject>` branches through PRs.
- A release is cut from a signed commit on `main`: tag `vX.Y.Z` (annotated, signed), never from a
  branch tip that has not passed CI.
- Release branches only if a hotfix must diverge; merge back to `main` afterwards.

## Release candidate checklist

1. `docs/production/QUALITY_GATES.md` §3 all green, evidence linked.
2. CHANGELOG updated from merged PRs; entries verified by a human against the diff.
3. Version bumped in the workspace and the app; `Cargo.lock` committed.
4. Clean-environment build (`cargo build --release --locked`) on each claimed platform.
5. Artifacts: `.app`/`.dmg`, `.deb` or `.AppImage`, `.msi`/`.exe` — only for platforms with runtime
   evidence.
6. Checksums (sha256) + SBOM (`cargo sbom`/`cargo cyclonedx`) attached.
7. Signatures where credentials exist (macOS codesign + notarization, Windows Authenticode). With no
   credentials: ship unsigned with a documented warning, never pretend it is signed.
8. Install the artifact in a clean user account; run journeys 1–10 of TEST_STRATEGY.
9. Upgrade test from the previous release; verify profiles, settings and downloads survive.
10. Draft GitHub Release with notes, artifacts, checksums and known issues. **Stop.**

## Publishing

Publishing a production release, submitting to a store, or buying signing credentials requires
explicit owner approval. Draft creation and RC artifacts are allowed without it.

## Rollback

- Keep the previous release's artifacts and checksums available.
- A release that fails post-publish smoke tests is marked "pre-release" or withdrawn from latest;
  the GitHub Release stays for forensics.
- Data migrations must be forward-compatible for one release (expand/contract), so a rollback does
  not strand a user's database.
- Hotfix: branch from the tag, apply the minimal fix, sign, run the RC checklist, publish as patch.

## Update mechanism

Decision deferred until P7. If desktop auto-update is added it must verify signatures, use TLS,
stage atomically, support rollback, and be documented in `DECISIONS/`. The default plan is a
documented manual update (download, replace, data preserved) and store-managed updates on mobile.
