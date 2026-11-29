# Endpoints implemented by `rustflix-ferrofin-api`

Every request this crate can send, with the source that was actually consulted. Nothing in this
file is "verified" on the strength of memory: the columns say what was checked and how.

## Sources consulted

| Id | Source | What it was used for |
|---|---|---|
| S1 | [`contracts/jellyfin-openapi-10.11.8.json`](https://github.com/mangoleaf/ferrofin/blob/main/contracts/jellyfin-openapi-10.11.8.json) — "Jellyfin API 10.11.8", OpenAPI 3.0.1, 337 paths / 412 operations, captured 2026-07-22 from a live server's `/api-docs/openapi.json` | Authoritative path, parameter, request-body and schema reference for every row below. Also the route gate Ferrofin tests against. |
| S2 | [`contracts/jellyfin-openapi-12.1.0.json`](https://github.com/mangoleaf/ferrofin/blob/main/contracts/jellyfin-openapi-12.1.0.json) — "Jellyfin API 12.1.0", 294 paths / 364 operations | Cross-check: confirms the same paths/parameters used here still exist in Jellyfin 12 (12 drops `DynamicHls`, `/MusicGenres`, `/CriticReviews`, not anything this client uses). |
| S3 | [`contracts/README.md`](https://github.com/mangoleaf/ferrofin/blob/main/contracts/README.md) | Provenance of S1/S2 (S1 is the client-facing contract because Jellyfin 12 has a smaller surface) and the statement that every S1 operation is a registered Ferrofin route — an unimplemented one would answer `404`, there are no `501` stubs. |
| S4 | [`docs/UPGRADING.md`](https://github.com/mangoleaf/ferrofin/blob/main/docs/UPGRADING.md) (sections "Authenticate by header", 1.2.0 / 1.3.x notes) | Authentication mechanics: only `Authorization: MediaBrowser …` and the `ApiKey` query parameter authenticate by default; `X-Emby-Authorization`, bare `X-Emby-Token`/`X-MediaBrowser-Token` and lowercase `api_key` need `EnableLegacyAuthorization`; a failed login keeps its `401`/`403` but the body becomes `text/plain`; `static=true` stream reads stay anonymous; a `parentId` outside the user's libraries answers `403`. |
| S5 | [`docs/FEATURES.md`](https://github.com/mangoleaf/ferrofin/blob/main/docs/FEATURES.md) | Confirms the API areas used here (authentication, browse/query, images, sessions & playback, direct play) are implemented, and that direct play + HLS transcode exist server-side. |

Deliberately **not** used as a source: `https://api.jellyfin.org/openapi.json` (404 when
requested) and a raw `openapi.json` from `jellyfin/jellyfin` (404). S1/S2 are the same document
that site publishes, with recorded provenance, so they were used instead.

## Client identity and authentication headers

* Every request sends `Authorization: MediaBrowser Client="…", Device="…", DeviceId="…", Version="…"` and, when signed in, `, Token="…"` on the same line. Source: S1 (`components.securitySchemes.CustomAuthentication`, an `apiKey` in the `Authorization` header) plus S4 for the accepted scheme name.
* No request ever carries `X-Emby-Authorization`, `X-Emby-Token`, `X-MediaBrowser-Token`, or an
  `api_key`/`ApiKey` query parameter. Source: S4 (refused unless the server opts into legacy
  auth).
* The token is never placed in a URL, so no request path or query this client builds is
  secret-bearing. `HttpRequestTarget`'s `Debug` prints header *names* only, and redacts
  credential query parameters (`ApiKey`/`api_key`/`Token`/`AccessToken`) because a
  server-built `TranscodingUrl` embeds the token as `ApiKey` (S4).
* `Accept: application/json` and `Content-Type: application/json` on JSON calls. Source: S1
  (`application/json` request bodies).

## Implemented requests

Status legend: **verified** = the path, parameters and response shape were read in S1 (and S2
where noted) and the client's behaviour around it is covered by a mock-server test.
**inferred** = behaviour not stated in a source, marked where it matters.

| Purpose | Method + path | Client method | Sent query / body | Source | Status |
|---|---|---|---|---|---|
| Server identity | `GET /System/Info/Public` | `FerrofinClient::server_info`, `health` | – → `PublicSystemInfo` (`ServerName`, `Version`, `Id`, `OperatingSystem`) | S1 | verified |
| Reachability | `GET /System/Ping` | `FerrofinClient::ping`, `health` | – → `text/plain` body, ignored | S1 (`get`, response `string`) | verified |
| Sign in | `POST /Users/AuthenticateByName` | `FerrofinClient::authenticate` → `AuthSession` | body `AuthenticateUserByName {Username, Pw}` → `AuthenticationResult {AccessToken, User{Id,Name}, ServerId}` | S1 | verified |
| Libraries | `GET /UserViews` | `user_views` | `userId` → `BaseItemDtoQueryResult` (`Items`) | S1 (`/UserViews`, `userId` query) | verified |
| Browse / search | `GET /Items` | `items` → `ItemsPage` | `userId`, `parentId`, `includeItemTypes`, `recursive`, `sortBy`, `sortOrder`, `startIndex`, `limit`, `fields`, `searchTerm`, `filters`, `isFavorite`, `enableUserData` → `BaseItemDtoQueryResult` | S1 (`/Items` parameter list; `SortOrder` = `Ascending`/`Descending`; `ItemFilter` and `ItemFields` enums) | verified |
| Newest items | `GET /Items/Latest` | `latest_items` | `userId`, `parentId`, `limit` → `[BaseItemDto]` (a bare array, not a query result) | S1 | verified |
| Continue watching | `GET /UserItems/Resume` | `resume_items` → `ItemsPage` | `userId`, `startIndex`, `limit` → `BaseItemDtoQueryResult` | S1 | verified |
| Item details | `GET /Items/{itemId}` | `item` → `MediaItem` with `MediaSources`/`MediaStreams` | `userId` → `BaseItemDto` | S1 (`/Items/{itemId}` `get`, `userId` query) | verified |
| Extras | `GET /Items/{itemId}/SpecialFeatures` | `special_features` | `userId` → `[BaseItemDto]` | S1 | verified |
| Favourite | `POST` / `DELETE /UserFavoriteItems/{itemId}` | `set_favorite` | `userId` → `UserItemDataDto` | S1 | verified |
| Watched | `POST` / `DELETE /UserPlayedItems/{itemId}` | `set_played` | `userId` (optional `datePlayed`, not sent) → `UserItemDataDto` | S1 | verified |
| Playback plan | `POST /Items/{itemId}/PlaybackInfo` | `playback_info` → `PlaybackInfo` | body `PlaybackInfoDto {UserId, StartTimeTicks, MaxStreamingBitrate, AudioStreamIndex, SubtitleStreamIndex, MediaSourceId, EnableDirectPlay, EnableDirectStream, EnableTranscoding}` → `PlaybackInfoResponse {MediaSources, PlaySessionId, ErrorCode}` | S1 | verified |
| Start report | `POST /Sessions/Playing` | `report_playback_start` | body `PlaybackStartInfo {ItemId, MediaSourceId, PlaySessionId, PositionTicks, AudioStreamIndex, SubtitleStreamIndex, PlayMethod, CanSeek}` | S1 | verified |
| Progress report | `POST /Sessions/Playing/Progress` | `report_playback_progress` | body `PlaybackProgressInfo` (adds `IsPaused`, `IsMuted`) | S1 | verified |
| Stop report | `POST /Sessions/Playing/Stopped` | `report_playback_stopped` | body `PlaybackStopInfo {ItemId, MediaSourceId, PlaySessionId, PositionTicks, Failed}` | S1 | verified |
| Artwork | `GET /Items/{itemId}/Images/{imageType}/{imageIndex}` | `image_url`, `ImageRequest` | `tag`, `maxWidth`, `maxHeight`, `quality`, `format` | S1 (`ImageType` enum; `imageUrl` is anonymous — no `security`) | verified |
| Original file | `GET /Items/{itemId}/Download` | `download_target` → `HttpRequestTarget` (URL + headers only) | – | S1 (`security: CustomAuthentication[Download, DefaultAuthorization]`) | verified |
| Direct play | `GET /Videos/{itemId}/stream` | `stream_target(.., PlaybackMode::DirectPlay, ..)` | `static=true`, `mediaSourceId`, optional `playSessionId` | S1 (`/Videos/{itemId}/stream` parameters; `security: none`) + S4 (`static=true` reads stay anonymous) | verified |
| Server-transcoded play | the server's `TranscodingUrl`, else `GET /Videos/{itemId}/stream.{container}` | `stream_target(.., Transcode/DirectStream, ..)` | `mediaSourceId`, optional `playSessionId` | S1 (`MediaSourceInfo.TranscodingUrl`, `/Videos/{itemId}/stream.{container}`) | verified |

### Deliberately not implemented (yet)

| Endpoint | Why not |
|---|---|
| `POST /Users/AuthenticateWithQuickConnect` | Out of MVP scope (needs a two-step code flow and UI). |
| `GET /Items/Filters`, `/Items/Filters2`, `/Items/Counts` | Nice-to-have for filter chips; the browse query already covers MVP filtering. |
| `GET /Users/Public` | Would let the sign-in screen list users; adds a privacy-relevant surface, left to a later milestone. |
| `/Sessions` WebSocket (`/socket`) | Real-time push is not part of this task; progress is reported by the client. |
| HLS/master playlists (`main.m3u8`, `master.m3u8`) | Playback delivery internals belong to `playback-core`/engine work; this client hands out the `TranscodingUrl` the server chose. |
| Image upload/delete (`POST`/`DELETE /Items/{itemId}/Images/…`) | Editing features are out of scope. |

### Legacy paths (`RouteStyle::Legacy`) — **unverified, do not use against Ferrofin**

The task brief names the Jellyfin 10.8-era user-scoped aliases. They are **absent from S1 and
S2**: a Ferrofin server answers `404` for them (S3: the route table is exactly the S1 operation
set). They are implemented behind `RouteStyle::Legacy` for an old server only, and are covered by
unit tests of the URL builder — not by any integration evidence.

| Purpose | Legacy path | Modern (verified) path |
|---|---|---|
| Libraries | `GET /Users/{userId}/Views` | `GET /UserViews?userId=` |
| Items | `GET /Users/{userId}/Items` | `GET /Items?userId=` |
| Newest | `GET /Users/{userId}/Items/Latest` | `GET /Items/Latest?userId=` |
| Resume | `GET /Users/{userId}/Items/Resume` | `GET /UserItems/Resume?userId=` |
| Details | `GET /Users/{userId}/Items/{itemId}` | `GET /Items/{itemId}?userId=` |
| Favourite | `POST`/`DELETE /Users/{userId}/FavoriteItems/{itemId}` | `POST`/`DELETE /UserFavoriteItems/{itemId}?userId=` |
| Watched | `POST`/`DELETE /Users/{userId}/PlayedItems/{itemId}` | `POST`/`DELETE /UserPlayedItems/{itemId}?userId=` |

`GET /Items/{itemId}/SpecialFeatures` uses the same path in both styles: it has no legacy alias
in any contract and every server that serves the legacy item paths serves this one (inferred).

## Error mapping

| Server answer | `ApiError` | Notes / source |
|---|---|---|
| `401`, `403` | `Unauthorized` | S4: a failed login answers `401`/`403`; `403` is also used for an item outside the user's libraries (`parentId`), which is indistinguishable from "not allowed" for a client. |
| `404` | `NotFound { path }` | Path only, never the query, so a search term cannot leak into a log. |
| `5xx` | `ServerError { status, message }` | Message = first 200 chars of the body, control characters stripped. |
| any other non-2xx | `Http { status, detail }` | |
| connect/body failure | `Connectivity { operation, detail }` | Includes refused redirects. The text is `reqwest`'s message with the request URL stripped (`Error::without_url`), so a query string cannot reach the detail. |
| client timeout | `Timeout { operation }` | Client-level timeouts: 15 s connect, 30 s total (overridable for tests). |
| unparsable success body | `Decode { context, detail }` | The serde error only — never the body, which may contain an `AccessToken`. |

`ApiError::is_auth_failure()` is `true` only for `Unauthorized`; `is_retryable()` for `Timeout`,
`Connectivity` and `ServerError`.

## Transport policy

* Redirects: same-host only, at most 5 hops; anything else aborts the request (`Connectivity`).
  Rationale: an `Authorization` header must not follow a redirect to another origin.
* Base URL: parsed and normalised (`http`/`https` only, host required, no userinfo, no query, no
  fragment, trailing `/` enforced), so `/jellyfin/` style prefixes keep working.
* No `unwrap`/`expect` on any I/O or JSON path in this crate.
* No `tracing` call logs a URL, a header or a body; the only strings that can reach a log are
  operation names, status codes and the sanitised server message. Transport errors are rendered
  with `reqwest::Error::without_url`, so not even the request URL — and therefore no query
  parameter — is kept in `ApiError::Connectivity` (covered by
  `transport_error_details_do_not_carry_the_request_url`).

## Open points for the coordinator (contract observations, not changes)

1. `domain::PlaybackSource::Remote { url }` has no room for the `Authorization` header that a
   token-protected stream needs. This client therefore returns `HttpRequestTarget { url,
   headers }`, and `playback-core`'s engine adapter must forward the headers (mpv
   `--http-header-fields`, or a local proxy). A domain change is not required for direct play —
   S4 states `static=true` reads are anonymous — but it *is* required for a transcoded rendition
   if the server ever withholds the anonymous path.
2. `domain::MediaSource::direct_stream_url` stays `None` from wire conversion: `MediaSourceInfo`
   has no such field (S1). The client builds stream URLs instead. If the coordinator would
   rather have the domain field populated, the conversion needs a base URL and an item id, which
   is a layering decision worth making explicitly.
3. `domain::ServerInfo.server_id` is `Option<String>`; `PublicSystemInfo.Id` is
   `nullable: true` (S1), so nothing needs to change — noted only so nobody "tightens" it.
