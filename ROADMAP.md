# ROADMAP.md

Phased build plan. Each task is sized for one agent session/PR, has explicit
acceptance criteria, and lists its dependencies. Work strictly in order within a
phase; phases may not begin until the previous phase's exit criteria are met.

Conventions:
- `[ ]` open, `[x]` done (tick in the same PR that completes the task; see CLAUDE.md).
- "AC" = acceptance criteria. A task is done only when every AC is met by tests or
  demonstrable artifacts, not by assertion.

---

## Phase 0 — Scaffolding

- [x] **0.1 Workspace skeleton**
  Create the Cargo workspace, crate stubs per CODEBASE_GUIDE.md, CI workflow
  (fmt + clippy -D warnings + test), rust-toolchain.toml, docker-compose (Postgres 16).
  AC: `cargo test --workspace` and CI pass on empty crates; dependency rules encoded
  in `deny.toml`.

- [x] **0.2 Core primitives**
  `Money(i64)`, `Month`, UUIDv7 id newtypes, `CoreError`.
  AC: unit tests for Money arithmetic (overflow = checked), Month succ/pred across
  year boundary; `magpie_lints::float_money` lint fires on a fixture crate.

## Phase 1 — Domain core (the product)

- [x] **1.1 Entities + events**
  Implement `entities.rs`, `event.rs` (full `EventKind` per ARCHITECTURE.md § 4),
  serde round-trip.
  AC: serde JSON round-trip property test for every `EventKind` variant.

- [x] **1.2 State application + validation**
  `BudgetState::apply(event)` with tombstones, transfer-pair mirroring, split-sum and
  transfer-category validation.
  AC: invalid events return typed errors (never panic); transfer legs stay symmetric
  under a property test.

- [x] **1.3 Engine: activity + carryover**
  Monthly activity per category (incl. splits, on/off-budget transfer rules) and
  carryover with cash-overspend reset.
  AC: golden scenarios `01_basic_month`, `02_rollover`, `03_cash_overspend` pass.

- [x] **1.4 Engine: Ready to Assign**
  Incremental RTA per § 5.
  AC: golden `04_rta_multi_month`; conservation-law property test
  (`sum(available) + rta == cash in budget accounts`) passes on random event streams.

- [x] **1.5 Engine: credit cards**
  Payment-category pairing lifecycle + funded-portion moves + credit overspend
  rollforward.
  AC: golden `05_cc_basic`, `06_cc_overspend`, `07_cc_payment_transfer`;
  conservation law still holds with card accounts in the stream.

- [x] **1.6 Queries**
  `month_summary`, `account_balance`, month-range iteration, back-dated transaction
  effects.
  AC: golden `08_backdated_txn` shows a past-dated event correctly shifting all
  later months; query API documented in rustdoc.

**Phase 1 exit criteria**: core coverage ≥ 90%; `prop_replay_determinism` green;
no I/O deps in magpie-core (`cargo tree` check in CI).

## Phase 2 — Persistence

- [x] **2.1 Event log (SQLite + Postgres)**
  Append/read APIs, dual migration sets, pending (`seq NULL`) support on SQLite.
  AC: e2e test appends 1k events on both engines and reads them back in order.

- [x] **2.2 Read models + rebuild**
  Incremental projection of `Changes`; `rebuild()` drop-and-replay.
  AC: property test `incremental == rebuild` on randomized streams against SQLite;
  `scripts/rebuild-readmodels.sh` works on dev Postgres.

- [x] **2.3 Snapshotting**
  Serialize `BudgetState` snapshot + tail replay bootstrap.
  AC: bootstrap from snapshot equals full replay (test with 10k+ event fixture).

## Phase 3 — Reference client (single device)

- [x] **3.1 CLI: budget/account/category CRUD**
  AC: e2e script creates a budget, accounts, category groups; `report month` renders
  a month summary table matching a golden scenario.

- [x] **3.2 CLI: transactions**
  Add/edit/delete, splits, transfers, cleared/reconcile flow, amount parsing to cents.
  AC: e2e covers a transfer pair and a 3-leg split; reconcile emits adjustment txn.

- [x] **3.3 CLI: allocation UX**
  Assign, move (two atomic `AllocationSet`s), month navigation, RTA display.
  AC: moving money never changes RTA (test); assigning changes RTA by exact amount.

**Phase 3 exit criteria**: a full month of budgeting is doable end-to-end offline with
the CLI against local SQLite.

## Phase 4 — Sync

- [x] **4.1 Server: auth + event ingest**
  Token auth, `POST events` with idempotent seq assignment (advisory lock),
  `GET events?since_seq`.
  AC: concurrent pushes from two simulated devices interleave with no seq gaps/dupes
  (loom or integration test); replayed push is a no-op.

- [ ] **4.2 Client sync state machine**
  Pending queue, push/pull, cursor persistence, LWW application of remote events.
  AC: e2e two-device test: divergent offline edits on both devices converge to
  identical `month_summary` on both after sync.

- [ ] **4.3 Snapshot bootstrap endpoint**
  AC: fresh device bootstraps a 10k-event budget via snapshot + tail in < 2s locally.

**Phase 4 exit criteria**: kill -9 the client mid-sync at any point; restart converges
with no duplicate or lost events (crash-injection test).

## Phase 5 — Import

- [ ] **5.1 Pipeline + generic CSV parser**
  Staging model, normalize stage, column-mapping config for generic CSV.
  AC: fixture statement imports to staged transactions with correct signs/dates.

- [ ] **5.2 Dedupe/match**
  Amount + ±3-day window + account matching, `import_id` linkage.
  AC: re-importing the same file is a full no-op; fixture with 2 near-duplicates
  matches exactly the intended pairs.

- [ ] **5.3 OFX + QIF parsers; payee rules**
  AC: fixtures for both formats; payee-rule engine auto-categorizes a repeat payee
  learned from history (test with seeded ledger).

- [ ] **5.4 Citibank SG PDF adapter (optional)**
  Wrap the existing `citi_statement_to_csv` approach as a `StatementParser`.
  AC: known 66-transaction fixture statement round-trips with zero mismatches.

## Phase 6 — Reports & polish

- [ ] **6.1 Net worth + spending reports** (core math + CLI rendering)
  AC: golden fixtures for both across a 6-month ledger incl. tracking accounts.
- [ ] **6.2 Age of money**
  AC: matches hand-computed FIFO result on a golden fixture.
- [ ] **6.3 Export** (full-fidelity JSON event log export/import)
  AC: export -> fresh import -> identical rebuild hashes.

## Phase 7 — v2 candidates (do not start; design ADRs only)

- Goals/targets per category (monthly funding, target-by-date)
- Web client (WASM core + IndexedDB/OPFS SQLite)
- Mobile client
- Bank aggregator adapter (Finverse/SaltEdge for SG)
- Shared budgets / multi-credential
- Multi-currency budgets

---

## Standing rules for agents executing this roadmap

1. One task per PR. Do not batch tasks even if adjacent.
2. If an AC is ambiguous, encode your interpretation as a test and flag it in the PR
   description as an open question — the test becomes the spec once merged.
3. If a task reveals that an earlier design decision is wrong, stop; write an ADR
   proposal in `docs/adr/` and a BACKLOG.md entry instead of refactoring mid-task.
4. Update this file's checkboxes only in the PR that satisfies the ACs.
