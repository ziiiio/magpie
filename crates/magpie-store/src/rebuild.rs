//! Drop-and-replay: fold a budget's full event log into a fresh
//! `BudgetState`, then rebuild its read models from scratch.

use magpie_core::ids::BudgetId;
use magpie_core::state::BudgetState;
use sqlx::Row;

use crate::error::StoreError;
use crate::event_log::EventLog;
use crate::read_models::{PostgresReadModels, SqliteReadModels};
use crate::{PostgresEventLog, SqliteEventLog};

/// Fold every event of `budget` (replay order) into a fresh state.
///
/// # Errors
/// [`StoreError`] on read failure; [`StoreError::Projection`] when a stored
/// event no longer validates (log corruption — should be impossible for logs
/// written through core validation).
pub async fn replay<L: EventLog + Sync>(
    log: &L,
    budget: BudgetId,
) -> Result<BudgetState, StoreError> {
    let mut state = BudgetState::new();
    for event in log.read_all(budget).await? {
        state.apply(&event)?;
    }
    Ok(state)
}

/// Lenient replay for synced multi-device logs: fold in replay order,
/// deterministically SKIPPING events that no longer validate (an event can
/// lose an LWW race — e.g. an update to a transaction another device's
/// earlier-seq event deleted). Every device sees the same seq order, so
/// every device skips the same events and states converge (ARCHITECTURE § 7
/// conflict policy).
///
/// # Errors
/// [`StoreError`] on read failure only — validation failures are collected,
/// not raised.
pub async fn replay_lenient<L: EventLog + Sync>(
    log: &L,
    budget: BudgetId,
) -> Result<(BudgetState, Vec<(magpie_core::ids::EventId, String)>), StoreError> {
    replay_lenient_onto(BudgetState::new(), log, budget).await
}

/// [`replay_lenient`], folding onto a base state (a snapshot) instead of a
/// fresh one. The log must only hold events past the snapshot's seq (plus
/// pending), which is exactly what a snapshot-bootstrapped client stores.
///
/// # Errors
/// [`StoreError`] on read failure only — validation failures are collected,
/// not raised.
pub async fn replay_lenient_onto<L: EventLog + Sync>(
    mut state: BudgetState,
    log: &L,
    budget: BudgetId,
) -> Result<(BudgetState, Vec<(magpie_core::ids::EventId, String)>), StoreError> {
    let mut skipped = Vec::new();
    for event in log.read_all(budget).await? {
        if let Err(err) = state.apply(&event) {
            skipped.push((event.id, err.to_string()));
        }
    }
    Ok((state, skipped))
}

/// Rebuild one budget's SQLite read models from its log.
///
/// # Errors
/// [`StoreError`] on read or write failure.
pub async fn rebuild_sqlite(
    log: &SqliteEventLog,
    models: &SqliteReadModels,
    budget: BudgetId,
) -> Result<BudgetState, StoreError> {
    let state = replay(log, budget).await?;
    models.rebuild(budget, &state).await?;
    Ok(state)
}

/// Outcome of a full-database rebuild.
#[derive(Debug, Default)]
pub struct RebuildReport {
    /// Budgets rebuilt successfully.
    pub rebuilt: usize,
    /// Budgets whose logs failed to replay (id + error text). Raw test
    /// fixtures or corruption — surfaced, not fatal, so one bad log cannot
    /// block rebuilding every other budget.
    pub failed: Vec<(BudgetId, String)>,
}

/// Rebuild every budget found in a Postgres event log (admin tooling; used
/// by `scripts/rebuild-readmodels.sh`). Per-budget replay failures are
/// collected in the report rather than aborting the run.
///
/// # Errors
/// [`StoreError`] on database-level failure (listing budgets, writing rows).
pub async fn rebuild_postgres_all(log: &PostgresEventLog) -> Result<RebuildReport, StoreError> {
    let models = PostgresReadModels::new(log.pool().clone());
    let rows = sqlx::query("SELECT DISTINCT budget_id FROM events ORDER BY budget_id")
        .fetch_all(log.pool())
        .await?;
    let mut report = RebuildReport::default();
    for row in rows {
        let budget = BudgetId(row.get("budget_id"));
        match replay(log, budget).await {
            Ok(state) => {
                models.rebuild(budget, &state).await?;
                report.rebuilt += 1;
            }
            Err(err @ StoreError::Projection(_)) => {
                report.failed.push((budget, err.to_string()));
            }
            Err(err) => return Err(err),
        }
    }
    Ok(report)
}
