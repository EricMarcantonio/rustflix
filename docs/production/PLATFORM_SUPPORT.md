# Platform Support (production)

Evidence levels, used literally:

- **E0** — not attempted.
- **E1** — compiles (`cargo check`/`build`) on the target.
- **E2** — automated tests run on the target in CI.
- **E3** — a human ran the app on the target and executed the manual journey list.
- **E4** — release artifact installed and the release-blocking journeys passed, including playback.

| Platform | Build | Tests | Runtime | Playback | Level | Notes |
|---|---|---|---|---|---|---|
| macOS arm64 (dev host) | yes | local | manual, limited | **none in the app**; engine adapter measured headless | E1 | primary development target. `crates/playback-desktop` (feature `libmpv`, off by default) compiles, links against mpv 0.42.0 and played the generated fixtures headless to EOF; nothing is presented in the app window and licensing is open (ADR-0012), so playback is still not supported |
| Linux x86_64 | CI | core crates in CI | none | none | E2 | UI excluded from Linux CI (`dioxus-native` needs a GPU context); the playback adapter is not in the workspace yet and its `libmpv` feature is never built in CI |
| Windows x86_64 | target installed | none | none | none | E0/E1 | cross-check not in CI |
| Android / Android TV | no | no | no | no | E0 | not started |
| iOS / iPadOS | no | no | no | no | E0 | not started |

Additional rules:

- A platform may not be advertised in README or release notes above its level.
- "It compiles" is E1 and must never be described as supported.
- TV/focus claims require an input-path proof on the renderer; that proof does not exist yet.
- Playback support is per codec/container, not per platform: the engine capability probe and the
  measured matrix live in `docs/ADR/0003-playback-engine.md` and are surfaced in the UI.

## Backend compatibility

| Server | Version | Status |
|---|---|---|
| Ferrofin | **v1.5.3** (pinned for the lab) | **live-verified 2026-11-29** — matrix below; 2 live tests green |
| Ferrofin | ≥ v1.6.0 / `:latest` | unverified; the pin is deliberate (ADR-0010) |
| Jellyfin | 10.11.x / 12.x API contract | contract-level only; no live run |
| Older Jellyfin (pre-10.11 route style) | 10.8-era `/Users/{id}/…` aliases | not needed: Ferrofin v1.5.3 serves them too (see row 4) |

## Ferrofin v1.5.3 compatibility matrix (measured)

### The build that was measured

| Item | Value |
|---|---|
| Server | Ferrofin **v1.5.3**, `ferrofin-v1.5.3-aarch64-apple-darwin.tar.gz` |
| sha256 (verified with `shasum -a 256 -c` against the published `.sha256`) | `11a28545566387705f610a1cc6614d233d8d9f9cbe38234b366dfbab43251db9` |
| Launch | native macOS binary, not Docker: `ferrofin-server --data-dir .lab/data --bind 127.0.0.1 --port 8096`, fresh data directory, `FERROFIN_ADMIN_PASSWORD` seeded from a generated secret |
| Version it reports | `ProductName: "Jellyfin Server"`, `Version: "12.4.0"` (`GET /System/Info/Public`) — the Jellyfin compatibility version, **not** the Ferrofin release |
| Library | 72 movies from ffmpeg fixtures (`scripts/lab/make-media.sh`): H.264/AAC MP4 + external SRT + `poster.jpg`, HEVC/AAC MKV, 70 one-second fillers for paging |
| Client under test | `crates/app-core/tests/live_server.rs`, run with `-- --ignored` |
| Host | macOS arm64, 16 GiB; ffmpeg 9.0.2; Docker available but **not used** (no Linux parity run yet) |
| Reproduce | `scripts/lab/start.sh && scripts/lab/seed.sh`, then `set -a; . .lab/credentials.env; . .lab/seed.env; set +a` |

### Endpoint → expectation → observed

