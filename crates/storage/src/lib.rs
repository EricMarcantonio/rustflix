//! SQLite persistence: schema migrations, repositories, download/offline catalogue.
//!
//! Single migration owner (ADR-0005): no other crate executes DDL. All calls are synchronous and
//! cheap; the async service layer (`app-core`) runs them on a blocking thread.

#![forbid(unsafe_code)]

pub mod db;
pub mod download_repo;
pub mod download_store;
pub mod error;
pub mod library_repo;
pub mod media_repo;
pub mod migrations;
pub mod profile_repo;
mod rows;
pub mod settings_repo;

pub use db::Database;
pub use download_repo::DownloadRepo;
pub use download_store::SqliteDownloadStore;
pub use error::StorageError;
pub use library_repo::{LibraryRecord, LibraryRepo};
pub use media_repo::MediaCacheRepo;
pub use profile_repo::ServerProfileRepo;
pub use settings_repo::SettingsRepo;
