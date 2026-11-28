# ADR-0002: Domain/API model separation

Status: **accepted**

## Context

Jellyfin-compatible responses are wide, versioned and partly optional. Domain code (browsing,
queueing, playback decisions) must not break when wire fields move, and tests must be able to
construct domain objects without JSON.

## Decision

`crates/ferrofin-api` owns `wire::*` Serde models that mirror the documented JSON exactly.
`crates/domain` owns the types the rest of the app uses. Conversion lives in the API crate
(`From<wire::…> for domain::…` plus explicit `convert` helpers for lists), so the API crate is
the only crate that knows both shapes.

Rules:

- Wire models are `pub` for testing but never exported through `app-core`'s API.
- Unknown fields are ignored; unknown enum values fall back to `Unknown` variants rather than
  failing the whole response.
- Missing optional data becomes `Option`, never a fabricated value.

## Consequences

- Slightly more code (mapping layer) but a stable domain surface.
- API changes are localised and covered by fixture tests.
