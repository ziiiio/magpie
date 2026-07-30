# 0006 — `import_id` field on `Transaction` (event-schema change)

Status: accepted · Date: 2026-07-30 · Tasks: ROADMAP 5.2

## Context

ARCHITECTURE § 8 stage 3 (dedupe/match) links statement lines to ledger
transactions "via `import_id`", but `Transaction` had no such field and the
event schema is frozen per hard rule 4 (ADR + § 4 note + migration test, all
in one PR — this one).

Without persistent linkage, re-importing a statement cannot be a no-op (the
5.2 AC): matching by amount/date alone would re-match different lines on
every run and re-create previously imported transactions.

## Decision

- `Transaction` gains `import_id: Option<String>` with
  `#[serde(default, skip_serializing_if = "Option::is_none")]`:
  - pre-5.2 events (no key) decode to `None` and replay unchanged;
  - transactions never touched by an import re-encode without the key, so
    untouched logs stay byte-identical.
- Id scheme (`magpie_import::dedupe`):
  - `FITID:<bank id>` when the format provides a unique id (OFX);
  - `MAGPIE:<amount minor units>:<ISO date>:<occurrence>` otherwise, where
    `occurrence` numbers identical (amount, date) lines within one statement
    so N genuine duplicates import as N transactions and re-import as 0.
- Matching an existing manually-entered transaction emits a full-value
  `TransactionUpdated` that only adds the `import_id` — no new EventKind
  variants.

## Consequences

- Read models are unaffected (`import_id` is not user-facing); no store
  migration is needed because event payloads live in `kind_json`.
- The pre-5.2 decode + replay guarantee is pinned by
  `magpie-core/tests/event_schema_compat.rs`.
- One-way door: `import_id` strings become part of the permanent log; the
  scheme above is documented so future parsers reproduce it exactly.
