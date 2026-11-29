# Risk Register

Likelihood (L) and impact (I) are H/M/L. Owner is the role accountable for the mitigation.

| # | Risk | L | I | Mitigation | Owner | Status |
|---|---|---|---|---|---|---|
| R1 | No playback engine → client cannot play media | H | H | P3-B engine adapter behind a feature; measured spike; owner licensing decision | playback agent / owner | **active** |
| R2 | API behaviour differs from the documented contract (Ferrofin/Jellyfin drift) | H | H | P3-A live lab with pinned Ferrofin v1.5.3; compatibility matrix; contract tests | API agent | **active** |
| R3 | libmpv GPL licensing incompatible with MIT distribution | H | H | keep engine optional; evaluate LGPL `-Dgpl=false` build; decision recorded before shipping | owner | **blocked on owner** |
| R4 | Keyboard/D-pad input not delivered by `dioxus-native` → no TV or keyboard story | H | M | P3-B renderer investigation; platform input bridge if needed; do not advertise TV | coordinator | active |
| R5 | Mock server too weak → silent paging/playback/resume regressions | M | H | P5-A query-aware mock + fault injection | platform agent | **active** |
| R6 | No supply-chain gates on a public repo | H | M | cargo-audit/deny, secret scan, SBOM, SHA-pinned actions (P6) | coordinator | active |
| R7 | Disk exhaustion on the 16 GB dev machine (19 GiB free) | M | M | shared target, no duplicate builds, `.lab/` gitignored, monitor free space | coordinator | active |
| R8 | Data migration breaks an upgrade | M | H | forward-compatible migrations, upgrade test in release gate | coordinator | planned |
| R9 | Token exposure via diagnostics/logs | L | H | redaction tests, no telemetry, user-initiated bundles | coordinator | partially mitigated |
| R10 | macOS CI unavailable → UI regressions merge unseen | M | M | re-test macOS runner now the repo is public; otherwise manual protocol before release | coordinator | active |
| R11 | Single-maintainer bus factor / review rubber-stamping | M | M | independent QA reviewer role; self-review flagged in PR body | owner | accepted |
| R12 | Scope creep (Live TV, casting, music) | M | M | out of scope in ROADMAP; issues rejected with reference to this row | coordinator | controlled |
| R13 | Platform claims outrun evidence | M | H | evidence levels E0–E4 in PLATFORM_SUPPORT; release gate checks them | coordinator | controlled |
| R14 | `quick-xml 0.30` advisories (RUSTSEC-2026-0194/-0195, high) in the Linux UI stack | L | M | triaged: reached only via build-time Wayland codegen and local D-Bus introspection, never server data; ignores carry issue #10 and expire 2027-03-01 | coordinator | **accepted with expiry** |
| R15 | Dependency graph / dependency-review API unavailable (403) on this repository | M | L | keep the job honest and non-required; secret scanning + push protection enabled; owner can enable dependency graph in repo settings | coordinator / owner | open |

Escalation: any risk moving to impact H with no mitigation triggers a status update and an owner
decision request before further feature work.
