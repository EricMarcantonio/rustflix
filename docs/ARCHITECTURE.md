# RustFlix Architecture

Status: **proposed/accepted per ADR** — implementation details are verified in
`docs/STATUS.md`. Nothing here is "verified" until a milestone gate records the command that
proved it.

## 1. Goals and boundaries

A single Rust codebase serving desktop (primary), mobile and TV-style targets. The client speaks
the Jellyfin-compatible HTTP contract; Ferrofin is the primary test server. Server internals are
never linked or assumed.

Hard rules:

- No Electron/Node/JS application logic, no WebView-first runtime.
- UI crates may not perform HTTP, filesystem or playback work directly.
- Domain crate is pure: no `dioxus`, no `reqwest`, no `rusqlite`, no platform APIs.
- Every long-running workflow is command/event based, not blocking UI calls.
- Platform-native bridges are small, isolated, documented (see `docs/PLATFORM_SUPPORT.md`).

## 2. Crate graph

```
apps/desktop (Dioxus, composition root)
      |
   app-core  ── use cases, orchestration, app events
   /   |    \        \
auth  api   storage  downloads   playback-core
   \   |      |        /              |
        domain  (pure types + contracts)
```

| Crate | Owns | Must not depend on |
|---|---|---|
| `domain` | ids, `MediaItem`, `MediaSource`, streams, progress, `ServerProfile`, download + playback **contract types**, capability types, `DomainError` | UI, HTTP, SQL, platform |
| `ferrofin-api` | typed HTTP client, wire models, endpoint paths, pagination, `ApiError` | UI, storage, playback engines |
| `auth` | login/logout workflow, token lifecycle, `CredentialStore` trait + file fallback | UI, storage SQL |
| `storage` | SQLite migrations, repositories, download/offline/metadata persistence, `DownloadStore` adapter | UI, HTTP |
| `downloads` | queue, resumable streamed transfer, safe paths, offline catalog, reconciliation | UI, engines |
| `playback-core` | playback state machine, queue, source selection, session reporting | UI, concrete engines |
| `app-core` | use cases, orchestration, `AppEvent`, `AppError` | Dioxus components |

## 3. Shared contracts (authoritative)

These types are **coordinator-owned**. Agents propose changes; they do not edit them.

### 3.1 Identity

```rust
pub struct ItemId(pub String);      // server item id
pub struct LibraryId(pub String);
pub struct UserId(pub String);
pub struct ServerId(pub Uuid);
pub struct JobId(pub Uuid);         // download job id
```

### 3.2 Media

`MediaKind { Movie, Series, Season, Episode, Collection, Folder, Unknown }`.
`MediaItem` carries presentation data (name, overview, year, runtime ticks, ratings, index
numbers, parent/series ids, image tags) plus `UserItemData` (`played`, `favorite`,
`playback_position_ticks`, `played_percentage`). `Ticks` = 100 ns units; helpers convert to
`Duration` in `domain::time`.

`MediaSource` carries `id`, container, `size_bytes: Option<u64>`, `bitrate`, `direct_stream`
capability flags, and `Vec<MediaStream>`; `MediaStream` carries `index`, `kind`
(Video/Audio/Subtitle), codec, language, title, default/forced/external flags, display
dimensions and channels. Playback selects `(source_id, audio_index, subtitle_index)`.

### 3.3 Errors

Each crate has one explicit error enum. `app-core::AppError` is the only error the UI knows:

```rust
AppError::{ Api(ApiError), Auth(AuthError), Storage(StorageError), Download(DownloadError),
           Playback(PlaybackError), Domain(DomainError), InvalidInput(String) }
```

No `unwrap` on network/IO paths; no silent `Ok(())` fallbacks. Errors carry a
human-readable `user_message()` and never embed tokens or passwords.

### 3.4 Playback contract

`PlaybackSource::{Remote { item_id, media_source_id, media_url }, Offline { item_id, path } }`.
`PlaybackController` exposes `async fn command(&self, PlaybackCommand)` and an event stream
(`PlaybackEvent::{StateChanged, PositionChanged, TrackChanged, Ended, Failed}`). Engines
implement `PlaybackEngine` (command sink + event source + `EngineCapabilities`). The controller
owns the state machine; engines never report server session state themselves.

### 3.5 Download contract

`DownloadJobId`, `DownloadJob`, `DownloadState` (Queued/Downloading/Paused/Completed/Failed/
Cancelled), `DownloadProgress`, `DownloadOptions`, `OfflineMediaItem`. The download manager
emits `DownloadEvent` and is the only owner of files under the app download directory.

## 4. Runtime model

- One Tokio multi-thread runtime owned by `app-core`, created by the composition root.
- UI reads state through Dioxus signals that mirror `app-core` snapshots; all mutations go
  through commands so business logic stays outside the UI.
- Long workflows (connect, load home, download, playback) report progress as events.

## 5. Data and storage

SQLite (bundled `rusqlite`) holds server profiles, libraries, cached media items, download
jobs, offline media, artwork cache index and settings. Media payloads live in an app-managed
download directory; artwork in a separate cache directory so both are independently clearable.
Credentials live in the credential store, never in SQLite.

## 6. Testing

- Unit tests per crate (`cargo test -p <crate>`).
- API tests against a local mock HTTP server (no live server required in CI).
- Integration tests in `tests/integration` gated behind `RUSTFLIX_LIVE_SERVER` for live Ferrofin.
- No mock data in production paths; fixtures are test-only.

## 7. Decisions

See `docs/ADR/`. Each ADR records context, options, decision, consequences and a validation
status (`proposed` / `accepted` / `verified`).
