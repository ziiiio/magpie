# CODEBASE_GUIDE.md

A map of the repository: where things live, where new code goes, and how the crates
depend on each other. Structural companion to ARCHITECTURE.md (which explains *why*).

## Workspace layout

```
magpie/
├── Cargo.toml                  # workspace root
├── rust-toolchain.toml
├── ARCHITECTURE.md             # system design + invariants (normative)
├── CLAUDE.md                   # agent operating instructions
├── CODEBASE_GUIDE.md           # this file
├── README.md
├── ROADMAP.md                  # phased plan with acceptance criteria
├── docs/
│   ├── adr/                    # architecture decision records (NNNN-title.md)
│   ├── BACKLOG.md              # out-of-scope discoveries, filed by agents
│   └── sync-protocol.md        # wire-level detail for /v1 endpoints
├── scripts/
│   ├── dev-server.sh
│   └── rebuild-readmodels.sh
├── docker-compose.yml          # dev Postgres
├── .github/workflows/ci.yml
└── crates/
    ├── magpie-core/            # PURE domain: entities, events, engine, validation
    ├── magpie-store/           # persistence: event log + read models (sqlite/postgres)
    ├── magpie-sync/            # sync protocol types + client-side sync state machine
    ├── magpie-server/          # axum HTTP server: auth, event ingest, snapshots
    ├── magpie-import/          # statement parsing, normalization, dedupe, rules
    ├── magpie-cli/             # reference client / admin tooling (also the v1 UI)
    └── magpie-lints/           # custom lints (float_money, core purity)
```

## Dependency rules (enforced by `cargo deny` + review)

```
magpie-core      -> (nothing internal; serde, uuid, thiserror, chrono [no default features] only — ADR 0002)
magpie-store     -> core
magpie-sync      -> core
magpie-import    -> core
magpie-server    -> core, store, sync
magpie-cli       -> core, store, sync, import
```

Arrows point at allowed dependencies. Anything not listed is forbidden. In particular:
core depends on no other workspace crate, and no runtime code depends on
`magpie-server` (sole exception: `magpie-cli` has a *dev*-dependency on it so the
two-device e2e sync test can drive an in-process server).

## Crate-by-crate

### magpie-core
- `src/money.rs` — `Money(i64)`, currency-agnostic arithmetic, formatting hooks.
- `src/month.rs` — `Month` type, `succ`/`pred`, ranges.
- `src/ids.rs` — UUIDv7 id newtypes per entity + the `EventIdGen` injection point.
- `src/error.rs` — `CoreError` (thiserror; validation errors are values).
- `src/entities.rs` — Budget, Account, Payee, Category, Transaction structs.
- `src/event.rs` — `Event`, `EventKind` (exhaustive enum; see ARCHITECTURE.md § 4).
- `src/state.rs` — `BudgetState`: entity maps + apply(event) -> Result<Changes>.
- `src/engine/` — THE budget math:
  - `activity.rs` — per-category monthly activity incl. credit-card pairing
  - `carryover.rs` — rollover + overspending semantics
  - `rta.rs` — Ready to Assign
  - `queries.rs` — `month_summary`, `account_balance` query API
  - `reports.rs` — net worth per month, spending by category (ROADMAP 6.x)
  - `age.rs` — Age of Money (FIFO over the cash pool; module docs are the
    normative algorithm, golden `10_age_of_money.toml` pins it)
- `src/validate.rs` — event validation (transfer/category rules, split sums).
- `tests/golden/` — TOML scenario files + `golden.rs` runner.
- `tests/prop_*.rs` — property tests (determinism, conservation law).

New domain behavior goes here and only here.

### magpie-store
- `src/event_log.rs` — append + read APIs over `events` table.
- `src/read_models.rs` — incremental projection: `apply_changes(Changes)`.
- `src/rebuild.rs` — drop-and-replay.
- `migrations/sqlite/`, `migrations/postgres/` — parallel, forward-only. Change both.

