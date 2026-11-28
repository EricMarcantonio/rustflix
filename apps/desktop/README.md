# RustFlix desktop shell (`rustflix-desktop`)

Native desktop shell for RustFlix: a [Dioxus](https://dioxuslabs.com) 0.7.10 application rendered
by the **`native`** feature (blitz layout + stylo CSS + wgpu/vello paint). Rust only — no
JavaScript, no Node toolchain, no WebView, no browser engine at runtime (ADR-0001, ADR-0009).

The crate is **presentation only**. It performs no HTTP, filesystem, storage or playback work;
every user intent leaves the UI as an `EventHandler` callback so `app-core` can own the workflow.

## Run it

```sh
CARGO_BUILD_JOBS=2 CARGO_TARGET_DIR=/Users/eric/Developer/RustFlix/target \
  cargo run -p rustflix-desktop
```

Window: title `RustFlix`, 1440 × 900 logical pixels (`app::WINDOW_TITLE`, `app::WINDOW_WIDTH`,
`app::WINDOW_HEIGHT`), set through `dioxus::native::Config` / winit `WindowAttributes`. There is no
`unwrap()` on the setup path.

Checks used by this task:

```sh
CARGO_BUILD_JOBS=2 CARGO_TARGET_DIR=/Users/eric/Developer/RustFlix/target cargo check  -p rustflix-desktop
CARGO_BUILD_JOBS=2 CARGO_TARGET_DIR=/Users/eric/Developer/RustFlix/target cargo test   -p rustflix-desktop
CARGO_BUILD_JOBS=2 CARGO_TARGET_DIR=/Users/eric/Developer/RustFlix/target cargo clippy -p rustflix-desktop --all-targets -- -D warnings
cargo fmt -p rustflix-desktop -- --check
```

## Module map

| Module | Contents |
|---|---|
| `lib.rs` | crate docs, window configuration, `launch()` |
| `main.rs` | 3-line entry point; documents window + renderer |
| `app.rs` | `App` root component: screen dispatch, `NavState`, `FocusStore`, toasts, status bar |
| `theme.rs` | design tokens (`BG`, `SURFACE`, `ELEVATED`, `ACCENT`, text/radius/spacing/type scales) and style helpers returning CSS fragments |
| `format.rs` | pure formatting: byte counts, transfer rates, ETAs, one-line progress |
| `data.rs` | screen-facing view models (`Loadable`, `RowState`, `LibraryData`, `DownloadsData`, `DetailsData`, `ConnectRequest`, `ToastMessage`, `DownloadAction`) |
| `routing.rs` | focus id → intent (`Activation`) and card → `MediaItem` lookup |
| `focus/` | `ids`, per-screen limits, focus graphs (`graph.rs`) and the `FocusStore` with back-navigation restore (`mod.rs`) |
| `nav.rs` | `Screen` enum, `NavState` (bounded back stack), top navigation bar |
| `components/` | `poster_card`, `media_row`, `backdrop`, `badge`, `progress_bar`, `focus_ring`, `loading_skeleton`, `error_state`, `empty_state`, `dialog`, `toast`, `download_badge`, `download_row` |
| `screens/` | `connect`, `home`, `library`, `details`, `search`, `downloads`, `offline`, `settings` |
| `fixtures/` | debug-only design fixtures and the `session_snapshot()` seam for `app-core` |

## What is implemented

- **Design system** — graphite/near-black surfaces (`#0B0D0F` / `#14181C` / `#1C2228`), a single
  muted teal accent (`#2FD4C4`, dim `#1E8E85`), text primary/secondary/tertiary with AA contrast,
  radii, a 4 px-based spacing scale and a type scale. Components compose inline `style` fragments;
  there is no stylesheet and no CSS-driven logic.
- **Navigation** — six primary tabs (Home, Movies, Series, Search, Downloads, Settings) plus
  Connect / Details / Offline sub-screens, a bounded back stack, and a nav bar that highlights the
  active tab.
- **Keyboard / D-pad focus** — every screen has a `FocusGraph` built from the same ids and limits
  the widgets use; left/right stays inside a row, up/down is column-aware, `Enter` activates,
  `Esc`/`Backspace` goes back, `Down` from the last content row reaches the nav bar, and the focus
  ring is always visible on the focused element. Opening details pushes the current focus and
  returns to it on back (`FocusState::push_focus` / `pop_focus`).
- **Screens** — connect (server URL, user, password, insecure-HTTP acknowledgement, busy/error
  states), home (hero + Continue Watching + Recently Added Movies + Recently Added Episodes, each
  row with independent loading/error/empty state), library grid with filter chips, details (movie
  and series layouts with season/episode list and play/download), search, downloads (queue with
  pause/resume/cancel/retry/remove, remove confirmation dialog, storage usage line), offline
  library, settings sections (server, playback, subtitles, appearance, storage).
- **States** — skeletons while loading, per-panel error state with a retry action, quiet empty
  states, toast host for transient feedback.
- **Tests** — 42 unit tests over focus graphs and focus restore, routing/intent mapping, view-model
  formatting (bytes, rate, ETA, progress, storage line), style token helpers, navigation stack,
  download action legality, connect validation rules and password redaction.

## What is still presentational (not wired)

Everything below is deliberately unimplemented; the coordinator wires `app-core` next.

1. **No API, auth, storage or playback calls.** Connect collects input and emits
   `ConnectRequest` (password redacted in `Debug`); the app currently answers with a toast that
   app-core is pending. Play/download/episode actions raise toasts instead of commands.
2. **Data comes from `fixtures::session_snapshot()`.** In debug builds it returns
   `design_fixture_*` values (clearly marked, not production data); in release builds it returns a
   disconnected snapshot with empty states. Replace this one function with an `app-core` snapshot
   and the screens need no changes.
3. **Artwork is a placeholder.** Cards and the hero render a deterministic tinted block derived
   from the item id. The API/storage layers will supply real poster/backdrop images; no fake
   imagery is bundled.
4. **Filter chips, search input and settings controls hold local state only.** They emit
   callbacks (`on_chip`, `on_query`) or are marked presentational in the UI; nothing is persisted.
5. **Downloads** use `DownloadJob` from the domain crate; the manager does not exist yet, so
   rows render fixture jobs and actions only produce toasts (remove goes through the dialog first).
6. **Layout mode is fixed to `LayoutMode::Desktop`.** Touch/TV scaling is implemented in `theme`
   (`scale_px`) and the focus layer, but no platform detection drives it yet.
7. **No screenshot/renderer tests.** Rendering is verified by compiling with the real renderer
   only; the GUI is not launched in CI (no display).

## Renderer notes (Dioxus 0.7.10 `native`)

- **Component names in `rsx!`.** The `rsx!` parser treats a single lowercase identifier *without*
  an underscore as an HTML element. Components with such names (`backdrop`, `badge`, `dialog`,
  `connect`, …) must therefore be invoked by path, e.g.
  `crate::components::dialog::dialog { … }`, while `poster_card`, `media_row`, … can be used bare.
- **Styling is inline only.** blitz/stylo renders the `style` attribute; there is no stylesheet and
  nothing loads a CSS bundle. All visual values come from `theme`.
- **Keyboard dispatch is renderer-dependent.** `App` attaches a single `onkeydown` handler on the
  root element and all focus logic is unit-tested, but `dioxus-native` 0.7.10 does not yet forward
  keyboard events on every platform; until it does, the same intents are reachable by clicking
  (every focusable component is a real button with a click handler).
- **Text/inputs** render through blitz; complex form widgets (select, slider) are deliberately
  avoided in favour of buttons and checkboxes that the current renderer supports.

## Design constraints honoured

- Cinematic dark UI: artwork-forward hero, restrained single-gradient backdrop fade, no
  autoplaying preview video, minimal borders, subtle rounded cards.
- Muted teal is reserved for focus/accent: focus rings, primary action, progress fill.
- No gradients beyond the hero backdrop fade; no decorative noise.
- All text colours are chosen against `BG`/`SURFACE` for AA contrast; empty/loading states are
  announced (`role="status"`, `aria-live`), errors use `role="alert"`, progress bars expose
  `aria-valuenow`.
- No fixture data outside `fixtures/design.rs`, and that module is `#[cfg(debug_assertions)]`.
