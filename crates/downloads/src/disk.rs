//! Disk accounting for the download directory.
//!
//! Free space is queried without adding a dependency: on unix the crate shells out to
//! `df -Pk`, everywhere else the answer is [`None`], which callers treat as "unknown, do not
//! block the download". A missing answer never fabricates a number.

use std::path::Path;
use std::process::Command;

use crate::error::DownloadError;

/// Free bytes available to the current user on the filesystem holding `path`.
///
/// Returns `None` when the value cannot be determined (unsupported platform, missing path,
/// unparsable output). Callers must not treat `None` as "no space".
pub fn free_space(path: impl AsRef<Path>) -> Option<u64> {
    free_space_impl(path.as_ref())
}

#[cfg(unix)]
fn free_space_impl(path: &Path) -> Option<u64> {
    let output = Command::new("df").arg("-Pk").arg(path).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    // POSIX output: "Filesystem 1024-blocks Used Available Capacity Mounted-on"
    let available_kib = stdout
        .lines()
        .nth(1)?
        .split_whitespace()
        .nth(3)?
        .parse::<u64>()
        .ok()?;
    Some(available_kib.saturating_mul(1024))
}

#[cfg(not(unix))]
fn free_space_impl(_path: &Path) -> Option<u64> {
    None
}

/// Fails with [`DownloadError::SpaceExhausted`] when the transfer would drop free space below
/// `min_free_bytes`.
///
/// `needed_bytes` is the number of bytes still to be written, not the total file size, so a
/// resumed transfer only reserves the remaining part. When free space is unknown the check is a
/// no-op.
pub fn disk_check(
    dir: impl AsRef<Path>,
    needed_bytes: u64,
    min_free_bytes: u64,
) -> Result<(), DownloadError> {
    let dir = dir.as_ref();
    let Some(available) = free_space(dir) else {
        return Ok(());
    };
    let required = needed_bytes.saturating_add(min_free_bytes);
    if available < required {
        return Err(DownloadError::SpaceExhausted {
            dir: dir.to_path_buf(),
            needed: needed_bytes,
            available,
            margin: min_free_bytes,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn free_space_is_known_for_an_existing_directory() {
        let dir = std::env::temp_dir();
        if cfg!(unix) {
            let free = free_space(&dir).expect("df should answer on unix");
            assert!(free > 0);
        } else {
            assert_eq!(free_space(&dir), None);
        }
    }

    #[test]
    fn free_space_is_none_for_a_missing_path() {
        let missing = PathBuf::from("/this/path/does/not/exist/rustflix");
        assert_eq!(free_space(&missing), None);
    }

    #[test]
    fn disk_check_rejects_when_free_space_is_below_the_margin() {
        let dir = std::env::temp_dir();
        if !cfg!(unix) {
            // Unknown free space never blocks a download.
            return;
        }
        // `disk_check` measures the volume a second time, so an exact "margin equals free space"
        // boundary cannot be asserted against a live filesystem: any process (a parallel test
        // deleting its temp file, the build writing to `target/`) freeing a single byte between
        // the two measurements turns the expected rejection into an acceptance. A margin above any
        // plausible free space exercises the same branch deterministically.
        let margin = u64::MAX;
        let err = disk_check(&dir, 1, margin).expect_err("margin is above the free space");
        match err {
            DownloadError::SpaceExhausted {
                needed,
                available,
                margin: reported_margin,
                dir: reported_dir,
            } => {
                assert_eq!(needed, 1);
                assert_eq!(reported_margin, margin);
                assert!(available > 0, "df should report some free space");
                assert_eq!(reported_dir, dir);
            }
            other => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn disk_check_allows_a_small_request_with_no_margin() {
        let dir = std::env::temp_dir();
        assert!(disk_check(&dir, 0, 0).is_ok());
    }

    #[test]
    fn disk_check_does_not_block_when_free_space_is_unknown() {
        let missing = PathBuf::from("/this/path/does/not/exist/rustflix");
        assert!(disk_check(&missing, u64::MAX, u64::MAX).is_ok());
    }
}
