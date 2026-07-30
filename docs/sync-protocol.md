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

## Client sync round

One `magpie sync` round (`magpie-sync/src/client.rs` + CLI orchestration in
`magpie-cli/src/commands/sync.rs`):

1. **Push** the pending queue (`seq IS NULL`, lamport order); record the
   returned assignments (`assign_seq` — the one permitted event-row update).
2. **Pull** with `since_seq = <persisted cursor>` (`sync_cursor` in
   `client_meta`); drop events whose ids are already local (own pushes come
   back on the wire), append the rest, persist the highest seq seen as the
   new cursor.
3. **Rebuild**: refold state leniently in replay order — an event that no
   longer validates under the global order (e.g. an edit of a transaction an
   earlier-seq event deleted) is a deterministic LWW loser and is skipped.
   Every device sees the same seq order, so every device skips the same
   events and states converge.

Each step is idempotent, so a client killed mid-round just repeats the round.
The phase-4 exit-criteria test (`magpie-cli/tests/crash_injection.rs`) proves
it: `MAGPIE_SYNC_CRASH_AT=<point>` makes the CLI die (exit 9, no cleanup) at
any of the round's intermediate states, and a restarted sync converges with
no duplicate or lost events.

## GET /v1/budgets/{budget_id}/snapshot — bootstrap

Response (`SnapshotResponse`):

```json
{ "snapshot": { "seq": 10005, "state": { /* serialized BudgetState */ } },
  "events": [ /* events with seq > snapshot.seq, ascending */ ] }
```

- `snapshot` is `null` for budgets that have never crossed the compaction
  threshold — bootstrap is then just a full pull.
- Compaction is lazy: when this endpoint finds ≥ 10,000 events past the
  latest snapshot it folds them (leniently, same LWW-loser skips as client
  replay) and writes a new snapshot before answering
  (`magpie-server::snapshot`, the only sanctioned compaction mechanism).
- A fresh device (`budget join`, empty log, no cursor) calls this instead of
  pulling: it stores the snapshot locally, appends the tail, and sets its
  cursor to the highest seq seen. All later syncs are incremental pulls.
