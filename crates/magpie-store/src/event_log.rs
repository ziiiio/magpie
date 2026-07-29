//! Append + read APIs over the `events` table (ARCHITECTURE § 6.1).
//!
//! Two typed backends — SQLite for clients, Postgres for the server — with
//! parallel migration sets (`migrations/sqlite`, `migrations/postgres`;
//! change both or neither). `sqlx::Any` is deliberately not used.
//!
//! Append is append-only: nothing here (or anywhere) updates or deletes an
//! event row, with one deliberate exception — `SqliteEventLog::assign_seq`
//! fills in the server-assigned `seq` on a previously pending row after a
//! successful push (that column is the sync cursor, not event payload).
//!
//! Replay order (§ 3.2): synced events by `seq`, then pending events by
//! `lamport`. `read_all` returns exactly that order.

use magpie_core::event::Event;
use magpie_core::ids::{BudgetId, DeviceId, EventId};
use sqlx::migrate::Migrator;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{PgPool, Row, SqlitePool};
use uuid::Uuid;

use crate::error::StoreError;

/// Migrations for client SQLite databases.
pub static SQLITE_MIGRATOR: Migrator = sqlx::migrate!("migrations/sqlite");
/// Migrations for the server Postgres database.
pub static POSTGRES_MIGRATOR: Migrator = sqlx::migrate!("migrations/postgres");

/// The append/read surface both backends provide.
pub trait EventLog {
    /// Append events exactly as given (seq included). Atomic per call.
    fn append(
        &self,
        events: &[Event],
    ) -> impl std::future::Future<Output = Result<(), StoreError>> + Send;

    /// Every event of the budget in replay order: synced by `seq`, then
    /// pending by `lamport`.
    fn read_all(
        &self,
        budget: BudgetId,
    ) -> impl std::future::Future<Output = Result<Vec<Event>, StoreError>> + Send;

    /// Synced events with `seq > since`, ascending.
    fn read_since(
        &self,
        budget: BudgetId,
        since: u64,
    ) -> impl std::future::Future<Output = Result<Vec<Event>, StoreError>> + Send;
}

fn seq_to_db(seq: Option<u64>) -> Result<Option<i64>, StoreError> {
    seq.map(|s| i64::try_from(s).map_err(|_| StoreError::NumericRange { column: "seq" }))
        .transpose()
}

fn lamport_to_db(lamport: u64) -> Result<i64, StoreError> {
    i64::try_from(lamport).map_err(|_| StoreError::NumericRange { column: "lamport" })
}

fn kind_json(event: &Event) -> String {
    serde_json::to_string(&event.kind).expect("EventKind serialization is infallible")
}

fn decode_kind(event_id: Uuid, json: &str) -> Result<magpie_core::EventKind, StoreError> {
    serde_json::from_str(json).map_err(|source| StoreError::CorruptEvent { event_id, source })
}

fn seq_from_db(seq: Option<i64>) -> Result<Option<u64>, StoreError> {
    seq.map(|s| u64::try_from(s).map_err(|_| StoreError::NumericRange { column: "seq" }))
        .transpose()
}

fn lamport_from_db(lamport: i64) -> Result<u64, StoreError> {
    u64::try_from(lamport).map_err(|_| StoreError::NumericRange { column: "lamport" })
}

// ---------------------------------------------------------------------------
// SQLite (client)
// ---------------------------------------------------------------------------

/// Client-side event log over SQLite.
#[derive(Debug, Clone)]
pub struct SqliteEventLog {
    pool: SqlitePool,
}

