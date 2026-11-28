//! RustFlix desktop entry point.
//!
//! Window: title `RustFlix` (`rustflix_desktop::WINDOW_TITLE`), 1440 × 900 logical pixels
//! (`WINDOW_WIDTH` × `WINDOW_HEIGHT`), resizable, no menu bar.
//!
//! Renderer: `dioxus` 0.7.10 with the `native` feature only (blitz/stylo + wgpu/vello). The
//! `desktop`/`web` features are deliberately absent: this binary must not boot a WebView
//! (ADR-0001, ADR-0009).
//!
//! Everything lives in the library crate so it can be unit-tested; this file only starts it.
//!
//! `rustflix_desktop::launch()` is the same entry point as `dioxus::launch(App)`, but it goes
//! through `dioxus::native::launch_cfg` so the documented window title and size are applied.
//! Neither path unwraps anything: the renderer reports its own failures.

fn main() {
    rustflix_desktop::launch();
}
