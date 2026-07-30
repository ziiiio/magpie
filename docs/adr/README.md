# Architecture decision records

One file per decision, named `NNNN-short-title.md`, numbered sequentially.
Required for: event-schema changes, invariant changes (ARCHITECTURE.md § 4/§ 5),
new runtime dependencies, feature flags. Keep each ADR short: context,
decision, consequences.

Index:
- 0001 — "Magpie" is a placeholder name
- 0002 — chrono (no default features) joins magpie-core's runtime deps
- 0003 — sqlx + tokio become magpie-store's runtime deps
- 0004 — clap (derive) + uuid v7 generation in magpie-cli
- 0005 — axum (server) + reqwest (CLI) for Phase 4 sync
- 0006 — `import_id` field on `Transaction` (event-schema change)
