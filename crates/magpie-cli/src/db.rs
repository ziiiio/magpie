//! The client database: one budget per SQLite file.
//!
//! Every mutation flows through the same pipeline sync will use: validate by
//! applying to the replayed `BudgetState`, append to the event log (pending,
//! `seq NULL`), then project read models incrementally. Client-only metadata
//! (budget id, device id, settings cache) lives in `client_meta`, created
//! here — deliberately outside magpie-store's mirrored migration sets
//! (ADR 0004).

use std::path::Path;

use magpie_core::event::{Event, EventKind};
use magpie_core::ids::{BudgetId, DeviceId, EventId};
use magpie_core::state::BudgetState;
use magpie_store::rebuild::replay_lenient_onto;
use magpie_store::snapshot::Snapshot;
use magpie_store::{EventLog, SqliteEventLog, SqliteReadModels, SqliteSnapshots};
use sqlx::Row;
use uuid::Uuid;

use crate::CliError;

/// An open client budget database.
pub struct Client {
    log: SqliteEventLog,
    models: SqliteReadModels,
    snapshots: SqliteSnapshots,
    /// The budget this file holds.
    pub budget: BudgetId,
    /// This device's id (generated at `budget create`).
    pub device: DeviceId,
    /// Current state, replayed at open.
    pub state: BudgetState,
}

async fn meta_get(log: &SqliteEventLog, key: &str) -> Result<Option<String>, CliError> {
    let row = sqlx::query("SELECT value FROM client_meta WHERE key = ?1")
        .bind(key)
        .fetch_optional(log.pool())
        .await
        .map_err(|e| CliError(e.to_string()))?;
    Ok(row.map(|r| r.get("value")))
}

async fn meta_set(log: &SqliteEventLog, key: &str, value: &str) -> Result<(), CliError> {
    sqlx::query("INSERT OR REPLACE INTO client_meta (key, value) VALUES (?1, ?2)")
        .bind(key)
        .bind(value)
        .execute(log.pool())
        .await
        .map_err(|e| CliError(e.to_string()))?;
    Ok(())
}

async fn ensure_meta_table(log: &SqliteEventLog) -> Result<(), CliError> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS client_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
    )
    .execute(log.pool())
    .await
    .map_err(|e| CliError(e.to_string()))?;
    Ok(())
}

impl Client {
    /// Initialize a fresh budget file. Fails if one already lives here.
    pub async fn create(path: &Path) -> Result<Client, CliError> {
        let log = SqliteEventLog::open(path)
            .await
            .map_err(|e| CliError(e.to_string()))?;
        ensure_meta_table(&log).await?;
        if meta_get(&log, "budget_id").await?.is_some() {
            return Err(CliError(format!(
                "{} already contains a budget; use a new file",
                path.display()
            )));
        }
        let budget = BudgetId(Uuid::now_v7());
        let device = DeviceId(Uuid::now_v7());
        meta_set(&log, "budget_id", &budget.to_string()).await?;
        meta_set(&log, "device_id", &device.to_string()).await?;
        let models = SqliteReadModels::new(log.pool().clone());
        let snapshots = SqliteSnapshots::new(log.pool().clone());
        Ok(Client {
            log,
            models,
            snapshots,
            budget,
            device,
            state: BudgetState::new(),
        })
    }

    /// Open an existing budget file and replay its state: latest local
    /// snapshot (if bootstrapped) + lenient replay of the local log. Lenient
    /// because a synced multi-device log can contain LWW losers (already
    /// reported at sync time); every device skips the same ones
    /// deterministically.
    pub async fn open(path: &Path) -> Result<Client, CliError> {
        if !path.exists() {
            return Err(CliError(format!(
                "{} does not exist; run `budget create` first",
                path.display()
            )));
        }
        let log = SqliteEventLog::open(path)
            .await
            .map_err(|e| CliError(e.to_string()))?;
        ensure_meta_table(&log).await?;
        let budget = meta_get(&log, "budget_id")
            .await?
            .ok_or_else(|| CliError("no budget in this file; run `budget create`".into()))?;
        let device = meta_get(&log, "device_id")
            .await?
            .ok_or_else(|| CliError("corrupt client_meta: missing device_id".into()))?;
        let budget = BudgetId(
            budget
                .parse()
                .map_err(|_| CliError("corrupt client_meta: bad budget_id".into()))?,
        );
        let device = DeviceId(
            device
                .parse()
                .map_err(|_| CliError("corrupt client_meta: bad device_id".into()))?,
        );
        let snapshots = SqliteSnapshots::new(log.pool().clone());
        let base = snapshots
            .latest(budget)
            .await
            .map_err(|e| CliError(e.to_string()))?
            .map_or_else(BudgetState::new, |snapshot| snapshot.state);
        let (state, _skipped) = replay_lenient_onto(base, &log, budget)
            .await
            .map_err(|e| CliError(e.to_string()))?;
        let models = SqliteReadModels::new(log.pool().clone());
        Ok(Client {
            log,
            models,
            snapshots,
            budget,
            device,
            state,
        })
    }

