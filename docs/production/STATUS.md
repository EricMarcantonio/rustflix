# Production Status

Updated by the coordinator at every phase transition. Facts only; evidence means a command was run
and its result recorded.

## Phase

**P0, P1 complete. P2 complete (3 tasks dispatched, all landed). P3 has evidence; P5-A merged.**
Security gates (P6) are live in CI.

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
| P3-A Ferrofin live lab | #5 | merged (PR #13) | — | API agent | **done**: v1.5.3 measured, compatibility matrix in PLATFORM_SUPPORT |
| P3-B playback engine + fixtures | #6 | merged (PR #12) | — | playback agent | **done (E1)**: adapter + fixtures; real playback measured with `vo=null`; licensing open (ADR-0012) |
| P5-A test harness | #7 | merged (PR #11) | — | platform agent | **done**: query-aware mock, fault injection, 357 tests |
| P6 security gates | #8 | merged (PR #9) | — | coordinator | **done**: audit/deny/licence/secret/SBOM + SHA-pinned actions |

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

## Evidence added in P3 (2026-11-29)

- **Live server**: Ferrofin **v1.5.3** (aarch64 macOS, sha256
  `11a28545…25db9`, self-reports `12.4.0` / "Jellyfin Server"), launched by `scripts/lab/`.
  Verified: info, ping, login, views, paging (60/72 with echoed `startIndex`), latest, search,
  details, **DirectPlay plan**, static stream byte-exact, **DirectStream remux**, artwork,
  token-gated download with `206`/`Content-Range`.
- **Server differences found** (see issue #14): progress not persisted → Continue Watching empty
  (#15); transcode URLs carry `ApiKey`; legacy `/Users/{id}/…` aliases *are* served; image `tag`
  not enforced; no `DeviceProfile`; second login with the same `DeviceId` revokes the first token.
- **Playback**: `crates/playback-desktop` merged (workspace member), libmpv **feature off by
  default**. Measured through the adapter with `vo=null`: play, 60 position samples, exact seek
  3.000 s, audio track switch, HEVC/MKV, VP9/WebM, MPEG-TS → Ended. Hardware decode was observed
  only with the mpv CLI, not through the adapter → playback stays **E1**.
- **Security**: `cargo audit` + `cargo deny` (advisories/bans/licences/sources), full-history
  gitleaks, CycloneDX SBOM, SHA-pinned actions; 8 advisories triaged with reasons + expiry
  (RISK R14, issue #10). `PlaybackSource` `Debug` redacts URL query and header values.

## Next actions

1. Work #14 (API/docs alignment with measured behaviour) and owner decision on #15 (Continue Watching).
2. Owner decision on ADR-0012 (libmpv licensing) before any playback claim or release candidate.
3. Re-evaluate macOS CI availability now that the repository is public.
4. Decide keyboard-input approach from the P3-B renderer findings; only then schedule the
   accessibility pass.
