# ADR-0004: Download source and resume strategy

Status: **accepted** (range behaviour to be verified against a live server)

## Context

Offline viewing requires transferring large files reliably, resumably, with bounded memory and
without trusting server-provided filenames.

## Decision

- Source route: `GET /Items/{itemId}/Download` (Jellyfin-compatible original-file download).
  Transcoded download profiles are out of MVP scope.
- Transfer: streaming chunks (64 KiB) written directly to `<job>.part`; `Content-Length`
  validated only when present.
- Resume: send `Range: bytes=<len>-`. Accept the response **only** if it is `206` with a
  `Content-Range: bytes <start>-<end>/<total>` where `start == len` and `total` matches the value
  seen on the first response. On `200`, `416`, malformed or mismatched ranges, truncate and
  restart from byte 0.
- Completion: `rename` the `.part` file to its final name (atomic within one filesystem) and
  persist `Completed` in the same transaction boundary (rename first, then DB write; on startup
  reconciliation repairs a completed row with a missing file).
- Auth: downloads use the same token but never log the URL query string.

## Consequences

- Safe against path traversal (client-generated names) and against servers without range
  support (restart).
- A server that lies about `Content-Range` cannot corrupt an existing file: the mismatch path
  truncates.
