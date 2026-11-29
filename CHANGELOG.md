# Changelog

All notable changes to RustFlix. Format follows Keep a Changelog; versions follow
`docs/production/RELEASE_PROCESS.md`.

## [Unreleased]

### Added
- Production baseline, roadmap, quality gates, test strategy, release process, security plan, risk
  register and agent operations under `docs/production/`.
- Live Ferrofin test lab design (pinned v1.5.3) and playback licensing ADR (decision pending).

### Changed
- CI uses cached Rust builds (`Swatinem/rust-cache`) with superseded-run cancellation; the macOS job
  is gated on runner availability.

### Fixed
- Partial downloads were not flushed before an error was reported, so a failed transfer could leave a
  truncated `.part` and break resume.
- Offline deletion accepted paths with `..` that escaped the download directory.
- Session activation could panic or silently no-op on a contended lock.
- Transport errors could echo the request URL (including query terms) into error details.

## [0.1.0] - 2026-11-28

### Added
- Workspace: domain, Jellyfin-compatible API client, auth, SQLite storage, downloads, playback
  controller, app-core use cases, Dioxus native desktop shell.
- Connect/auth, libraries, home rows, search, details, downloads/offline catalogue, player screen.
