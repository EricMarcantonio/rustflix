# ADR-0009: Native Rust UI vs WebView

Status: **accepted**

## Context

The product constraint forbids Electron/JS logic and a WebView-first runtime. A WebView-based
Dioxus desktop target would satisfy "Rust app code" but not the rendering constraint.

## Options

1. Dioxus `native` (blitz + wgpu + vello): Rust layout/paint, GPU rendering, no JS engine.
2. Dioxus `desktop` (wry/WebKit/WebView2): mature but WebView-hosted UI — rejected for the
   default architecture.
3. Custom immediate-mode renderer (egui/iced): native but no shared design vocabulary with a
   web-shaped component tree and a large rewrite cost.

## Decision

Option 1. CSS is only styling, never application logic. Where a platform genuinely lacks a
capability (hardware video decode, DRM, media session, notifications), a **small, isolated,
documented** native bridge is allowed and must be listed in `PLATFORM_SUPPORT.md`.

## Consequences

- The app does not require a browser engine at runtime; packaging ships a wgpu/winit binary.
- Renderer immaturity is accepted as a risk with the mitigation that all Dioxus code is
  confined to `apps/desktop`, behind presentation-only components.
- A WebView renderer is not a silent fallback: enabling it would require a superseding ADR.
