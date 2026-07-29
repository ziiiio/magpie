//! Per-budget monotonic sequence assignment: single-writer per budget via a
//! Postgres transaction-scoped advisory lock (ARCHITECTURE § 7).
//!
//! Idempotent on event id: an event that already has a seq keeps it, and
//! nothing is re-inserted — a replayed push is a no-op that returns the
//! original assignments.

use magpie_core::event::Event;
use magpie_core::ids::BudgetId;
use magpie_store::StoreError;
use magpie_sync::AssignedSeq;
use sqlx::{PgPool, Row};

/// Advisory-lock key for a budget: the low 64 bits of its UUID (stable,
/// collision-tolerant — a spurious shared lock only serializes two budgets'
/// ingests, never corrupts).
fn lock_key(budget: BudgetId) -> i64 {
    i64::from_ne_bytes((budget.0.as_u128() as u64).to_ne_bytes())
}

/// Ingest a batch: assign the next seqs under the budget's advisory lock and
/// insert the rows; events already present keep their original seq.
///
/// # Errors
/// [`StoreError`] on database failure or out-of-range numerics.
pub async fn ingest(
    pool: &PgPool,
    budget: BudgetId,
    events: &[Event],
) -> Result<Vec<AssignedSeq>, StoreError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(lock_key(budget))
        .execute(&mut *tx)
        .await?;

    let row = sqlx::query("SELECT COALESCE(MAX(seq), 0) AS s FROM events WHERE budget_id = $1")
        .bind(budget.0)
        .fetch_one(&mut *tx)
        .await?;
    let mut next: i64 = row.get("s");

    let mut assigned = Vec::with_capacity(events.len());
    for event in events {
        let existing = sqlx::query("SELECT seq FROM events WHERE id = $1")
            .bind(event.id.0)
            .fetch_optional(&mut *tx)
            .await?;
        if let Some(row) = existing {
            let seq: Option<i64> = row.get("seq");
            let seq = seq.ok_or(StoreError::NumericRange { column: "seq" })?;
            assigned.push(AssignedSeq {
                event_id: event.id,
                seq: u64::try_from(seq).map_err(|_| StoreError::NumericRange { column: "seq" })?,
            });
            continue;
        }
        next = next
            .checked_add(1)
            .ok_or(StoreError::NumericRange { column: "seq" })?;
        sqlx::query(
            "INSERT INTO events (id, budget_id, device_id, lamport, seq, kind_json) \
             VALUES ($1, $2, $3, $4, $5, $6::jsonb)",
        )
        .bind(event.id.0)
        .bind(budget.0)
        .bind(event.device_id.0)
        .bind(
            i64::try_from(event.lamport)
                .map_err(|_| StoreError::NumericRange { column: "lamport" })?,
        )
        .bind(next)
        .bind(serde_json::to_string(&event.kind).expect("EventKind serializes"))
        .execute(&mut *tx)
        .await?;
        assigned.push(AssignedSeq {
            event_id: event.id,
            seq: u64::try_from(next).map_err(|_| StoreError::NumericRange { column: "seq" })?,
        });
    }
    tx.commit().await?;
    Ok(assigned)
}
