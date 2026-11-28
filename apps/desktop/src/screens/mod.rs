//! Screens.
//!
//! Screens are composition roots for components: they lay out a screen, thread the focus id from
//! [`crate::focus::FocusStore`] into the focused component, and forward user intent through
//! `EventHandler` props. They hold only local presentational state (form text, dialog visibility)
//! and never call the network, the filesystem or the playback engine.

pub mod connect;
pub mod details;
pub mod downloads;
pub mod home;
pub mod library;
pub mod offline;
pub mod playback;
pub mod search;
pub mod settings;
