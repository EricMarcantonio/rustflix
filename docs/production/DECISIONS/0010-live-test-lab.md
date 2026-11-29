# ADR-0010: Live compatibility lab uses a pinned Ferrofin release, not server internals

Status: **accepted**

## Context

Every API behaviour in RustFlix is currently validated against a loopback mock that matches on path
only, plus the documented Jellyfin contract. Two risks follow: the client may be wrong about Ferrofin
in ways the contract does not describe, and paging/playback-info/resume logic cannot be exercised at
all. Ferrofin publishes `ferrofin-v1.5.3-aarch64-apple-darwin.tar.gz` with a sha256, and a container
image (`ghcr.io/mangoleaf/ferrofin`).

## Decision

- The lab runs **Ferrofin v1.5.3**, pinned by version and verified by sha256, in `.lab/` (gitignored):
  native macOS binary by default (fast on this host), Docker image as the documented alternative for
  Linux parity and CI.
- The client talks to it only over HTTP. No Ferrofin crate, source, or internal type is linked or
  vendored.
- The lab seeds a deterministic user and library with ffmpeg-generated media fixtures
  (`scripts/lab/`), never copyrighted media.
- Test credentials are generated per run, stored only in `.lab/`, and never committed.
- Compatibility results are recorded in `docs/production/PLATFORM_SUPPORT.md` and in the engine ADR,
  as measured facts with the server version attached.

## Consequences

- Closes the "unknown API drift" risk cheaply and repeatably.
- Pinning the server means a future Ferrofin release can break the lab deliberately, not silently:
  bumping the pin is a reviewed change.
- The lab is not a production server: it holds no user data and is safe to delete.
