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
//!
//! The crate is presentation-only: it performs no HTTP, filesystem, storage or playback work.
//! Everything the user asks for is emitted as a callback so `app-core` can own the workflow.

#![forbid(unsafe_code)]

pub mod data;
pub mod format;
pub mod theme;
