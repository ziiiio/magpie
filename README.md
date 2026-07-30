# Magpie

A local-first, event-sourced envelope budgeting system in the spirit of
You Need A Budget: zero-based budgeting, credit-card-aware category math,
offline clients, background sync.

> Magpies hoard shiny things. This one helps you decide what every dollar does
> before you spend it. (Name is a placeholder — rename freely; see `docs/adr/0001`.)

## Why this exists

- **Every dollar gets a job.** Money in on-budget accounts is assigned to category
  envelopes; Ready to Assign is what's left.
- **Local-first.** The app is fully usable offline; the server only reconciles
  event logs between devices.
- **Auditable by construction.** All writes are immutable events. Balances are
  derived, deterministic, and rebuildable from the log at any time.

## Status

Pre-1.0, built milestone-by-milestone via an automated agent workflow.
See ROADMAP.md for current phase and acceptance criteria.

## Repository documents

| File | Purpose | Audience |
|---|---|---|
| ARCHITECTURE.md | System design, domain model, normative invariants | Humans + agents (read first) |
| CLAUDE.md | Agent operating rules: commands, hard rules, workflow | Automated agents |
| CODEBASE_GUIDE.md | Directory map, dependency rules, "where does X go" | Anyone editing code |
| ROADMAP.md | Phased plan with per-task acceptance criteria | Task assignment |
| docs/adr/ | Architecture decision records | Change history |

## Quick start (dev)

Prerequisites: Rust (see `rust-toolchain.toml`), Docker.

```bash
git clone <repo-url> magpie && cd magpie
docker compose up -d db          # Postgres 16 on :5433
cargo build --workspace
cargo test --workspace           # full suite
scripts/dev-server.sh            # run the sync server locally
```

Reference client (CLI):

```bash
cargo run -p magpie-cli -- budget create "Household" --currency SGD
cargo run -p magpie-cli -- account add "DBS Checking" --kind checking
cargo run -p magpie-cli -- txn add --account "DBS Checking" --amount -12.50 \
    --payee "Kopitiam" --category "Eating out" --date 2026-07-27
cargo run -p magpie-cli -- report month 2026-07
cargo run -p magpie-cli -- import --account "DBS Checking" --file statement.csv
cargo run -p magpie-cli -- sync --server http://127.0.0.1:8080 --token "$MAGPIE_TOKEN"
cargo run -p magpie-cli -- export --out budget-backup.json   # restore: budget restore <file>
```

A second device joins an existing budget with `budget join <id>` (the id is
printed by `budget show`) and pulls the history on its first `sync`.

(Amounts on the CLI surface are parsed to integer cents immediately; the core never
sees floats.)

## Workspace at a glance

```
crates/
  magpie-core     pure domain: entities, events, budget engine   <- the product
  magpie-store    sqlite/postgres event log + read models
  magpie-sync     protocol types + client sync state machine
  magpie-server   axum sync/API server
  magpie-import   CSV/OFX/QIF statement import pipeline
  magpie-cli      reference client + admin tooling
  magpie-lints    custom lints (float_money, core purity)
```

Details in CODEBASE_GUIDE.md.

## Design highlights

- **Integer money everywhere** (`Money(i64)` minor units). Floats are a lint error.
- **Event-sourced**: append-only per-budget log; read models are disposable and
  rebuilt by replay. CI property-tests replay determinism and the conservation law
  `sum(category available) + ready_to_assign == cash in budget accounts`.
- **Credit cards done right**: each card pairs with a payment category; categorized
  card spending automatically funds the payment. Cash vs credit overspending have
  deliberately different rollover semantics (ARCHITECTURE.md § 5).
- **Simple sync**: state-based events, server-assigned sequence, last-writer-wins per
  field. No CRDTs in v1 — budgets are single-user or household-scale.

## Contributing / agent workflow

All work is scoped by ROADMAP.md tasks and governed by CLAUDE.md. In short:
branch from `main` as `agent/<task>`, keep `magpie-core` pure, add golden tests for
any engine behavior, and never modify the event schema without an ADR.

## License

TBD (decide before first public release; tracked in docs/BACKLOG.md).
