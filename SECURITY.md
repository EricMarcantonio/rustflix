# Security Policy

## Reporting

Report vulnerabilities privately: use GitHub's **Report a vulnerability** (Security → Advisories) on
this repository. Do not open a public issue for an unpatched vulnerability.

Include: affected version/commit, platform, reproduction steps, impact, and whether a token or local
file can be exposed. Never include real access tokens, passwords or personal media.

## Scope

In scope: the client application, its local data handling (credentials, downloads, cache), and the
build/release pipeline. Out of scope: the Ferrofin/Jellyfin server itself, and third-party media
engines (report those upstream, but tell us if RustFlix's use of them is unsafe).

## Our commitments

- Acknowledge within 7 days.
- Triage within 14 days with a severity and a planned fix window.
- Publish an advisory once a fixed release is available, crediting the reporter unless they opt out.
- Never ask for production credentials; reproduce with the local test lab (`scripts/lab/`).

See `docs/production/SECURITY_PLAN.md` for the threat model and controls.
