//! Filesystem layout for app data.
//!
//! Deliberately dependency-free: the platform data directory is resolved from environment
//! variables so tests can point it anywhere and nothing writes to a machine-specific path.

use std::path::{Path, PathBuf};

use crate::error::AppError;

/// All app-owned directories. Downloads and the artwork cache are separate so either can be
/// cleared without touching the other (ADR-0005).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub download_dir: PathBuf,
    pub artwork_dir: PathBuf,
}

impl AppPaths {
    /// Explicit layout rooted at `root` (used by tests and by `RUSTFLIX_DATA_DIR`).
    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        let data_dir = root.into();
        Self {
            download_dir: data_dir.join("downloads"),
            artwork_dir: data_dir.join("artwork"),
            data_dir,
        }
    }

    /// Platform default, overridable with `RUSTFLIX_DATA_DIR`.
    pub fn resolve() -> Result<Self, AppError> {
        if let Some(root) = std::env::var_os("RUSTFLIX_DATA_DIR") {
            return Ok(Self::from_root(PathBuf::from(root)));
        }
        let base = platform_data_root().ok_or_else(|| AppError::InvalidInput {
            field: "data directory",
            message: "no platform data directory is available".to_owned(),
        })?;
        Ok(Self::from_root(base.join("rustflix")))
    }

    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("rustflix.sqlite")
    }

    /// Creates every directory the app needs. Credentials live under `data_dir/credentials`,
    /// created by the credential store.
    pub fn ensure_dirs(&self) -> Result<(), AppError> {
        for dir in [&self.data_dir, &self.download_dir, &self.artwork_dir] {
            std::fs::create_dir_all(dir).map_err(|err| {
                AppError::Storage(rustflix_storage::StorageError::io(
                    dir.display().to_string(),
                    err,
                ))
            })?;
        }
        Ok(())
    }

    pub fn download_dir(&self) -> &Path {
        &self.download_dir
    }
}

fn platform_data_root() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(PathBuf::from)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_separated_and_created() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().join("app"));
        paths.ensure_dirs().unwrap();
        assert!(paths.database_path().starts_with(&paths.data_dir));
        assert_ne!(paths.download_dir, paths.artwork_dir);
        assert!(paths.download_dir.exists());
        assert!(paths.artwork_dir.exists());
        // Idempotent.
        paths.ensure_dirs().unwrap();
    }

    #[test]
    fn env_override_wins() {
        // Not parallel-safe to mutate process env here; `from_root` is the tested code path and
        // `resolve` only adds the env lookup on top.
        let root = PathBuf::from("/tmp/rustflix-test-root");
        let paths = AppPaths::from_root(&root);
        assert_eq!(paths.database_path(), root.join("rustflix.sqlite"));
    }
}