| # | Endpoint | Contract expectation | Observed on v1.5.3 | Difference | Mitigation / status |
|---|---|---|---|---|---|
| 1 | `GET /System/Info/Public` | Unauthenticated product/version/server id; `StartupWizardCompleted` | 200; `ProductName` "Jellyfin Server", `Version` "12.4.0", `Id`, `LocalAddress`, `StartupWizardCompleted: true` | The reported version is the Jellyfin compat level, not `v1.5.3`; `ServerName` is the host name | Verified. Never version-gate features on this value; record the release separately (lab `PROVENANCE.txt`) |
| 2 | `GET /System/Ping` | 200, empty body | 200, 17-byte body | Body is not empty; only reachability is contractual | Verified — `ping_ok` treats any 2xx as success |
| 3 | `POST /Users/AuthenticateByName` | 200 with `AccessToken`, `User.Id`, `ServerId`; 401 on bad credentials | 200 as documented | **A second successful login for the same user from the same `DeviceId` revokes the earlier token** (old token → 401, new → 200). Two *different* `DeviceId`s coexist | Verified. One token per installation: `DeviceId` is persisted per app-data dir; a 401 maps to `ApiError::Unauthorized` → `AppError::requires_reauthentication()` ("Your session has expired. Sign in again."). Two live clients sharing an identity will fight; the lab scripts log in once per run. Re-auth after a 401 is **not** exercised end-to-end |
| 4 | `GET /UserViews?userId=…` and the 10.8 alias `GET /Users/{userId}/Views` | Modern route returns `BaseItemDtoQueryResult` of `CollectionFolder`s with `CollectionType` | 200; one view `Movies` / `movies`; **the legacy alias answers 200 with the identical view set** | The client's `endpoints` module docs claim Ferrofin returns 404 for the 10.8 aliases. That is **wrong for v1.5.3**: `/Users/{id}/Views`, `/Items`, `/Items/Latest`, `/Items/Resume`, `/Items/{itemId}` all answer 200 | Verified by test. `RouteStyle::Legacy` is usable against Ferrofin; the docs in `crates/ferrofin-api` need correcting (reported, not edited — outside this task's scope) |
| 5 | `GET /Items?userId&parentId&includeItemTypes&recursive&sortBy&sortOrder&startIndex&limit` | Server-side paging; `TotalRecordCount` and echoed `StartIndex` | 200; page 0 = 60 items of 72, page 60 = 12 items, `StartIndex` echo = 60, no id overlap | None | Verified by test (`PAGE_SIZE` = 60) |
| 6 | `GET /Items/Latest?userId&parentId&limit` | Bare JSON array of newest items | 200, bare array, `limit` honoured | None | Verified by test |
| 7 | `GET /UserItems/Resume?userId&startIndex&limit` | Envelope of resumable items (`PlaybackPositionTicks > 0`, not played) | 200 envelope, **always empty**. `POST /Sessions/Playing` and `/Sessions/Playing/Progress` answer 204 but leave `PlaybackPositionTicks` at 0; once reported progress passes **5 %** of runtime the item flips to `Played: true` | **Server defect (measured):** reported progress is never stored, and the "finished" threshold behaves like `MinResumePct` (5 %) instead of `MaxResumePct` (~90 %). Measured: 1/3/4 % → `Played false`, position 0; 6/50/95 % → `Played true`, position 0; resume row empty in every case | No client-side mitigation exists. The Continue Watching rail renders empty against v1.5.3 and resume always restarts. Worth a Ferrofin issue. Session reporting verified only this far |
| 8 | `GET /Items?userId&searchTerm&includeItemTypes&sortBy&sortOrder` | `searchTerm` matches names case-insensitively | 200, finds `Alpha Lab Movie (2021)` | None | Verified by test |
| 9 | `GET /Items/{itemId}?userId` | Item with `MediaSources` + `MediaStreams` | 200; 1 source, streams `Video/h264`, `Audio/aac`, `Subtitle/subrip` (the external `.srt` is picked up), `RunTimeTicks` exact (600 000 000 = 60 s), `ImageTags.Primary` present | `MediaSources` arrives **without** the client asking for `fields=MediaSources,MediaStreams` (the client does not send `fields`; its doc comment says it does) | Verified by test. Doc/behaviour mismatch in `crates/ferrofin-api` (reported) |
| 10 | `POST /Items/{itemId}/PlaybackInfo` | `MediaSources` with per-source `SupportsDirectPlay/DirectStream/Transcoding`, `PlaySessionId` | 200; 1 source (`container: mp4`, `Size: 204505`), `PlaySessionId` present. With **no** `DeviceProfile` in the request the server answers **all three flags `true`** | Permissive default: the flags are supposed to be derived from the request's `DeviceProfile`, which `PlaybackInfoQuery` does not send. Consequence: `DirectPlay` is reachable, `TranscodingUrl` is `None` so the `Transcode` branch of `select_source_plan` is unreachable, `DirectStream` is reachable and works (row 14) | Verified by test: `prepare_playback` returns a **DirectPlay** plan for the seeded MP4 with matching `EngineCapabilities`. Re-measure if the client starts sending a profile |
| 11 | `GET /Items/{itemId}/Images/Primary/{index}?tag&maxWidth` | 200 `image/jpeg`, anonymous, `tag` makes the URL immutable | 200 `image/jpeg` 280x420, served **without** an `Authorization` header; a **wrong/unknown `tag` is still 200** with the current bytes | `tag` is not enforced as an immutable-version check | Verified by test (fetches with and without a token). Keep sending `tag` for cache keying, but never rely on a `404`/`400` for invalidation. `Images/Backdrop` → 404 without a backdrop fixture: **unverified** |
| 12 | `GET /Items/{itemId}/Download` | Token required; byte-exact body; `Range` → 206 | 200 `video/mp4`, 204 505 bytes (exactly `Size` from row 10); **401 without a token**; `Range: bytes=0-99` → 206 + `Content-Range`, 100 bytes; `HEAD` → 200 | None | Verified by test — this is the shape the download queue's validated-206 logic needs |
| 13 | `GET /Videos/{itemId}/stream?static=true&mediaSourceId&playSessionId` | Static direct play; body is the file | 200 `video/mp4`, 204 505 bytes, byte-exact, also served **anonymously** | Static streaming needs no token | Verified by test |
| 14 | `GET /Videos/{itemId}/stream.{container}?static=false&…` | DirectStream (remux) is served | 200, remuxed body (201 527 bytes vs 204 505 source) | None | Verified by test — the `DirectStream` branch works against a real server |
| 15 | `POST /Sessions/Playing`, `/Sessions/Playing/Progress`, `/Sessions/Playing/Stopped` | 204 accepted; position persisted, session matched by `PlaySessionId` | 204 accepted; item is marked played above 5 % progress; position stays 0 | Same defect as row 7 | Verified that the calls are accepted and attributed to the user/device in the server log; the *effect* is broken |
| 16 | Server-supplied `TranscodingUrl` (only produced when a `DeviceProfile` with `TranscodingProfiles` is sent — the client never sends one) | Root-relative URL to the transcode | `…/videos/{dashed-id}/master.m3u8?…&ApiKey=<token>&…` — HLS, lowercase `/videos/` prefix, **access token in the query string** | Two differences: (a) version-sensitive path style, (b) the server leaks the token into a URL | Observed and recorded; `Transcode` is unreachable from the client today. **Hardening task for `crates/ferrofin-api`:** redact or drop `ApiKey` from server-supplied URLs and never log them (`resolve_url` currently passes them through, and `HttpRequestTarget`/`PreparedPlayback` would print them) |

