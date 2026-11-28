# RustFlix

Cross-platform Jellyfin-compatible media client with a single shared Rust codebase.

- **Rust-first**: application logic, UI components, state, API, storage, downloads, playback
  orchestration and tests are Rust. Dioxus renders with the native (`blitz`) renderer — no
  Electron, no JS application logic, no WebView-first runtime (see `docs/ADR/0001-ui-framework.md`).
- **Server contract**: Jellyfin-compatible HTTP API (primary test server:
  [Ferrofin](https://github.com/mangoleaf/ferrofin)). The client never links server crates.
- **Low memory**: conservative Cargo concurrency (`.cargo/config.toml`), scoped checks,
  streamed downloads, bounded caches.

## Status

Milestones and verification live in [`docs/STATUS.md`](docs/STATUS.md).

Working today: server connect/sign-in, token storage, home rows (continue watching / recent
movies / recent episodes) with per-row errors, libraries, search, details, the download queue and
offline catalogue, and the playback controller/state machine behind a player screen.

Not working yet: no playback engine is attached (ADR-0003 is still `proposed` and blocked on the
libmpv licensing decision), so the player reports that honestly; keyboard events are not delivered
by `dioxus-native` 0.7.10, so navigation is mouse/touch driven; season/episode lists are fetched
from the server but only covered by a live-server test, which has not been run yet. Do not treat a
milestone as done unless the status file records the commands that verified it.

## Workspace

```
apps/desktop          Dioxus UI shell + application wiring (composition root)
crates/domain         Pure domain types: ids, media, progress, downloads, playback contracts
crates/ferrofin-api   Typed Jellyfin-compatible HTTP client (models separate from domain)
crates/auth           Authentication workflows + token/session lifecycle (no rendering)
crates/storage        SQLite persistence: migrations, repositories, startup reconciliation
crates/downloads      Download queue, resumable streamed transfer, offline catalog
crates/playback-core  Playback state machine, queue, resume + session reporting
crates/app-core       Use cases (server connect, browse, search, play, download), events
```

Dependency direction is one-way: `apps/desktop -> app-core -> {api, auth, storage, downloads,
playback-core} -> domain`. `domain` depends on neither UI, transport, nor platform code.

## Development

```bash
cargo fmt --all -- --check
cargo clippy -p rustflix-domain --all-targets -- -D warnings   # scoped: one crate at a time
cargo test  -p rustflix-domain
CARGO_BUILD_JOBS=2 cargo run -p rustflix-desktop                 # native UI shell
```

Full workspace gates are run by the integration coordinator only, at integration checkpoints
(see `docs/AGENT_TASKS.md`).

## Configuration

Runtime state (SQLite database, artwork cache, downloads) lives in the platform app-data
directory (`~/.local/share/rustflix`, `~/Library/Application Support/rustflix`,
`%APPDATA%\rustflix`) and can be overridden with `RUSTFLIX_DATA_DIR` for tests/dev.

Tokens are stored through the `CredentialStore` abstraction. The development fallback is an
owner-only file store; it is **not** a substitute for an OS keychain and is documented as such
in `docs/ADR/0006-credentials.md`.

## License

MIT — see `LICENSE`.
