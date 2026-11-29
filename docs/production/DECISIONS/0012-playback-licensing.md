# ADR-0012: Playback engine licensing (decision required)

Status: **proposed — blocked on owner decision**

## Context

`docs/ADR/0003-playback-engine.md` selects libmpv for desktop (broad codec coverage, hardware
decode, track/subtitle switching) with platform engines on mobile. libmpv built with default
features is **GPLv2+**; RustFlix ships MIT. Linking a GPL libmpv into the binary makes the distributed
binary GPL. This was recorded during the playback spike but no decision has been taken.

## Options

1. **LGPL libmpv** (`-Dgpl=false`): keeps MIT for RustFlix, loses GPL-only features, requires
   building and shipping libmpv for each platform, and must be verified to still decode the target
   codec matrix.
2. **Accept GPL** for the desktop binary: simplest technically; changes the project licence
   obligations and must be reflected in LICENSE/NOTICE and the README.
3. **Alternative engine** (GStreamer, LGPL): more system dependencies, plugin matrix risk, higher
   memory; mobile still needs platform engines.
4. **Defer desktop playback** until an engine with acceptable licensing is proven.

## Decision

**Not decided.** Until the owner chooses, the engine adapter lives behind a non-default cargo feature
and is never described as supported in README, releases or platform docs.

## Consequences

- Playback work (P3-B) can produce a compiling adapter and measured spike evidence without committing
  the project to a licence position.
- No release candidate may include a GPL-linked engine without an owner decision recorded here.
- The decision must state: chosen option, who accepted the licence consequence, and what the shipped
  artifact's licence text says.
