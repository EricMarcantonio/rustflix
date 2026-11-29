//! Credential persistence: the [`CredentialStore`] boundary and the shipped
//! [`FileCredentialStore`].
//!
//! ADR-0006 decides this shape:
//!
//! * The only secret stored is the access token. The password is used once for
//!   `AuthenticateByName` and never written anywhere.
//! * One JSON file per server profile under `<data_dir>/credentials/`. The file name is the
//!   profile's `ServerId` (a client-generated uuid), so removing a profile deletes exactly one
//!   file.
//! * The file is created with mode `0600` and its directory with `0700` on Unix. A file whose
//!   mode is looser than `0600` is **refused**, not silently accepted.
//! * A native keychain implementation will sit behind the same trait; until then the file
//!   fallback is what ships and what the settings screen must describe.

use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use rustflix_domain::{ServerId, UserId};
use rustflix_ferrofin_api::ApiToken;

use crate::error::AuthError;

/// Name of the directory the files live in, under the caller's data directory.
const CREDENTIAL_DIR: &str = "credentials";
/// File extension of a credential file.
const CREDENTIAL_EXT: &str = "json";
/// Mode for the credentials directory (owner rwx only).
#[cfg(unix)]
const DIR_MODE: u32 = 0o700;
/// Mode for a credential file (owner rw only).
#[cfg(unix)]
const FILE_MODE: u32 = 0o600;

/// One stored sign-in.
///
/// The token field is private on purpose: the file on disk needs it, but no other code should be
/// able to format or clone it directly. It is reachable only through [`Self::token`], which
/// returns the [`ApiToken`] newtype whose `Debug` is redacted and whose value needs an explicit
/// `expose_secret()` — the same barrier the rest of the crate relies on.
///
/// `Debug` is redacted: only the profile id, the user and the timestamp are printed.
#[derive(Clone, Serialize, Deserialize)]
pub struct StoredCredential {
    /// Profile this token belongs to; duplicated inside the file so a mis-named file is caught.
    pub server_id: ServerId,
    /// The access token. Serialised only into the `0600` file.
    access_token: String,
    pub user_id: String,
    pub user_name: String,
    /// Server-reported id, useful for diagnostics.
    pub server_id_reported: Option<String>,
    /// Unix seconds; the login time, not an expiry (Jellyfin tokens do not expire).
    pub created_at_unix: i64,
}

impl StoredCredential {
    pub fn new(
        server_id: ServerId,
        token: &ApiToken,
        user_id: &UserId,
        user_name: impl Into<String>,
        server_id_reported: Option<String>,
        created_at_unix: i64,
    ) -> Self {
        Self {
            server_id,
            access_token: token.expose_secret().to_owned(),
            user_id: user_id.to_string(),
            user_name: user_name.into(),
            server_id_reported,
            created_at_unix,
        }
    }

    /// The token as the API client wants it.
    pub fn token(&self) -> ApiToken {
        ApiToken::new(self.access_token.clone())
    }

    /// The profile id recorded inside the file.
    pub fn profile_id(&self) -> ServerId {
        self.server_id
    }

    pub fn user(&self) -> UserId {
        UserId::new(self.user_id.clone())
    }
}

impl fmt::Debug for StoredCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredCredential")
            .field("server_id", &self.server_id)
            .field("access_token", &"<redacted>")
            .field("user_id", &self.user_id)
            .field("user_name", &self.user_name)
            .field("created_at_unix", &self.created_at_unix)
            .finish()
    }
}

/// Token persistence boundary.
///
/// The trait is **synchronous**: every implementation so far does a single small file read or
/// write (a few hundred bytes), which is far cheaper than the thread hand-off it would take to
/// make it async. [`crate::AuthService`] calls it through `tokio::task::spawn_blocking`, so the
/// async runtime never blocks on the filesystem; a native keychain implementation can implement
/// this trait by doing its own blocking IPC there.
///
/// Implementations must be `Send + Sync` because the service shares them across tasks.
pub trait CredentialStore: Send + Sync {
    /// Loads the credential for `server_id`, or `None` when the profile has none.
    fn load(&self, server_id: ServerId) -> Result<Option<StoredCredential>, AuthError>;

    /// Writes (or replaces) the credential for `credential.profile_id`.
    fn save(&self, credential: &StoredCredential) -> Result<(), AuthError>;

    /// Deletes the credential for `server_id`. Returns `true` when a file was removed.
    fn remove(&self, server_id: ServerId) -> Result<bool, AuthError>;
}

/// Owner-only JSON files under `<data_dir>/credentials/`.
#[derive(Clone, Debug)]
pub struct FileCredentialStore {
    root: PathBuf,
}

