# 0002 — chrono (no default features) joins magpie-core's runtime deps

Status: accepted · Date: 2026-07-29 · Task: ROADMAP 1.1

## Context

ARCHITECTURE.md § 3.2 specifies transaction dates as civil dates (`NaiveDate`),
which is chrono's type. CODEBASE_GUIDE.md's dependency rules predate Phase 1 and
listed core's allowed external deps as "serde, uuid, thiserror only", while
CLAUDE.md hard rule 2 bans only `chrono::Utc::now` (clock access) in core — not
chrono's pure date types. Hand-rolling a civil-date type (leap years, month
lengths, parsing) would be more defect-prone than the crate the architecture
document already names.

## Decision

`magpie-core` may depend on `chrono` with `default-features = false` and only
the `serde` feature enabled. No `clock`/`now` feature is ever enabled in core;
`chrono::Utc::now` (or any clock API) in core remains a defect. Time still
enters core only as parameters. `proptest` is added as a dev-dependency of core
for the serde round-trip and invariant property tests (dev-deps need no ADR;
recorded here for completeness).

## Consequences

- CODEBASE_GUIDE.md dependency rules now read "serde, uuid, thiserror, chrono
  (no default features)" for core.
- deny.toml continues to ban I/O crates from core; chrono without default
  features pulls no clock/IO machinery.