### Item identity

Ferrofin indexes both the 32-character undashed GUID (`83913a402de475c9b0817f209daffa8d`) and the
dashed form (`83913a40-2de4-75c9-b081-7f209daffa8d`) in every path segment tested — items, images,
downloads. The client stores whatever the server returned verbatim, which is safe here; a cache
keyed on one form and a URL built from the other still resolves.

### Explicitly unimplemented, wrong or unverified

- **Resume / continue-watching (row 7, 15)** — the endpoint exists but cannot return an item on
  this release. This is the one measured *defect*, not a difference for us to adapt to.
- **Transcode playback (row 16)** — not reachable from the client (no `DeviceProfile`), not played
  end-to-end, and the URL carries the token. Untested beyond URL shape.
- **`POST /Sessions/Capabilities/Full`** — accepts both the flat Jellyfin body and a wrapped
  `{"capabilities": …}` body (204 either way), after which `GET /Sessions` still reports empty
  capability lists. The client never calls it: **unverified, unused**.
- **Favorites / played toggles** (`POST /UserFavoriteItems/{id}`, `POST|DELETE /UserPlayedItems/{id}`)
  — `DELETE /UserPlayedItems` answered 200 in probing; favorites were not exercised by the live
  tests: **partially verified**.
- **Series/season/episode browsing, `Items/{id}/SpecialFeatures`** — no series fixtures in the lab:
  **unverified against a live server** (unit/mock tests only).
- **Backdrop artwork** — no backdrop fixture: 404 observed, contract behaviour **unverified**.
- **Token restore after an app restart** (`AppCore::restore`) — **unverified** live.
- **Linux parity** — `ghcr.io/mangoleaf/ferrofin` was not run; Docker is available on this host.
  Everything above was measured on the macOS arm64 binary only.
- **Route style** — `RouteStyle::Legacy` works on v1.5.3 (row 4); the pinned client docs saying it
  returns 404 are stale.

## Local data locations

`RUSTFLIX_DATA_DIR` overrides; otherwise `~/Library/Application Support/rustflix` (macOS),
`$XDG_DATA_HOME/rustflix` (Linux), `%APPDATA%\rustflix` (Windows). Downloads and artwork cache are
separate directories so each can be cleared independently. Credentials are owner-only files today;
an OS keychain backend is planned behind the same trait (ADR-0006).
