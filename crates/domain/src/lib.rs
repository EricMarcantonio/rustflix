//! Pure domain types and the cross-crate contracts of RustFlix.
//!
//! This crate intentionally has no dependency on UI, HTTP, storage or platform code. Every
//! other crate may depend on it; it depends on none of them.

#![forbid(unsafe_code)]

pub mod download;
pub mod error;
pub mod ids;
pub mod input;
pub mod media;
pub mod playback;
pub mod server;
pub mod time;

pub use download::{
    DownloadEvent, DownloadJob, DownloadOptions, DownloadProgress, DownloadSource, DownloadState,
    OfflineMediaItem, ResumePolicy,
};
pub use error::DomainError;
pub use ids::{ItemId, JobId, LibraryId, ServerId, UserId};
pub use input::{FocusGraph, FocusState, InputAction, LayoutMode};
pub use media::{
    ImageKind, MediaItem, MediaKind, MediaSource, MediaStream, MediaStreamKind, UserItemData,
};
pub use playback::{
    EngineCapabilities, PlaybackCommand, PlaybackEvent, PlaybackFailure, PlaybackMode,
    PlaybackRequest, PlaybackSource, PlaybackState, TrackInfo, TrackSelection,
};
pub use server::{ServerInfo, ServerProfile};
pub use time::{duration_to_ticks, format_position, format_runtime, ticks_to_duration, Ticks};