### magpie-sync
- `src/protocol.rs` — request/response types for /v1 (shared client/server).
- `src/client.rs` — pending-event queue, push/pull state machine, cursor tracking.
- No transport here; transport lives in callers (cli uses reqwest, server uses axum).

### magpie-server
- `src/routes/` — `events.rs` (push/pull), `snapshot.rs` (bootstrap); the
  bearer-token check lives in `routes/mod.rs`.
- `src/seq.rs` — per-budget monotonic sequence assignment (single-writer per budget
  via Postgres advisory lock).
- `src/snapshot.rs` — compaction (lazily, when the bootstrap endpoint finds
  ≥ 10k un-snapshotted events).

### magpie-import
- `src/staging.rs` — `StagedTransaction` + `ImportError` (the currency every
  stage speaks).
- `src/parsers/` — one module per format (`csv_generic.rs`, `ofx.rs`, `qif.rs`) each
  implementing `StatementParser`. The CSV reader is a hand-rolled RFC-4180
  subset — no csv crate (dependency rules); sign conventions are handled by
  `CsvMapping`/`AmountMapping` so staged amounts are always negative=outflow.
- `src/normalize.rs`, `src/dedupe.rs`, `src/rules.rs` — pipeline stages.
- `tests/fixtures/` — anonymized sample statements per parser.

New bank formats: add a parser module + fixture + registry entry in `src/parsers/mod.rs`.
Nothing else should need to change.

### magpie-cli
- `src/commands/` — `budget.rs` (incl. group/category CRUD and `restore`),
  `account.rs`, `txn.rs` (incl. reconcile), `allocate.rs` (assign/move/rta),
  `sync.rs`, `import.rs`, `report.rs` (month/net-worth/spending/age),
  `export.rs` (full-fidelity JSON event log). One file per subcommand
  group, clap-derive.
- The CLI is the v1 reference client: it exercises every core API and is used by
  integration tests: `tests/e2e.rs` (single-device CRUD + reports over SQLite),
  `tests/sync_e2e.rs` (two devices + in-process server; ROADMAP 4.2 AC),
  `tests/bootstrap_e2e.rs` (10k-event snapshot bootstrap; 4.3 AC), and
  `tests/crash_injection.rs` (kill -9 mid-sync; phase 4 exit criteria).

## Where does X go? (quick routing table)

| You are adding... | It goes in |
|---|---|
| A budgeting rule / balance formula | `magpie-core::engine` + golden test |
| A new event type | `magpie-core::event` + ADR + ARCHITECTURE.md § 4 |
| A new API endpoint | `magpie-server::routes` + `magpie-sync::protocol` |
| A bank statement format | `magpie-import::parsers` + fixture |
| A DB index or table | both migration dirs in `magpie-store` |
| A report (net worth, age of money) | `magpie-core::engine::queries` (math) + `magpie-cli::commands::report` (presentation) |
| A CLI flag | `magpie-cli::commands` |
| A cross-cutting decision | `docs/adr/` |
| An out-of-scope discovery | `docs/BACKLOG.md` |

## Naming and style conventions

- Types: `Money`, `Month`, `EventKind::AllocationSet` — no abbreviations in public API.
- Test names: `test_<behavior>_<condition>` e.g. `test_carryover_resets_cash_overspend`.
- Golden scenario files: `NN_short_description.toml`, numbered in dependency order.
- Errors: `thiserror` enums per crate; core returns `CoreError`, never panics on
  invalid events (validation errors are values).
- Feature flags: none in v1. Do not introduce `cfg(feature)` without an ADR.

## Reading order for a new agent session

1. ARCHITECTURE.md § 3–5 (domain + invariants)
2. `magpie-core/src/event.rs` then `engine/` (the code those sections describe)
3. One golden scenario end-to-end (`tests/golden/01_basic_month.toml`)
4. The ROADMAP.md item you were assigned