impl SqliteEventLog {
    /// Open (creating if missing) the database at `path` and migrate.
    ///
    /// # Errors
    /// [`StoreError`] on connection or migration failure.
    pub async fn open(path: &std::path::Path) -> Result<Self, StoreError> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePool::connect_with(options).await?;
        SQLITE_MIGRATOR.run(&pool).await?;
        Ok(Self { pool })
    }

    /// Fresh in-memory database (tests).
    ///
    /// # Errors
    /// [`StoreError`] on connection or migration failure.
    pub async fn in_memory() -> Result<Self, StoreError> {
        let pool = SqlitePool::connect("sqlite::memory:").await?;
        SQLITE_MIGRATOR.run(&pool).await?;
        Ok(Self { pool })
    }

    /// The underlying pool (read models share it, task 2.2).
    #[must_use]
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Pending (never-synced) events in lamport order.
    ///
    /// # Errors
    /// [`StoreError`] on query or decode failure.
    pub async fn pending(&self, budget: BudgetId) -> Result<Vec<Event>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, budget_id, device_id, lamport, seq, kind_json FROM events \
             WHERE budget_id = ?1 AND seq IS NULL ORDER BY lamport",
        )
        .bind(budget.0.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(sqlite_row_to_event).collect()
    }

    /// Whether an event with this id exists locally (any seq state).
    ///
    /// # Errors
    /// [`StoreError`] on query failure.
    pub async fn contains(&self, event: EventId) -> Result<bool, StoreError> {
        let row = sqlx::query("SELECT 1 AS one FROM events WHERE id = ?1")
            .bind(event.0.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.is_some())
    }

    /// Record the server-assigned `seq` for a previously pending event.
    ///
    /// # Errors
    /// [`StoreError`] on query failure or seq out of range.
    pub async fn assign_seq(&self, event: EventId, seq: u64) -> Result<(), StoreError> {
        let db_seq = i64::try_from(seq).map_err(|_| StoreError::NumericRange { column: "seq" })?;
        sqlx::query("UPDATE events SET seq = ?1 WHERE id = ?2 AND seq IS NULL")
            .bind(db_seq)
            .bind(event.0.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

fn sqlite_uuid(row: &sqlx::sqlite::SqliteRow, column: &'static str) -> Result<Uuid, StoreError> {
    let text: String = row.get(column);
    text.parse().map_err(|_| StoreError::CorruptUuid { column })
}

fn sqlite_row_to_event(row: &sqlx::sqlite::SqliteRow) -> Result<Event, StoreError> {
    let id = sqlite_uuid(row, "id")?;
    let kind_json: String = row.get("kind_json");
    Ok(Event {
        id: EventId(id),
        budget_id: BudgetId(sqlite_uuid(row, "budget_id")?),
        device_id: DeviceId(sqlite_uuid(row, "device_id")?),
        lamport: lamport_from_db(row.get("lamport"))?,
        seq: seq_from_db(row.get("seq"))?,
        kind: decode_kind(id, &kind_json)?,
    })
}

impl EventLog for SqliteEventLog {
    async fn append(&self, events: &[Event]) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        for event in events {
            sqlx::query(
                "INSERT INTO events (id, budget_id, device_id, lamport, seq, kind_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .bind(event.id.0.to_string())
            .bind(event.budget_id.0.to_string())
            .bind(event.device_id.0.to_string())
            .bind(lamport_to_db(event.lamport)?)
            .bind(seq_to_db(event.seq)?)
            .bind(kind_json(event))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn read_all(&self, budget: BudgetId) -> Result<Vec<Event>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, budget_id, device_id, lamport, seq, kind_json FROM events \
             WHERE budget_id = ?1 \
             ORDER BY CASE WHEN seq IS NULL THEN 1 ELSE 0 END, seq, lamport",
        )
        .bind(budget.0.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(sqlite_row_to_event).collect()
    }

    async fn read_since(&self, budget: BudgetId, since: u64) -> Result<Vec<Event>, StoreError> {
        let db_since =
            i64::try_from(since).map_err(|_| StoreError::NumericRange { column: "seq" })?;
        let rows = sqlx::query(
            "SELECT id, budget_id, device_id, lamport, seq, kind_json FROM events \
             WHERE budget_id = ?1 AND seq > ?2 ORDER BY seq",
        )
        .bind(budget.0.to_string())
        .bind(db_since)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(sqlite_row_to_event).collect()
    }
}

// ---------------------------------------------------------------------------
// Postgres (server)
// ---------------------------------------------------------------------------

/// Server-side event log over Postgres.
#[derive(Debug, Clone)]
pub struct PostgresEventLog {
    pool: PgPool,
}

impl PostgresEventLog {
    /// Connect and migrate.
    ///
    /// # Errors
    /// [`StoreError`] on connection or migration failure.
    pub async fn connect(url: &str) -> Result<Self, StoreError> {
        let pool = PgPool::connect(url).await?;
        POSTGRES_MIGRATOR.run(&pool).await?;
        Ok(Self { pool })
    }

    /// The underlying pool (seq assignment and snapshots build on it).
    #[must_use]
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

fn pg_row_to_event(row: &sqlx::postgres::PgRow) -> Result<Event, StoreError> {
    let id: Uuid = row.get("id");
    let kind_json: serde_json::Value = row.get("kind_json");
    let kind = serde_json::from_value(kind_json).map_err(|source| StoreError::CorruptEvent {
        event_id: id,
        source,
    })?;
    Ok(Event {
        id: EventId(id),
        budget_id: BudgetId(row.get("budget_id")),
        device_id: DeviceId(row.get("device_id")),
        lamport: lamport_from_db(row.get("lamport"))?,
        seq: seq_from_db(row.get("seq"))?,
        kind,
    })
}

impl EventLog for PostgresEventLog {
    async fn append(&self, events: &[Event]) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        for event in events {
            sqlx::query(
                "INSERT INTO events (id, budget_id, device_id, lamport, seq, kind_json) \
                 VALUES ($1, $2, $3, $4, $5, $6::jsonb)",
            )
            .bind(event.id.0)
            .bind(event.budget_id.0)
            .bind(event.device_id.0)
            .bind(lamport_to_db(event.lamport)?)
            .bind(seq_to_db(event.seq)?)
            .bind(kind_json(event))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn read_all(&self, budget: BudgetId) -> Result<Vec<Event>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, budget_id, device_id, lamport, seq, kind_json FROM events \
             WHERE budget_id = $1 \
             ORDER BY (seq IS NULL), seq, lamport",
        )
        .bind(budget.0)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(pg_row_to_event).collect()
    }

    async fn read_since(&self, budget: BudgetId, since: u64) -> Result<Vec<Event>, StoreError> {
        let db_since =
            i64::try_from(since).map_err(|_| StoreError::NumericRange { column: "seq" })?;
        let rows = sqlx::query(
            "SELECT id, budget_id, device_id, lamport, seq, kind_json FROM events \
             WHERE budget_id = $1 AND seq > $2 ORDER BY seq",
        )
        .bind(budget.0)
        .bind(db_since)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(pg_row_to_event).collect()
    }
}
