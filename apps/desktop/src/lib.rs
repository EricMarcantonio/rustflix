//! RustFlix desktop shell.
//!
//! A native [Dioxus](https://dioxuslabs.com) 0.7 application rendered by the `native` feature
//! (blitz layout + stylo CSS + wgpu/vello paint). There is no JavaScript, no Node toolchain and
//! no WebView in this binary (ADR-0001, ADR-0009).
//!
//! Module map:
//!
//! - [`theme`] — design tokens and style helpers (the only source of colour/spacing/type).
//! - [`format`] — byte/rate/ETA formatting used by the download and offline screens.
//! - [`data`] — screen-facing view models.
//! - [`nav`] — screens, navigation stack and the focus graph of the top navigation bar.
//! - [`focus`] — keyboard/D-pad focus graphs and `Back` focus restoration.
//! - [`routing`] — focus id → intent mapping and card → item lookup.
//! - [`fixtures`] — debug-only design fixtures and the session seam for `app-core`.
//!
//! The crate is presentation-only: it performs no HTTP, filesystem, storage or playback work.
//! Everything the user asks for is emitted as a callback so `app-core` can own the workflow.

#![forbid(unsafe_code)]

pub mod data;
pub mod fixtures;
pub mod focus;
pub mod format;
pub mod nav;
pub mod routing;
pub mod theme;
