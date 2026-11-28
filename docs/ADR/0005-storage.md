# ADR-0005: Storage and cache backend

Status: **accepted**

## Context

The app needs persisted server profiles, cached metadata, download jobs, offline catalog,
artwork cache bookkeeping and settings on native targets, with migrations.

## Decision

- SQLite via `rusqlite` with the `bundled` feature (no system SQLite dependency, works on all
  native targets).
- One migration owner: `crates/storage` holds the numbered, forward-only migrations
  (`user_version` pragma). No other crate executes DDL.
- Repositories are explicit structs (`ServerProfileRepo`, `LibraryRepo`, `MediaCacheRepo`,
  `DownloadRepo`, `SettingsRepo`) rather than one DAO type.
- Metadata cache rows carry `fetched_at` and are evicted by age or by "clear cache"; the artwork
  cache is a separate directory with its own size cap and LRU-style eviction.
- Downloads live in an app-managed directory, always separate from the artwork cache.
- A browser target (not currently supported) would have to replace this whole layer and is
  therefore out of scope rather than assumed.

## Consequences

- Synchronous `rusqlite` calls are kept off the UI thread by running them in the async service
  layer with a single connection behind a mutex, and by keeping statements small.
- Schema changes require a new numbered migration plus a reconciliation test.
