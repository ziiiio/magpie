# 0004 — clap (derive) + uuid v7 generation in magpie-cli

Status: accepted · Date: 2026-07-29 · Task: ROADMAP 3.1

## Context

Phase 3 builds the reference client. CODEBASE_GUIDE already prescribes
clap-derive subcommand groups; hard rule 7 requires the ADR.

## Decision

- `clap` (derive feature) parses the CLI surface.
- `uuid`'s `v7` feature is enabled in magpie-cli: the CLI is a writing client,
  and clients generate UUIDv7 ids (ARCHITECTURE § 3.2). Core continues to
  receive ids as parameters only.
- The client keeps one budget per SQLite file. Client-only metadata
  (budget id, device id, settings cache) lives in a `client_meta` table
  created by the CLI itself — NOT in magpie-store's migration sets, which
  stay mirrored between engines (CLAUDE.md "change both or neither" applies
  to shared schema; `client_meta` has no server counterpart).

## Consequences

- deny.toml unchanged (clap is not a restricted crate).
- Every CLI command replays state, validates the event through
  `BudgetState::apply`, appends to the event log, and projects read models —
  the same pipeline sync will use.
