# ADR-0001: UI framework and renderer

Status: **proposed** (compile verification recorded in `docs/STATUS.md`)

## Context

The UI must be Rust, must not be a WebView-first application, must run on desktop first and be
plausible for mobile/TV later, and must stay practical on a 16 GB developer machine.

## Options

1. **Dioxus 0.7 with `native` feature** (`dioxus-native` → blitz layout → vello/wgpu).
   Pure-Rust rendering, no WebView. Upstream is pre-1.0, so API churn and missing widgets are
   expected.
2. Dioxus 0.7 desktop (`wry`) — mature and complete, but the UI runtime is a WebView, which
   violates the product constraint for the default architecture.
3. egui/iced — mature native Rust UI, but a different component model and a weaker fit for a
   cinematic, custom-visual media client; no HTML/CSS-derived styling.

## Decision

Use **Dioxus with the `native` renderer** as the single UI framework, pinned to one minor
version (0.7.x). Enable only the `native` renderer feature — never `desktop`+`web`+`native` in
one binary.

## Consequences

- The UI is Rust components rendered by wgpu; no JS bundle, no Node, no WebView requirement.
- CSS is used only for styling where Dioxus/HTML-style attributes require it; no CSS-driven
  application logic.
- Upstream instability is a real risk: the UI crate is the only place allowed to depend on
  Dioxus, so a renderer swap (e.g. to iced) stays confined to `apps/desktop`.
- `dioxus-native` build weight (wgpu/vello) is documented in ADR-0008; only one UI build runs at
  a time.

## Validation

Compile/launch evidence must be recorded in `STATUS.md` before this moves to `verified`.
