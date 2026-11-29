# Security Plan

Scope: the client app, its local data, and the supply chain that builds it. Server-side security of
Ferrofin/Jellyfin is out of scope; trust assumptions are stated instead.

## 1. Assets

| Asset | Where it lives | Impact if exposed |
|---|---|---|
| Access token | OS credential store or owner-only file (`0600`) | full account access on the server |
| Password | memory only, one request | account takeover, user reuses passwords |
| Server address / user name | SQLite `server_profiles` | reveals private infrastructure |
| Downloaded media + metadata | app download dir, SQLite | private viewing history, disk exhaustion |
| Signing/release credentials | GitHub secrets, owner machine | supply-chain compromise |
| Local database | app data dir | browsing history, resume positions |

## 2. Threat model

| # | Threat | Vector | Control | Status |
|---|---|---|---|---|
| T1 | Token exfiltration via logs/diagnostics | bug, panic message, error `Display` | redacting `Debug` on `ApiToken`/`Password`; no `Display` for secrets; no token in URLs; `without_url()` on transport errors; log review in gates | implemented + tested |
| T2 | Token at rest readable by other users | filesystem | credential file `0600`, directory `0700`, refuse loose permissions on read | implemented + tested |
| T3 | Token over cleartext | user types `http://` | explicit acknowledgement requirement; UI warning; never silent | implemented + tested |
| T4 | SSRF / redirect to attacker host | server URL, redirects, transcoding URL | URL scheme check, embedded-credential rejection, same-host redirect cap, `HttpRequestTarget` scheme validation | implemented; allowlist for server-provided transcoding URLs still TODO |
| T5 | Path traversal / arbitrary file delete | downloaded metadata, filenames | client-generated names, `sanitize_file_name`, direct-child check before delete, no `..` allowed | implemented + tested (regression test exists) |
| T6 | Malicious subtitle/metadata payload | external subtitle, artwork, title strings | engine parses subtitles; UI renders text only, never HTML; size caps TODO | partial |
| T7 | Token leakage through a shared machine's backup | file store | documented weaker model vs keychain; keychain backend pending | accepted risk (ADR-0006) |
| T8 | Supply-chain compromise | dependencies, actions, cargo scripts | pinned actions (TODO: SHA pins), `cargo audit`/`deny` (TODO), secret scanning (TODO), lockfile committed, minimal features | **gap** |
| T9 | Malicious update | updater | no updater yet; if added, signature verification required | not applicable yet |
| T10 | Crash reports leaking secrets | diagnostics | no telemetry; diagnostics bundle must be user-initiated and redacted | not implemented |

## 3. Required controls before a production release

1. `cargo audit` and `cargo deny check` in CI, no untriaged critical/high. Two advisories are
   triaged and time-boxed (R14, issue #10); everything else fails the job.
2. Secret scanning in CI (gitleaks or GitHub secret scanning) over commits and artifacts.
3. GitHub Actions pinned to commit SHAs; least-privilege `permissions:` per workflow (already
   `contents: read` for CI).
4. SBOM per release; licence notices for crates and any native media library.
5. URL allowlist/validation for any server-provided URL handed to the engine or downloader.
6. Subtitle/artwork size caps and a documented "untrusted input" boundary.
7. Review of every `unsafe` block and FFI boundary; they must state why safe Rust cannot do it.
8. Diagnostics bundle: local only, user-initiated, redaction test.

## 4. Handling process

- Findings are triaged by severity in the issue tracker with a remediation deadline; accepted risks
  are recorded in `RISK_REGISTER.md` with the owner's name.
- A leaked token is revoked on the server first, then removed from logs/artifacts; history rewrite
  only with owner approval.
- Dependency advisories that cannot be fixed immediately are pinned away or documented with an
  expiry date.
- Do not give coding agents release-signing credentials or production secrets.
