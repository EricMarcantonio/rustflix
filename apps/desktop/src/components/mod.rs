//! Presentational components.
//!
//! Every component is pure presentation: it takes props (domain types where relevant), renders
//! tokens from [`crate::theme`], and reports intent through `EventHandler` callbacks. No
//! component performs HTTP, filesystem, storage or playback work.

pub mod backdrop;
pub mod badge;
pub mod dialog;
pub mod download_badge;
pub mod download_row;
pub mod empty_state;
pub mod error_state;
pub mod focus_ring;
pub mod loading_skeleton;
pub mod media_row;
pub mod poster_card;
pub mod progress_bar;
pub mod toast;
