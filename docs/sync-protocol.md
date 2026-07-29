# Sync protocol (/v1)

Wire-level detail for the `/v1` endpoints (normative overview:
ARCHITECTURE.md § 7; Rust types: `magpie-sync/src/protocol.rs`). Transport is
HTTPS + JSON. Every request carries `Authorization: Bearer <token>` (opaque
single token v1, ADR 0005); anything else is `401`.

## POST /v1/budgets/{budget_id}/events — push

Body (`PushRequest`):

```json
{ "events": [ { "id": "...", "budget_id": "...", "device_id": "...",
                "lamport": 7, "seq": null, "kind": { "type": "AllocationSet",
                "category_id": "...", "month": "2026-07", "assigned": 50000 } } ] }
```

- `seq` in the request is ignored; the server assigns it under a per-budget
  Postgres advisory lock (single writer per budget → no gaps, no duplicates).
- Idempotent on event `id`: replaying a batch returns the original
  assignments and inserts nothing.
- Events whose `budget_id` differs from the path are `400`.

Response (`PushResponse`), same order as the request:

```json
{ "assigned": [ { "event_id": "...", "seq": 42 } ] }
```

## GET /v1/budgets/{budget_id}/events?since_seq=N — pull

Response (`PullResponse`): synced events with `seq > N`, ascending by `seq`.
`since_seq` defaults to 0 (everything).

## GET /v1/budgets/{budget_id}/snapshot — bootstrap

Arrives with ROADMAP task 4.3: latest snapshot + tail events.