impl FileCredentialStore {
    /// Creates a store rooted at `<data_dir>/credentials`. No directory is created until the
    /// first [`CredentialStore::save`], so constructing a store never fails.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            root: data_dir.into().join(CREDENTIAL_DIR),
        }
    }

    /// Store rooted at `dir` itself (the caller already appended `credentials`).
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { root: dir.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Path of the file for `server_id`.
    pub fn credential_path(&self, server_id: ServerId) -> PathBuf {
        self.root.join(format!("{server_id}.{CREDENTIAL_EXT}"))
    }

    fn io_error(path: &Path, err: &std::io::Error) -> AuthError {
        AuthError::Io {
            path: path.to_path_buf(),
            detail: err.to_string(),
        }
    }

    #[cfg(unix)]
    fn ensure_dir(&self) -> Result<(), AuthError> {
        use std::os::unix::fs::PermissionsExt;

        fs::create_dir_all(&self.root).map_err(|err| Self::io_error(&self.root, &err))?;
        fs::set_permissions(&self.root, fs::Permissions::from_mode(DIR_MODE))
            .map_err(|err| Self::io_error(&self.root, &err))
    }

    #[cfg(not(unix))]
    fn ensure_dir(&self) -> Result<(), AuthError> {
        fs::create_dir_all(&self.root).map_err(|err| Self::io_error(&self.root, &err))
    }

    /// Refuses a file that is not a plain, owner-only file.
    #[cfg(unix)]
    fn check_permissions(path: &Path, metadata: &fs::Metadata) -> Result<(), AuthError> {
        use std::os::unix::fs::PermissionsExt;

        let mode = metadata.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(AuthError::InsecurePermissions {
                path: path.to_path_buf(),
                mode,
            });
        }
        Ok(())
    }

    #[cfg(not(unix))]
    fn check_permissions(_path: &Path, _metadata: &fs::Metadata) -> Result<(), AuthError> {
        // Windows ACLs are not inspectable through `std`; ADR-0006 records this gap and the
        // planned keychain backend that removes it.
        Ok(())
    }
}

impl CredentialStore for FileCredentialStore {
    fn load(&self, server_id: ServerId) -> Result<Option<StoredCredential>, AuthError> {
        let path = self.credential_path(server_id);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(Self::io_error(&path, &err)),
        };
        if metadata.file_type().is_symlink() {
            // A symlinked credential file could point anywhere; treat it as tampering.
            return Err(AuthError::Decode {
                path,
                detail: "credential path is a symbolic link".to_owned(),
            });
        }
        if !metadata.is_file() {
            return Err(AuthError::Decode {
                path,
                detail: "credential path is not a regular file".to_owned(),
            });
        }
        Self::check_permissions(&path, &metadata)?;

        let bytes = fs::read(&path).map_err(|err| Self::io_error(&path, &err))?;
        let credential: StoredCredential =
            serde_json::from_slice(&bytes).map_err(|err| AuthError::Decode {
                path: path.clone(),
                detail: err.to_string(),
            })?;
        if credential.profile_id() != server_id {
            return Err(AuthError::Decode {
                path,
                detail: "credential belongs to a different server profile".to_owned(),
            });
        }
        Ok(Some(credential))
    }

    fn save(&self, credential: &StoredCredential) -> Result<(), AuthError> {
        let server_id = credential.profile_id();
        self.ensure_dir()?;
        let path = self.credential_path(server_id);
        let temporary = self.root.join(format!(".{server_id}.{CREDENTIAL_EXT}.tmp"));

        let bytes = serde_json::to_vec(credential).map_err(|err| AuthError::Decode {
            path: path.clone(),
            detail: err.to_string(),
        })?;

        // Write to a temp file with the restrictive mode from the start, then rename, so the
        // token is never momentarily world-readable and a crash cannot leave a half file.
        let write_result = write_private_file(&temporary, &bytes)
            .and_then(|()| fs::rename(&temporary, &path).map_err(|err| (err, path.clone())));
        if let Err((err, failed_path)) = write_result {
            let _ = fs::remove_file(&temporary);
            return Err(Self::io_error(&failed_path, &err));
        }
        Ok(())
    }

    fn remove(&self, server_id: ServerId) -> Result<bool, AuthError> {
        let path = self.credential_path(server_id);
        match fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(Self::io_error(&path, &err)),
        }
    }
}

/// Creates `path` with mode `0600` (Unix) and writes `bytes` to it.
#[cfg(unix)]
fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), (std::io::Error, PathBuf)> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(FILE_MODE)
        .open(path)
        .map_err(|err| (err, path.to_path_buf()))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|err| (err, path.to_path_buf()))
}

