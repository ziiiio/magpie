//! Snapshot compaction (ARCHITECTURE § 7): the ONLY sanctioned compaction
//! mechanism (CLAUDE.md rule 5) — events are never deleted; a snapshot just
//! lets bootstrapping clients skip replaying them.
//!
//! Compaction runs lazily: when the bootstrap endpoint finds ≥ 10,000 events
//! past the latest snapshot, it folds them and writes a new snapshot before
//! answering. Ingest stays write-only-fast; the first bootstrap after a
//! 10k-event stretch pays the fold once (BACKLOG: move to a background job).
//!
//! The fold is LENIENT — it skips events that no longer validate under the
//! global seq order, exactly like client replay — so a snapshot equals the
//! state every client computes (LWW conflict policy, ARCHITECTURE § 7).

use magpie_core::ids::BudgetId;
use magpie_core::state::BudgetState;
use magpie_store::snapshot::Snapshot;
use magpie_store::{EventLog, PostgresEventLog, PostgresSnapshots, StoreError};

/// Un-snapshotted events tolerated before a new snapshot is written.
pub const COMPACT_EVERY: u64 = 10_000;

/// Return the latest snapshot, writing a fresh one first if `budget` has
/// accumulated ≥ [`COMPACT_EVERY`] events past it. `None` when the budget is
/// still too small to deserve one.
///
/// # Errors
/// [`StoreError`] on read or write failure.
pub async fn ensure_current(
    log: &PostgresEventLog,
    budget: BudgetId,
) -> Result<Option<Snapshot>, StoreError> {
    let snapshots = PostgresSnapshots::new(log.pool().clone());
    let latest = snapshots.latest(budget).await?;
    let since = latest.as_ref().map_or(0, |s| s.seq);
    let tail = log.read_since(budget, since).await?;
    if (tail.len() as u64) < COMPACT_EVERY {
        return Ok(latest);
    }

    let mut state = latest.map_or_else(BudgetState::new, |s| s.state);
    let mut seq = since;
    for event in &tail {
        // Lenient fold: LWW losers are skipped, matching client replay.
        let _ = state.apply(event);
        seq = event.seq.expect("read_since returns only synced events");
    }
    snapshots.write(budget, seq, &state).await?;
    Ok(Some(Snapshot { seq, state }))
}