    /// Validate, persist, and project a batch of event kinds (one logical
    /// user action). All-or-nothing per kind: the first invalid kind aborts
    /// before anything is written.
    pub async fn emit(&mut self, kinds: Vec<EventKind>) -> Result<(), CliError> {
        // Validate the whole batch against a copy first.
        let mut probe = self.state.clone();
        for kind in &kinds {
            probe
                .apply_kind(kind)
                .map_err(|e| CliError(e.to_string()))?;
        }
        let mut lamport = self.next_lamport().await?;
        for kind in kinds {
            let changes = self
                .state
                .apply_kind(&kind)
                .expect("validated against probe");
            let event = Event {
                id: EventId(Uuid::now_v7()),
                budget_id: self.budget,
                device_id: self.device,
                lamport,
                seq: None,
                kind,
            };
            self.log
                .append(std::slice::from_ref(&event))
                .await
                .map_err(|e| CliError(e.to_string()))?;
            self.models
                .apply_changes(self.budget, &self.state, &changes)
                .await
                .map_err(|e| CliError(e.to_string()))?;
            lamport += 1;
        }
        Ok(())
    }

    /// Initialize a client file for an EXISTING budget (a second device):
    /// stores the given budget id with a fresh device id; the first `sync`
    /// pulls the history.
    pub async fn join(path: &Path, budget: BudgetId) -> Result<Client, CliError> {
        let log = SqliteEventLog::open(path)
            .await
            .map_err(|e| CliError(e.to_string()))?;
        ensure_meta_table(&log).await?;
        if meta_get(&log, "budget_id").await?.is_some() {
            return Err(CliError(format!(
                "{} already contains a budget; use a new file",
                path.display()
            )));
        }
        let device = DeviceId(Uuid::now_v7());
        meta_set(&log, "budget_id", &budget.to_string()).await?;
        meta_set(&log, "device_id", &device.to_string()).await?;
        let models = SqliteReadModels::new(log.pool().clone());
        let snapshots = SqliteSnapshots::new(log.pool().clone());
        Ok(Client {
            log,
            models,
            snapshots,
            budget,
            device,
            state: BudgetState::new(),
        })
    }

    /// Read a client_meta value.
    pub async fn meta(&self, key: &str) -> Result<Option<String>, CliError> {
        meta_get(&self.log, key).await
    }

    /// Write a client_meta value.
    pub async fn set_meta(&self, key: &str, value: &str) -> Result<(), CliError> {
        meta_set(&self.log, key, value).await
    }

    /// The local event log (sync needs direct access).
    pub fn log(&self) -> &SqliteEventLog {
        &self.log
    }

    /// The latest locally-stored snapshot, if this device was bootstrapped
    /// from one (export needs it for full fidelity).
    pub async fn latest_snapshot(&self) -> Result<Option<Snapshot>, CliError> {
        self.snapshots
            .latest(self.budget)
            .await
            .map_err(|e| CliError(e.to_string()))
    }

    /// Store a server snapshot locally (bootstrap); `resync` and `open` fold
    /// the local log on top of it from now on.
    pub async fn install_snapshot(&self, seq: u64, state: &BudgetState) -> Result<(), CliError> {
        self.snapshots
            .write(self.budget, seq, state)
            .await
            .map_err(|e| CliError(e.to_string()))
    }

    /// Refold state leniently (multi-device logs can contain LWW losers) on
    /// top of the latest local snapshot, and rebuild read models from it.
    /// Returns skipped-event descriptions.
    pub async fn resync(&mut self) -> Result<Vec<String>, CliError> {
        let base = self
            .snapshots
            .latest(self.budget)
            .await
            .map_err(|e| CliError(e.to_string()))?
            .map_or_else(BudgetState::new, |Snapshot { state, .. }| state);
        let (state, skipped) = replay_lenient_onto(base, &self.log, self.budget)
            .await
            .map_err(|e| CliError(e.to_string()))?;
        self.state = state;
        self.models
            .rebuild(self.budget, &self.state)
            .await
            .map_err(|e| CliError(e.to_string()))?;
        Ok(skipped
            .into_iter()
            .map(|(id, err)| format!("{id}: {err}"))
            .collect())
    }

    async fn next_lamport(&self) -> Result<u64, CliError> {
        let row = sqlx::query("SELECT COALESCE(MAX(lamport), 0) AS l FROM events")
            .fetch_one(self.log.pool())
            .await
            .map_err(|e| CliError(e.to_string()))?;
        let last: i64 = row.get("l");
        Ok(u64::try_from(last).unwrap_or(0) + 1)
    }
}