#[cfg(not(unix))]
fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), (std::io::Error, PathBuf)> {
    let mut file = fs::File::create(path).map_err(|err| (err, path.to_path_buf()))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|err| (err, path.to_path_buf()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credential(server_id: ServerId) -> StoredCredential {
        StoredCredential::new(
            server_id,
            &ApiToken::new("token-abc"),
            &UserId::new("user-1"),
            "alice",
            Some("srv-reported".to_owned()),
            1_700_000_000,
        )
    }

    #[test]
    fn round_trip_and_removal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = FileCredentialStore::new(dir.path());
        let server_id = ServerId::new();

        assert!(store.load(server_id).expect("load empty").is_none());

        store.save(&credential(server_id)).expect("save");
        let path = store.credential_path(server_id);
        assert!(path.starts_with(dir.path().join("credentials")));
        assert!(path.exists());
        // The file is the one place the token is written. Its JSON keeps the field names this
        // crate has always used, so a private field is still persisted and an older file stays
        // readable.
        let raw = fs::read_to_string(&path).expect("read credential file");
        assert!(raw.contains("\"access_token\":\"token-abc\""), "{raw}");

        let loaded = store.load(server_id).expect("load").expect("some");
        assert_eq!(loaded.access_token, "token-abc");
        assert_eq!(loaded.user_id, "user-1");
        assert_eq!(loaded.user_name, "alice");
        assert_eq!(loaded.profile_id(), server_id);
        assert_eq!(loaded.token().expose_secret(), "token-abc");

        // Saving again replaces the file instead of accumulating versions.
        store.save(&credential(server_id)).expect("resave");
        assert_eq!(
            store
                .load(server_id)
                .expect("load")
                .expect("some")
                .user_name,
            "alice"
        );

        assert!(store.remove(server_id).expect("remove"));
        assert!(!store.remove(server_id).expect("remove again"));
        assert!(store.load(server_id).expect("load after remove").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn files_are_owner_only_and_loose_modes_are_refused() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let store = FileCredentialStore::new(dir.path());
        let server_id = ServerId::new();
        store.save(&credential(server_id)).expect("save");

        let path = store.credential_path(server_id);
        let file_mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600, "credential file must be 0600");
        let dir_mode = fs::metadata(store.root())
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700, "credential directory must be 0700");

        // A file another user could read is refused rather than trusted.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod");
        match store.load(server_id) {
            Err(AuthError::InsecurePermissions { mode, .. }) => assert_eq!(mode, 0o644),
            other => panic!("expected InsecurePermissions, got {other:?}"),
        }
        // …and a re-save tightens it again.
        store.save(&credential(server_id)).expect("resave");
        assert_eq!(
            fs::metadata(&path).expect("metadata").permissions().mode() & 0o777,
            0o600
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_credential_files_are_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = FileCredentialStore::new(dir.path());
        let server_id = ServerId::new();
        store.save(&credential(server_id)).expect("save");
        let path = store.credential_path(server_id);
        let target = dir.path().join("elsewhere.json");
        fs::rename(&path, &target).expect("move");
        std::os::unix::fs::symlink(&target, &path).expect("symlink");

        match store.load(server_id) {
            Err(AuthError::Decode { detail, .. }) => assert!(detail.contains("symbolic link")),
            other => panic!("expected Decode, got {other:?}"),
        }
    }

    #[test]
    fn damaged_files_are_reported_not_ignored() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = FileCredentialStore::new(dir.path());
        let server_id = ServerId::new();
        store.save(&credential(server_id)).expect("save");
        let path = store.credential_path(server_id);
        fs::write(&path, b"not json").expect("corrupt");

        match store.load(server_id) {
            Err(AuthError::Decode { .. }) => {}
            other => panic!("expected Decode, got {other:?}"),
        }
    }

    #[test]
    fn a_file_for_another_profile_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = FileCredentialStore::new(dir.path());
        let server_id = ServerId::new();
        store.save(&credential(server_id)).expect("save");

        // Move the file to another profile's name.
        let other = ServerId::new();
        fs::rename(
            store.credential_path(server_id),
            store.credential_path(other),
        )
        .expect("rename");
        match store.load(other) {
            Err(AuthError::Decode { detail, .. }) => assert!(detail.contains("different server")),
            other_result => panic!("expected Decode, got {other_result:?}"),
        }
    }

    #[test]
    fn debug_never_prints_the_token() {
        let stored = credential(ServerId::new());
        let rendered = format!("{stored:?}");
        assert!(!rendered.contains("token-abc"));
        assert!(rendered.contains("alice"));
    }
}
