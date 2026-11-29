//! Offline catalogue, download storage accounting and local file removal.
//!
//! Everything here works without a network: the rows were written by the download manager and
//! the files live under [`crate::paths::AppPaths::download_dir`], which this module never leaves.

use std::path::Path;

use rustflix_domain::{ItemId, OfflineMediaItem, ServerId};
use rustflix_downloads::disk;
use rustflix_storage::{DownloadRepo, StorageError};

use crate::core::AppCore;
use crate::error::AppError;

impl AppCore {
    /// Downloaded items for the offline library, from SQLite (works with no network).
    pub fn offline_items(&self) -> Result<Vec<OfflineMediaItem>, AppError> {
        let Some(profile) = self.active_profile() else {
            return Ok(Vec::new());
        };
        Ok(self.download_repo().list_offline(profile.id)?)
    }

    pub fn offline_item(&self, item_id: &ItemId) -> Result<Option<OfflineMediaItem>, AppError> {
        let Some(profile) = self.active_profile() else {
            return Ok(None);
        };
        Ok(self.download_repo().get_offline(profile.id, item_id)?)
    }

    /// Local resume position for an offline item; persisted without any network call.
    pub fn set_offline_resume(
        &self,
        item_id: &ItemId,
        position_ticks: i64,
    ) -> Result<bool, AppError> {
        let Some(profile) = self.active_profile() else {
            return Ok(false);
        };
        Ok(self
            .download_repo()
            .set_offline_resume(profile.id, item_id, position_ticks)?)
    }

    /// Bytes used by downloads and bytes free on the download volume.
    pub fn download_storage(&self) -> (u64, u64) {
        let used = self
            .active_profile()
            .and_then(|profile| self.download_repo().total_offline_bytes(profile.id).ok())
            .unwrap_or(0);
        let free = self.download_free_space().unwrap_or(0);
        (used, free)
    }

    /// Free space on the download volume, when the platform reports it.
    pub fn download_free_space(&self) -> Option<u64> {
        disk::free_space(&self.paths().download_dir)
    }

    /// Deletes a completed download's row, and its file when `delete_file` is set.
    pub async fn delete_offline(
        &self,
        item_id: &ItemId,
        delete_file: bool,
    ) -> Result<bool, AppError> {
        let Some(profile) = self.active_profile() else {
            return Err(AppError::NotConnected);
        };
        let Some(item) = self.download_repo().get_offline(profile.id, item_id)? else {
            return Ok(false);
        };
        if delete_file {
            self.delete_download_file(&item.file_path).await?;
        }
        Ok(self.download_repo().delete_offline(profile.id, item_id)?)
    }

    /// Removes one downloaded file, refusing anything the download manager does not own.
    ///
    /// A path outside [`crate::paths::AppPaths::download_dir`] is left untouched: dropping the
    /// row is enough to forget the item, and deleting an unrelated file is never acceptable.
    async fn delete_download_file(&self, path: &Path) -> Result<(), AppError> {
        if !is_download_file_in(&self.paths().download_dir, path) {
            return Ok(());
        }
        match tokio::fs::remove_file(path).await {
            Ok(()) => Ok(()),
            // Already gone: the caller wants the row gone, not the file back.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(AppError::Storage(StorageError::io(
                path.display().to_string(),
                err,
            ))),
        }
    }

    pub(crate) fn download_repo(&self) -> &DownloadRepo {
        self.inner_download_repo()
    }

    /// Server id of the active session, for callers that need to key their own caches.
    pub fn active_server_id(&self) -> Option<ServerId> {
        self.active_profile().map(|profile| profile.id)
    }
}

/// Whether `path` is a file directly inside `directory`.
///
/// `Path::starts_with` compares components, so it accepts `downloads/../etc/passwd`. Comparing the
/// parent instead rejects `..`, absolute paths and nesting, which is exactly what the download
/// manager produces: `<dir>/<job uuid>-<title>.<ext>` and `<dir>/<job uuid>.part`.
fn is_download_file_in(directory: &Path, path: &Path) -> bool {
    let has_parent_reference = path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir));
    !has_parent_reference && path.parent() == Some(directory)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn dir() -> PathBuf {
        PathBuf::from("/data/rustflix/downloads")
    }

    #[test]
    fn files_owned_by_the_manager_are_recognised() {
        assert!(is_download_file_in(
            &dir(),
            &dir().join("2f6a0fd7-0000-4000-8000-000000000000-Arrival.mkv")
        ));
        assert!(is_download_file_in(
            &dir(),
            &dir().join("2f6a0fd7-0000-4000-8000-000000000000.part")
        ));
    }

    #[test]
    fn paths_outside_the_download_directory_are_rejected() {
        // Sibling and parent directories.
        assert!(!is_download_file_in(
            &dir(),
            Path::new("/data/rustflix/artwork/x.jpg")
        ));
        assert!(!is_download_file_in(&dir(), Path::new("/etc/passwd")));
        // Traversal that still *looks* like it is inside: `starts_with` would accept this.
        let traversal = dir().join("../secret.mkv");
        assert!(traversal.starts_with(dir()), "precondition of the bug");
        assert!(!is_download_file_in(&dir(), &traversal));
        // Nested files are not produced by the manager either.
        assert!(!is_download_file_in(&dir(), &dir().join("nested/file.mkv")));
    }
}
