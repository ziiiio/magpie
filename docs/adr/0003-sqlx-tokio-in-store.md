# 0003 — sqlx + tokio become magpie-store's runtime deps

Status: accepted · Date: 2026-07-29 · Task: ROADMAP 2.1

## Context

Phase 2 gives magpie-store its real persistence: an append-only event log and
read models over SQLite (clients) and Postgres (server), with two parallel
forward-only migration sets (CLAUDE.md hard rule 8; CODEBASE_GUIDE). Hard
rule 7 requires an ADR for new runtime dependencies.

## Decision

- `sqlx` 0.8 (features: `runtime-tokio`, `sqlite`, `postgres`, `uuid`,
  `chrono`, `migrate`, `macros`) is the database layer. Runtime query APIs
  (`sqlx::query`) are used rather than compile-time checked macros so builds
  never require a live DATABASE_URL; `sqlx::Any` is NOT used — SQLite and
  Postgres each get typed pools and their own migration set (CLAUDE.md
  "things agents get wrong").
- `tokio` (rt-multi-thread, macros) is the async runtime for magpie-store and
  its dependents. magpie-core stays sync and pure; CI's cargo-tree purity
  check enforces that.

## Consequences

- deny.toml already restricts tokio/sqlx wrappers to store/server/cli; no
  change needed there.
- The e2e tests for the event log run against in-memory SQLite always, and
  against the docker dev Postgres (`.env` DATABASE_URL); CI gains a
  postgres:16 service container so both engines are exercised on every push.
