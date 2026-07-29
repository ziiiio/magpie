//! Materialized read models (ARCHITECTURE § 6.2): disposable projections of
//! `BudgetState` + engine outputs into tables clients render from.
//!
//! `SqliteReadModels` (clients) supports incremental projection: entity rows
//! come straight from each `Changes` batch, and derived tables
//! (`rm_month_summary`, `rm_rta`, `rm_account_balance`) are recomputed for
//! the affected scope only — from the earliest touched month forward, for the
//! touched accounts (`Change::TransactionUpserted.previous` supplies the
//! pre-event month/account/category so moves recompute both sides). The
//! property test `prop_read_models` asserts incremental == rebuild.
//!
//! `PostgresReadModels` implements rebuild only: in v1 the server answers no
//! queries from read models — its copy exists for admin tooling
//! (`scripts/rebuild-readmodels.sh`).

use std::collections::BTreeSet;

use magpie_core::engine;
use magpie_core::entities::{Account, AccountKind, ClearedStatus};
use magpie_core::ids::{AccountId, BudgetId};
use magpie_core::month::Month;
use magpie_core::state::{BudgetState, CategoryRecord, Change, Changes, TransactionRecord};
use sqlx::{PgPool, Row, SqlitePool};
use uuid::Uuid;

use crate::error::StoreError;

fn account_kind_str(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::Checking => "Checking",
        AccountKind::Savings => "Savings",
        AccountKind::Cash => "Cash",
        AccountKind::CreditCard => "CreditCard",
        AccountKind::Tracking => "Tracking",
    }
}

fn cleared_str(cleared: ClearedStatus) -> &'static str {
    match cleared {
        ClearedStatus::Uncleared => "Uncleared",
        ClearedStatus::Cleared => "Cleared",
        ClearedStatus::Reconciled => "Reconciled",
    }
}

/// What one `Changes` batch requires beyond entity-row upserts.
#[derive(Debug, Default)]
struct DerivedScope {
    /// Recompute derived tables from this month forward (None = no month
    /// data changed).
    months_from: Option<Month>,
    /// Accounts whose balance rows need recomputation.
    accounts: BTreeSet<AccountId>,
    /// Categories whose month_summary rows must be purged entirely.
    purge_categories: Vec<Uuid>,
    /// Settings changed (budget floor may move): recompute everything.
    full: bool,
}

fn min_month(current: Option<Month>, candidate: Month) -> Option<Month> {
    Some(match current {
        Some(m) if m <= candidate => m,
        _ => candidate,
    })
}

fn scope_of(changes: &Changes) -> DerivedScope {
    let mut scope = DerivedScope::default();
    for change in &changes.0 {
        match change {
            Change::AccountUpserted(account) => {
                scope.accounts.insert(account.id);
            }
            Change::TransactionUpserted { record, previous } => {
                scope.accounts.insert(record.transaction.account_id);
                scope.months_from =
                    min_month(scope.months_from, Month::from_date(record.transaction.date));
                if let Some(prev) = previous {
                    scope.accounts.insert(prev.transaction.account_id);
                    scope.months_from =
                        min_month(scope.months_from, Month::from_date(prev.transaction.date));
                }
            }
            Change::AllocationSet { month, .. } => {
                scope.months_from = min_month(scope.months_from, *month);
            }
            Change::CategoryUpserted(record) => {
                if record.deleted {
                    // Its history leaves every sum; its allocations return to
                    // RTA for all months. Recompute everything.
                    scope.purge_categories.push(record.category.id.0);
                    scope.full = true;
                }
            }
            Change::SettingsUpdated(_) => scope.full = true,
            Change::PayeeUpserted(_) | Change::CategoryGroupUpserted(_) => {}
        }
    }
    scope
}

// ---------------------------------------------------------------------------
// SQLite (client): incremental + rebuild
// ---------------------------------------------------------------------------

/// Client-side read models over the same pool as the event log.
#[derive(Debug, Clone)]
pub struct SqliteReadModels {
    pool: SqlitePool,
}

