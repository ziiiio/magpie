# 0005 — axum (server) + reqwest (CLI) for Phase 4 sync

Status: accepted · Date: 2026-07-29 · Tasks: ROADMAP 4.1–4.3

## Context

Phase 4 adds the HTTP sync surface CODEBASE_GUIDE already prescribes: an axum
server (`magpie-server`) and a reqwest transport in the CLI (`magpie-sync`
stays transport-free). Hard rule 7 requires the ADR.

## Decision

- `axum` serves `/v1` in magpie-server (with `tokio/net`). Server tests drive
  the `Router` in-process via `tower::ServiceExt::oneshot` (dev-deps: tower,
  http-body-util) — no HTTP client dependency in the server crate, keeping
  deny.toml's reqwest wrapper list at `magpie-cli` only.
- `reqwest` (rustls, json) is the CLI's transport for push/pull (task 4.2).
- Auth v1: a single opaque bearer token per server from `MAGPIE_TOKEN`
  (ARCHITECTURE § 7 "bearer tokens, opaque, server-side sessions" —
  interpreted minimally: one shared credential, matching the v1 single-
  credential-per-budget non-goal; session storage can come later without
  protocol changes).
- The server does NOT re-validate events against replayed state on ingest in
  v1: logs are validated client-side through `BudgetState::apply`, and the
  admin rebuild path already surfaces corrupt logs. Recorded here as a
  deliberate trust boundary to revisit before multi-tenant exposure
  (BACKLOG entry).

## Consequences

- deny.toml already scopes axum to magpie-server and reqwest to magpie-cli.
- docs/sync-protocol.md starts documenting the wire format for real.
