# CLAUDE.md

Operating instructions for Claude Code (and other automated agents) working in this
repository. Read ARCHITECTURE.md before making any change to `magpie-core`.

## Project snapshot

- **What**: Magpie — local-first, event-sourced envelope budgeting (YNAB-style).
- **Language**: Rust (workspace), edition 2021, MSRV pinned in `rust-toolchain.toml`.
- **Layout**: Cargo workspace under `crates/`. See CODEBASE_GUIDE.md for the map.
- **Docs precedence**: ARCHITECTURE.md > CODEBASE_GUIDE.md > code comments.

## Commands

```bash
cargo build --workspace                 # build everything
cargo test --workspace                  # full test suite (must pass before any commit)
cargo test -p magpie-core               # domain tests only (fast; run constantly)
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all                         # required before commit
cargo test -p magpie-core golden        # golden budget-math scenarios
cargo test -p magpie-core prop_         # property tests (replay determinism)
scripts/dev-server.sh                   # run magpie-server against local Postgres (docker compose up -d db first)
scripts/rebuild-readmodels.sh           # drop + replay read models on dev db
```

Never use `cargo test -- --ignored` selectively to skip failing tests. If a test fails
and the fix is out of scope, stop and report; do not mark it `#[ignore]`.

## Hard rules (non-negotiable)

1. **No floats for money.** Any `f32`/`f64` touching an amount is a defect. Amounts are
   `Money(i64)` minor units. The `magpie_lints::float_money` lint enforces this — a
   source-level scan asserted from `magpie-lints` tests (runs on stable under plain
   `cargo test`, so CI catches it). Do not exempt code from it or weaken its test.
2. **`magpie-core` stays pure.** No `std::fs`, `std::net`, `tokio`, `chrono::Utc::now`,
   `rand` (except via injected `EventIdGen`), or any I/O in `magpie-core`. Time and IDs
   enter as parameters.
3. **Invariants live in one place.** Budget math (rollover, RTA, credit-card moves,
   overspending) is implemented only in `magpie-core::engine`. Servers, clients, and
   importers must never re-derive these numbers.
4. **Event schema is frozen per version.** Adding/changing an `EventKind` or its fields
   requires: ADR in `docs/adr/`, ARCHITECTURE.md § 4 update, migration test proving old
   logs still replay. All in the same PR, or don't do it.
5. **Append-only.** Never write code that deletes or rewrites rows in the `events`
   table. Compaction happens only via the snapshot mechanism in `magpie-server::snapshot`.
6. **Determinism.** `rebuild()` must equal incremental application. If you touch the
   engine or read models, run `cargo test -p magpie-core prop_replay_determinism`.
7. **No new runtime dependencies** without an ADR. Dev-dependencies are fine.
8. **Migrations are forward-only** (`magpie-store/migrations`, sqlx). Never edit an
   applied migration; add a new one.
9. **Docs sync on every change.** Any change (code, config, scripts, process) must be
   reflected in the docs in the same PR: review CLAUDE.md, README.md, ROADMAP.md, and
   everything under `docs/` (ARCHITECTURE.md, CODEBASE_GUIDE.md, `docs/adr/`, etc.)
   and update whichever are affected. If none are affected, state that explicitly in
   the PR description. A PR that changes behavior but leaves the docs stale is
   incomplete.

## Testing policy

- Every engine change needs a golden scenario in `crates/magpie-core/tests/golden/`.
  Golden scenarios are TOML files: a list of events + expected `month_summary` /
  `rta` outputs. Add a scenario reproducing the behavior BEFORE changing the engine.
- Bug fixes require a regression test that fails on the pre-fix code.
- Property tests (proptest) cover: replay determinism, transfer-pair symmetry,
  sum(available) + rta == cash-in-budget-accounts (the "conservation law").
  If the conservation law test fails, the engine is wrong — never adjust the test.
- Target: `magpie-core` line coverage ≥ 90%. Other crates: best effort.

## Workflow expectations

- **Branching**: work on `agent/<short-task-name>`. Never commit directly to `main`.
- **Commits**: conventional commits (`feat:`, `fix:`, `refactor:`, `test:`, `docs:`).
  Small, coherent commits; each must build and pass `cargo test -p magpie-core`.
- **PR checklist** (include verbatim in PR description, checked):
  - [ ] `cargo test --workspace` passes
  - [ ] `cargo clippy --workspace --all-targets -- -D warnings` clean
  - [ ] `cargo fmt --all` applied
  - [ ] No change to §4/§5 of ARCHITECTURE.md, or ADR included
  - [ ] Golden/regression tests added for behavior changes
  - [ ] Docs synced: CLAUDE.md, README.md, ROADMAP.md, and `docs/` reviewed and
        updated (or explicitly noted as unaffected)
- **Scope discipline**: implement exactly the roadmap item or issue assigned. If you
  discover adjacent problems, file them as TODO entries in `docs/BACKLOG.md` rather
  than expanding the diff.
- **When blocked or uncertain** about domain semantics (especially credit-card or
  overspending edge cases): stop, write the ambiguity into the PR description as an
  open question, and choose the interpretation already encoded in golden tests.

## Things agents get wrong in this codebase — check yourself

- Transfers between two on-budget accounts must have NO category. The type system
  allows it; the engine rejects it at validation. Don't "fix" the validator.
- `AllocationSet` is absolute, not a delta. Moving money = two absolute sets.
- Cash overspending resets to zero at month rollover and hits next month's RTA.
  Credit overspending rolls forward on the payment category. These are different
  on purpose. See ARCHITECTURE.md § 5 before touching either.
- `Month` arithmetic: use `Month::succ()` / `Month::pred()`; never construct months
  via string manipulation or chrono date math.
- Split transactions: the parent's amount must equal the sum of legs; the parent has
  no category, legs do. Validation lives in `magpie-core::validate`.
- SQLite on clients uses the same read-model schema as Postgres via sqlx `Any` is NOT
  used — there are two migration sets (`migrations/sqlite`, `migrations/postgres`).
  Change both or neither.

## Environment

- Local dev DB: `docker compose up -d db` (Postgres 16, port 5433).
- `DATABASE_URL` for sqlx macros is set in `.env` (checked in, points at dev db).
- CI mirrors the commands above; see `.github/workflows/ci.yml`.
- Do not run destructive commands against anything other than the docker dev db.

## Definition of done for a roadmap task

Code + tests + docs updated + PR checklist green + ROADMAP.md checkbox ticked in the
same PR. A task is not done because the code compiles; it is done when the acceptance
criteria listed in ROADMAP.md for that task are demonstrably met by tests.
