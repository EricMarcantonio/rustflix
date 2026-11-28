//! RustFlix desktop shell.
//!
//! A native [Dioxus](https://dioxuslabs.com) 0.7 application rendered by the `native` feature
//! (blitz layout + stylo CSS + wgpu/vello paint). There is no JavaScript, no Node toolchain and
//! no WebView in this binary (ADR-0001, ADR-0009).
//!
//! Module map:
//!
//! - [`app`] — root component, navigation/focus/toast state and screen dispatch.
//! - [`theme`] — design tokens and style helpers (the only source of colour/spacing/type).
//! - [`components`] — presentational components; props in, callbacks out.
//! - [`screens`] — one module per screen, composed from components.
//! - [`nav`] — screens, navigation stack and the top navigation bar.
//! - [`focus`] — keyboard/D-pad focus graphs and `Back` focus restoration.
//! - [`routing`] — focus id → intent mapping and card → item lookup.
//! - [`format`] — byte/rate/ETA formatting used by the download and offline screens.
//! - [`data`] — screen-facing view models and formatting helpers.
//! - [`fixtures`] — debug-only design fixtures and the session seam for `app-core`.
//!
//! The crate is presentation-only: it performs no HTTP, filesystem, storage or playback work.
//! Everything the user asks for is emitted as a callback so `app-core` can own the workflow.

#![forbid(unsafe_code)]

pub mod app;
pub mod components;
pub mod data;
pub mod fixtures;
pub mod focus;
pub mod format;
pub mod nav;
pub mod routing;
pub mod screens;
pub mod service;
pub mod theme;

pub use app::{App, WINDOW_HEIGHT, WINDOW_TITLE, WINDOW_WIDTH};

/// Window configuration handed to the native renderer.
///
/// The title and logical size are documented in [`app::WINDOW_TITLE`] and
/// [`app::WINDOW_WIDTH`] / [`app::WINDOW_HEIGHT`], so the shell opens at a cinematic 16:10 size
/// rather than the renderer default.
pub fn window_config() -> dioxus::native::Config {
    use dioxus::native::{Config, LogicalSize, WindowAttributes};

    let attributes = WindowAttributes::default()
        .with_title(WINDOW_TITLE)
        .with_inner_size(LogicalSize::new(WINDOW_WIDTH, WINDOW_HEIGHT));
    Config::new().with_window_attributes(attributes)
}

/// Starts the desktop shell.
///
/// Calls `dioxus::native::launch_cfg` directly (the same path `dioxus::launch` takes for the
/// `native` feature) so the documented window title and size reach winit, without going through
/// `LaunchBuilder::new`, which is marked deprecated for native-only feature sets. There is no
/// fallible setup step here and nothing is unwrapped.
pub fn launch() {
    dioxus::native::launch_cfg(
        App,
        Vec::new(),
        vec![Box::new(window_config()) as Box<dyn std::any::Any>],
    );
}
