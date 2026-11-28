# ADR-0006: Credential storage

Status: **accepted, with a documented development fallback**

## Context

The client must keep a server access token between launches and must never store the password.

## Options

1. OS keychain (macOS Keychain, Windows Credential Manager, libsecret) via `keyring` crate.
2. Owner-only file (0600) in the app data directory, encrypted-at-rest not provided by the OS.
3. Plain SQLite row — rejected: any file read leaks the token with no OS mediation.

## Decision

- `auth::CredentialStore` is the boundary. The only shipped implementation today is
  `FileCredentialStore`, which writes one JSON file per server profile under
  `<data_dir>/credentials/` with mode `0600` and refuses to load files with looser modes.
- Native keychain integration is planned behind the same trait; until it exists, the app shows
  that tokens are stored in a file readable by the current user only.
- Passwords are used once for `AuthenticateByName` and dropped; they are never persisted, logged
  or included in `Debug` output (custom `Debug` impls redact `access_token`/`password`).

## Consequences

- The file fallback has a weaker threat model than the OS keychain and is documented in the UI
  settings screen and in `README.md`.
- Removing a server profile deletes its credential file.