impl SqliteReadModels {
    /// Wrap an already-migrated pool (share it with [`crate::SqliteEventLog`]).
    #[must_use]
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Project one applied event's `Changes`, recomputing the affected
    /// derived scope from `state_after` (the state right after the event).
    ///
    /// # Errors
    /// [`StoreError`] on database failure.
    pub async fn apply_changes(
        &self,
        budget: BudgetId,
        state_after: &BudgetState,
        changes: &Changes,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        for change in &changes.0 {
            upsert_entity_sqlite(&mut tx, budget, change).await?;
        }
        let scope = scope_of(changes);
        for category in &scope.purge_categories {
            sqlx::query("DELETE FROM rm_month_summary WHERE budget_id = ?1 AND category_id = ?2")
                .bind(budget.0.to_string())
                .bind(category.to_string())
                .execute(&mut *tx)
                .await?;
        }
        let from = if scope.full {
            engine::month_range(state_after).map(|(first, _)| first)
        } else {
            scope.months_from
        };
        if let Some(from) = from {
            recompute_months_sqlite(&mut tx, budget, state_after, from).await?;
        }
        for account in &scope.accounts {
            recompute_balance_sqlite(&mut tx, budget, state_after, *account).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Drop every read-model row of the budget and repopulate from `state`.
    ///
    /// # Errors
    /// [`StoreError`] on database failure.
    pub async fn rebuild(&self, budget: BudgetId, state: &BudgetState) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        for table in [
            "rm_accounts",
            "rm_payees",
            "rm_category_groups",
            "rm_categories",
            "rm_transactions",
            "rm_month_summary",
            "rm_account_balance",
            "rm_rta",
        ] {
            sqlx::query(&format!("DELETE FROM {table} WHERE budget_id = ?1"))
                .bind(budget.0.to_string())
                .execute(&mut *tx)
                .await?;
        }
        for account in state.accounts.values() {
            upsert_account_sqlite(&mut tx, budget, account).await?;
        }
        for record in state.payees.values() {
            upsert_payee_sqlite(&mut tx, budget, record).await?;
        }
        for group in state.category_groups.values() {
            upsert_group_sqlite(&mut tx, budget, group).await?;
        }
        for record in state.categories.values() {
            upsert_category_sqlite(&mut tx, budget, record).await?;
        }
        for record in state.transactions.values() {
            upsert_txn_sqlite(&mut tx, budget, record).await?;
        }
        if let Some((first, _)) = engine::month_range(state) {
            recompute_months_sqlite(&mut tx, budget, state, first).await?;
        }
        for account in state.accounts.keys() {
            recompute_balance_sqlite(&mut tx, budget, state, *account).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Every read-model row of the budget, ordered by primary key — the
    /// comparison surface for the incremental == rebuild property test.
    ///
    /// # Errors
    /// [`StoreError`] on database failure.
    pub async fn dump(&self, budget: BudgetId) -> Result<Vec<String>, StoreError> {
        let mut out = Vec::new();
        let b = budget.0.to_string();
        macro_rules! dump_table {
            ($table:literal, $cols:literal, $order:literal) => {
                let rows = sqlx::query(concat!(
                    "SELECT ",
                    $cols,
                    " FROM ",
                    $table,
                    " WHERE budget_id = ?1 ORDER BY ",
                    $order
                ))
                .bind(&b)
                .fetch_all(&self.pool)
                .await?;
                for row in rows {
                    let mut line = String::from(concat!($table, "|"));
                    for i in 0..row.len() {
                        let piece: Option<String> = row
                            .try_get::<Option<String>, _>(i)
                            .ok()
                            .flatten()
                            .or_else(|| {
                                row.try_get::<Option<i64>, _>(i)
                                    .ok()
                                    .flatten()
                                    .map(|v| v.to_string())
                            });
                        line.push_str(piece.as_deref().unwrap_or("NULL"));
                        line.push('|');
                    }
                    out.push(line);
                }
            };
        }
        dump_table!("rm_accounts", "id, name, kind, on_budget, closed", "id");
        dump_table!("rm_payees", "id, name, transfer_account_id, deleted", "id");
        dump_table!("rm_category_groups", "id, name, sort_order", "id");
        dump_table!(
            "rm_categories",
            "id, group_id, name, hidden, kind_json, deleted",
            "id"
        );
        dump_table!(
            "rm_transactions",
            "id, account_id, date, payee_id, category_id, amount, memo, cleared, parent_id, transfer_pair_id, deleted",
            "id"
        );
        dump_table!(
            "rm_month_summary",
            "category_id, month, assigned, activity, available",
            "category_id, month"
        );
        dump_table!(
            "rm_account_balance",
            "account_id, cleared, uncleared",
            "account_id"
        );
        dump_table!("rm_rta", "month, amount", "month");
        Ok(out)
    }
}

async fn upsert_entity_sqlite(
    tx: &mut sqlx::SqliteTransaction<'_>,
    budget: BudgetId,
    change: &Change,
) -> Result<(), StoreError> {
    match change {
        Change::AccountUpserted(account) => upsert_account_sqlite(tx, budget, account).await,
        Change::PayeeUpserted(record) => upsert_payee_sqlite(tx, budget, record).await,
        Change::CategoryGroupUpserted(group) => upsert_group_sqlite(tx, budget, group).await,
        Change::CategoryUpserted(record) => upsert_category_sqlite(tx, budget, record).await,
        Change::TransactionUpserted { record, .. } => upsert_txn_sqlite(tx, budget, record).await,
        // Derived-only changes: allocations live in rm_month_summary.
        Change::AllocationSet { .. } | Change::SettingsUpdated(_) => Ok(()),
    }
}

async fn upsert_account_sqlite(
    tx: &mut sqlx::SqliteTransaction<'_>,
    budget: BudgetId,
    account: &Account,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT OR REPLACE INTO rm_accounts (budget_id, id, name, kind, on_budget, closed) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .bind(budget.0.to_string())
    .bind(account.id.0.to_string())
    .bind(&account.name)
    .bind(account_kind_str(account.kind))
    .bind(i64::from(account.on_budget))
    .bind(i64::from(account.closed))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_payee_sqlite(
    tx: &mut sqlx::SqliteTransaction<'_>,
    budget: BudgetId,
    record: &magpie_core::state::PayeeRecord,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT OR REPLACE INTO rm_payees (budget_id, id, name, transfer_account_id, deleted) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )
    .bind(budget.0.to_string())
    .bind(record.payee.id.0.to_string())
    .bind(&record.payee.name)
    .bind(record.payee.transfer_account_id.map(|a| a.0.to_string()))
    .bind(i64::from(record.deleted))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_group_sqlite(
    tx: &mut sqlx::SqliteTransaction<'_>,
    budget: BudgetId,
    group: &magpie_core::entities::CategoryGroup,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT OR REPLACE INTO rm_category_groups (budget_id, id, name, sort_order) \
         VALUES (?1, ?2, ?3, ?4)",
    )
    .bind(budget.0.to_string())
    .bind(group.id.0.to_string())
    .bind(&group.name)
    .bind(i64::from(group.sort_order))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_category_sqlite(
    tx: &mut sqlx::SqliteTransaction<'_>,
    budget: BudgetId,
    record: &CategoryRecord,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT OR REPLACE INTO rm_categories \
         (budget_id, id, group_id, name, hidden, kind_json, deleted) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(budget.0.to_string())
    .bind(record.category.id.0.to_string())
    .bind(record.category.group_id.0.to_string())
    .bind(&record.category.name)
    .bind(i64::from(record.category.hidden))
    .bind(serde_json::to_string(&record.category.kind).expect("kind serializes"))
    .bind(i64::from(record.deleted))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_txn_sqlite(
    tx: &mut sqlx::SqliteTransaction<'_>,
    budget: BudgetId,
    record: &TransactionRecord,
) -> Result<(), StoreError> {
    let t = &record.transaction;
    sqlx::query(
        "INSERT OR REPLACE INTO rm_transactions \
         (budget_id, id, account_id, date, payee_id, category_id, amount, memo, cleared, \
          parent_id, transfer_pair_id, deleted) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )
    .bind(budget.0.to_string())
    .bind(t.id.0.to_string())
    .bind(t.account_id.0.to_string())
    .bind(t.date.to_string())
    .bind(t.payee_id.map(|p| p.0.to_string()))
    .bind(t.category_id.map(|c| c.0.to_string()))
    .bind(t.amount.0)
    .bind(&t.memo)
    .bind(cleared_str(t.cleared))
    .bind(t.parent_id.map(|p| p.0.to_string()))
    .bind(t.transfer_pair_id.map(|p| p.0.to_string()))
    .bind(i64::from(record.deleted))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Purge and recompute month_summary + rta rows for `from..=last`.
async fn recompute_months_sqlite(
    tx: &mut sqlx::SqliteTransaction<'_>,
    budget: BudgetId,
    state: &BudgetState,
    from: Month,
) -> Result<(), StoreError> {
    let b = budget.0.to_string();
    let from_str = from.to_string();
    sqlx::query("DELETE FROM rm_month_summary WHERE budget_id = ?1 AND month >= ?2")
        .bind(&b)
        .bind(&from_str)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM rm_rta WHERE budget_id = ?1 AND month >= ?2")
        .bind(&b)
        .bind(&from_str)
        .execute(&mut **tx)
        .await?;
    let Some((first, last)) = engine::month_range(state) else {
        // No month data left at all: every derived row is stale.
        for table in ["rm_month_summary", "rm_rta"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE budget_id = ?1"))
                .bind(&b)
                .execute(&mut **tx)
                .await?;
        }
        return Ok(());
    };
    // The data range can shrink at BOTH ends (a transaction moved or
    // deleted): purge rows outside [first, last] or they linger as stale
    // zeros that a rebuild would not produce.
    let first_str = first.to_string();
    let last_str = last.to_string();
    for table in ["rm_month_summary", "rm_rta"] {
        sqlx::query(&format!(
            "DELETE FROM {table} WHERE budget_id = ?1 AND (month < ?2 OR month > ?3)"
        ))
        .bind(&b)
        .bind(&first_str)
        .bind(&last_str)
        .execute(&mut **tx)
        .await?;
    }
    // Clamp: `from` may predate the current floor when the event that
    // triggered this recompute removed the oldest month's data. And the range
    // can GROW past the previous end (a June event after data ended in
    // April): gap months (May) have no rows yet, so extend the window back to
    // the earliest month in [first, last] that rm_rta does not cover.
    let mut effective_from = from.max(first);
    let covered: std::collections::BTreeSet<String> =
        sqlx::query("SELECT month FROM rm_rta WHERE budget_id = ?1")
            .bind(&b)
            .fetch_all(&mut **tx)
            .await?
            .into_iter()
            .map(|row| row.get("month"))
            .collect();
    for month in first.range_inclusive(last) {
        if !covered.contains(&month.to_string()) {
            effective_from = effective_from.min(month);
            break;
        }
    }
    // Re-purge with the widened window so no stale row survives inside it.
    for table in ["rm_month_summary", "rm_rta"] {
        sqlx::query(&format!(
            "DELETE FROM {table} WHERE budget_id = ?1 AND month >= ?2"
        ))
        .bind(&b)
        .bind(effective_from.to_string())
        .execute(&mut **tx)
        .await?;
    }
    for month in effective_from.range_inclusive(last) {
        let summary = engine::month_summary(state, month).map_err(core_error_to_store)?;
        for row in &summary.rows {
            sqlx::query(
                "INSERT INTO rm_month_summary \
                 (budget_id, category_id, month, assigned, activity, available) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .bind(&b)
            .bind(row.category_id.0.to_string())
            .bind(month.to_string())
            .bind(row.assigned.0)
            .bind(row.activity.0)
            .bind(row.available.0)
            .execute(&mut **tx)
            .await?;
        }
        sqlx::query("INSERT INTO rm_rta (budget_id, month, amount) VALUES (?1, ?2, ?3)")
            .bind(&b)
            .bind(month.to_string())
            .bind(summary.rta.0)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

async fn recompute_balance_sqlite(
    tx: &mut sqlx::SqliteTransaction<'_>,
    budget: BudgetId,
    state: &BudgetState,
    account: AccountId,
) -> Result<(), StoreError> {
    let balance = engine::account_balance(state, account).map_err(core_error_to_store)?;
    sqlx::query(
        "INSERT OR REPLACE INTO rm_account_balance (budget_id, account_id, cleared, uncleared) \
         VALUES (?1, ?2, ?3, ?4)",
    )
    .bind(budget.0.to_string())
    .bind(account.0.to_string())
    .bind(balance.cleared.0)
    .bind(balance.uncleared.0)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn core_error_to_store(err: magpie_core::CoreError) -> StoreError {
    StoreError::Projection(err)
}

// ---------------------------------------------------------------------------
// Postgres (server): rebuild only
// ---------------------------------------------------------------------------

/// Server-side read models: rebuild-only in v1 (see module docs).
#[derive(Debug, Clone)]
pub struct PostgresReadModels {
    pool: PgPool,
}

impl PostgresReadModels {
    /// Wrap an already-migrated pool (share it with
    /// [`crate::PostgresEventLog`]).
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Drop every read-model row of the budget and repopulate from `state`.
    ///
    /// # Errors
    /// [`StoreError`] on database failure.
    pub async fn rebuild(&self, budget: BudgetId, state: &BudgetState) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        for table in [
            "rm_accounts",
            "rm_payees",
            "rm_category_groups",
            "rm_categories",
            "rm_transactions",
            "rm_month_summary",
            "rm_account_balance",
            "rm_rta",
        ] {
            sqlx::query(&format!("DELETE FROM {table} WHERE budget_id = $1"))
                .bind(budget.0)
                .execute(&mut *tx)
                .await?;
        }
        for account in state.accounts.values() {
            sqlx::query(
                "INSERT INTO rm_accounts (budget_id, id, name, kind, on_budget, closed) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(budget.0)
            .bind(account.id.0)
            .bind(&account.name)
            .bind(account_kind_str(account.kind))
            .bind(account.on_budget)
            .bind(account.closed)
            .execute(&mut *tx)
            .await?;
        }
        for record in state.payees.values() {
            sqlx::query(
                "INSERT INTO rm_payees (budget_id, id, name, transfer_account_id, deleted) \
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(budget.0)
            .bind(record.payee.id.0)
            .bind(&record.payee.name)
            .bind(record.payee.transfer_account_id.map(|a| a.0))
            .bind(record.deleted)
            .execute(&mut *tx)
            .await?;
        }
        for group in state.category_groups.values() {
            sqlx::query(
                "INSERT INTO rm_category_groups (budget_id, id, name, sort_order) \
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(budget.0)
            .bind(group.id.0)
            .bind(&group.name)
            .bind(group.sort_order)
            .execute(&mut *tx)
            .await?;
        }
        for record in state.categories.values() {
            sqlx::query(
                "INSERT INTO rm_categories \
                 (budget_id, id, group_id, name, hidden, kind_json, deleted) \
                 VALUES ($1, $2, $3, $4, $5, $6::jsonb, $7)",
            )
            .bind(budget.0)
            .bind(record.category.id.0)
            .bind(record.category.group_id.0)
            .bind(&record.category.name)
            .bind(record.category.hidden)
            .bind(serde_json::to_string(&record.category.kind).expect("kind serializes"))
            .bind(record.deleted)
            .execute(&mut *tx)
            .await?;
        }
        for record in state.transactions.values() {
            let t = &record.transaction;
            sqlx::query(
                "INSERT INTO rm_transactions \
                 (budget_id, id, account_id, date, payee_id, category_id, amount, memo, \
                  cleared, parent_id, transfer_pair_id, deleted) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
            )
            .bind(budget.0)
            .bind(t.id.0)
            .bind(t.account_id.0)
            .bind(t.date)
            .bind(t.payee_id.map(|p| p.0))
            .bind(t.category_id.map(|c| c.0))
            .bind(t.amount.0)
            .bind(&t.memo)
            .bind(cleared_str(t.cleared))
            .bind(t.parent_id.map(|p| p.0))
            .bind(t.transfer_pair_id.map(|p| p.0))
            .bind(record.deleted)
            .execute(&mut *tx)
            .await?;
        }
        if let Some((first, last)) = engine::month_range(state) {
            for month in first.range_inclusive(last) {
                let summary = engine::month_summary(state, month).map_err(core_error_to_store)?;
                for row in &summary.rows {
                    sqlx::query(
                        "INSERT INTO rm_month_summary \
                         (budget_id, category_id, month, assigned, activity, available) \
                         VALUES ($1, $2, $3, $4, $5, $6)",
                    )
                    .bind(budget.0)
                    .bind(row.category_id.0)
                    .bind(month.to_string())
                    .bind(row.assigned.0)
                    .bind(row.activity.0)
                    .bind(row.available.0)
                    .execute(&mut *tx)
                    .await?;
                }
                sqlx::query("INSERT INTO rm_rta (budget_id, month, amount) VALUES ($1, $2, $3)")
                    .bind(budget.0)
                    .bind(month.to_string())
                    .bind(summary.rta.0)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        for account in state.accounts.keys() {
            let balance = engine::account_balance(state, *account).map_err(core_error_to_store)?;
            sqlx::query(
                "INSERT INTO rm_account_balance (budget_id, account_id, cleared, uncleared) \
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(budget.0)
            .bind(account.0)
            .bind(balance.cleared.0)
            .bind(balance.uncleared.0)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}
