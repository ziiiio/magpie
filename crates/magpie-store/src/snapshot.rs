//! `BudgetState` snapshots + tail-replay bootstrap (ARCHITECTURE § 7).
//!
//! A snapshot is the full serialized state as of server seq `S`; bootstrap
//! loads the latest snapshot and replays only events with `seq > S` (plus
//! pending events on clients). The invariant — bootstrap == full replay — is
//! asserted by `tests/snapshot_bootstrap.rs` on a 10k+ event fixture. The
//! periodic compaction job (every 10k events) and the HTTP endpoint arrive
//! with magpie-server in Phase 4.

use magpie_core::ids::BudgetId;
use magpie_core::state::BudgetState;
use sqlx::{PgPool, Row, SqlitePool};

use crate::error::StoreError;
use crate::event_log::EventLog;

/// A stored snapshot: the state as of `seq`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// The last server-assigned seq folded into `state`.
    pub seq: u64,
    /// The full state at that point.
    pub state: BudgetState,
}

fn encode_state(state: &BudgetState) -> String {
    serde_json::to_string(state).expect("BudgetState serialization is infallible")
}

fn decode_state(budget: BudgetId, json: &str) -> Result<BudgetState, StoreError> {
    serde_json::from_str(json).map_err(|source| StoreError::CorruptEvent {
        event_id: budget.0,
        source,
    })
}

fn seq_to_db(seq: u64) -> Result<i64, StoreError> {
    i64::try_from(seq).map_err(|_| StoreError::NumericRange { column: "seq" })
}

fn seq_from_db(seq: i64) -> Result<u64, StoreError> {
    u64::try_from(seq).map_err(|_| StoreError::NumericRange { column: "seq" })
}

/// Snapshot storage over client SQLite.
#[derive(Debug, Clone)]
pub struct SqliteSnapshots {
    pool: SqlitePool,
}

impl SqliteSnapshots {
    /// Wrap an already-migrated pool.
    #[must_use]
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Store the state as of `seq` (idempotent per (budget, seq)).
    ///
    /// # Errors
    /// [`StoreError`] on database failure.
    pub async fn write(
        &self,
        budget: BudgetId,
        seq: u64,
        state: &BudgetState,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT OR REPLACE INTO snapshots (budget_id, seq, state_json) VALUES (?1, ?2, ?3)",
        )
        .bind(budget.0.to_string())
        .bind(seq_to_db(seq)?)
        .bind(encode_state(state))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The most recent snapshot, if any.
    ///
    /// # Errors
    /// [`StoreError`] on database or decode failure.
    pub async fn latest(&self, budget: BudgetId) -> Result<Option<Snapshot>, StoreError> {
        let row = sqlx::query(
            "SELECT seq, state_json FROM snapshots WHERE budget_id = ?1 ORDER BY seq DESC LIMIT 1",
        )
        .bind(budget.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok(Snapshot {
                seq: seq_from_db(row.get("seq"))?,
                state: decode_state(budget, &row.get::<String, _>("state_json"))?,
            })
        })
        .transpose()
    }
}

/// Snapshot storage over server Postgres.
#[derive(Debug, Clone)]
pub struct PostgresSnapshots {
    pool: PgPool,
}

impl PostgresSnapshots {
    /// Wrap an already-migrated pool.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Store the state as of `seq` (idempotent per (budget, seq)).
    ///
    /// # Errors
    /// [`StoreError`] on database failure.
    pub async fn write(
        &self,
        budget: BudgetId,
        seq: u64,
        state: &BudgetState,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO snapshots (budget_id, seq, state_json) VALUES ($1, $2, $3::jsonb) \
             ON CONFLICT (budget_id, seq) DO UPDATE SET state_json = EXCLUDED.state_json",
        )
        .bind(budget.0)
        .bind(seq_to_db(seq)?)
        .bind(encode_state(state))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The most recent snapshot, if any.
    ///
    /// # Errors
    /// [`StoreError`] on database or decode failure.
    pub async fn latest(&self, budget: BudgetId) -> Result<Option<Snapshot>, StoreError> {
        let row = sqlx::query(
            "SELECT seq, state_json FROM snapshots WHERE budget_id = $1 ORDER BY seq DESC LIMIT 1",
        )
        .bind(budget.0)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            let json: serde_json::Value = row.get("state_json");
            Ok(Snapshot {
                seq: seq_from_db(row.get("seq"))?,
                state: serde_json::from_value(json).map_err(|source| StoreError::CorruptEvent {
                    event_id: budget.0,
                    source,
                })?,
            })
        })
        .transpose()
    }
}

/// Bootstrap a state: latest snapshot + tail replay (`seq > snapshot.seq`),
/// falling back to full replay when no snapshot exists. Pending client
/// events are NOT included — callers replay their pending queue on top.
///
/// # Errors
/// [`StoreError`] on read failure; [`StoreError::Projection`] if a tail
/// event fails core validation.
pub async fn bootstrap<L: EventLog + Sync>(
    log: &L,
    snapshot: Option<Snapshot>,
    budget: BudgetId,
) -> Result<BudgetState, StoreError> {
    match snapshot {
        Some(snapshot) => {
            let mut state = snapshot.state;
            for event in log.read_since(budget, snapshot.seq).await? {
                state.apply(&event)?;
            }
            Ok(state)
        }
        None => crate::rebuild::replay(log, budget).await,
    }
}
