# Playback

Ownership: `crates/playback-core` owns the state machine, queue, resume position and server
session reporting. Engines own decoding/output only. Engine selection is recorded in
`docs/ADR/0003-playback-engine.md`.

## Flow

1. `GET /Items/{itemId}/PlaybackInfo` (POST variant when overriding profiles) returns
   `MediaSources` with `DirectStreamUrl`, `TranscodingUrl`, container/bitrate and stream lists.
2. `playback-core` intersects the engine's `EngineCapabilities` with each `MediaSource`:
   - container + codecs supported and no forced transcode → **Direct Play** (original file URL,
     `static=true` when served as a static file);
   - container unsupported, streams supported → **Direct Stream** (remux URL from the server);
   - otherwise → **Transcode** (`/videos/{id}/master.m3u8` or the returned `TranscodingUrl`).
3. The chosen mode, `MediaSourceId`, audio index and subtitle index are sent to the engine.
   Stream URLs are never constructed by hand apart from documented, parameterised endpoints.
4. `POST /Sessions/Playing` → periodic `/Sessions/Playing/Progress` → `/Sessions/Playing/Stopped`
   with position ticks. Session reporting is best-effort and never blocks the UI; failures are
   surfaced as warnings, not fatal playback errors.
5. Stopping persists the resume position locally (offline) and to the server (when online).

## Offline

`PlaybackSource::Offline` skips every network call. Local resume state is stored in SQLite and
reconciled to the server only when connectivity returns and the server has no newer position.

## Subtitle handling

External subtitle files are untrusted data: size-capped, decoded by the engine, never rendered
as HTML, never executed. Burned-in subtitles require transcoding (documented limitation).

## Unverified

Everything above is contract-level until M4 records a real playback run in `STATUS.md`.

## Licensing note (from ADR-0003)

A default libmpv build is **GPLv2+**, which is incompatible with this project's MIT licence for
distribution. Any shipped desktop engine must either use an LGPL `-Dgpl=false` libmpv build (which
drops GPL-only features) or choose a differently licensed engine. This decision is **open** and
blocks engine implementation; it is recorded here so the constraint is not discovered at release
time.
