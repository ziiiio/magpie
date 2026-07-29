//! The query API: the read-side surface clients and read models consume.
//!
//! Everything here is derived on demand from [`BudgetState`], so a back-dated
//! transaction (an event whose `date` lies in an earlier month than existing
//! data) automatically shifts every later month's carryover, availables, and
//! RTA — golden scenario `08_backdated_txn` locks this in.

use serde::{Deserialize, Serialize};

use crate::entities::CategoryKind;
use crate::error::CoreError;
use crate::ids::{AccountId, CategoryGroupId, CategoryId};
use crate::money::Money;
use crate::month::Month;
use crate::state::BudgetState;

use super::carryover::{assigned, earliest_month};
use super::{activity, available, rta};

/// One category's line in a month summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryRow {
    /// The category.
    pub category_id: CategoryId,
    /// Its group (for display grouping).
    pub group_id: CategoryGroupId,
    /// Display name at query time.
    pub name: String,
    /// Whether the category is hidden (rows are still returned; clients
    /// decide whether to show them).
    pub hidden: bool,
    /// Absolute assignment this month.
    pub assigned: Money,
    /// Activity this month (credit-card payment categories use derived
    /// activity; see `engine::activity`).
    pub activity: Money,
    /// `carryover + assigned + activity`.
    pub available: Money,
}

/// A whole month at a glance: every live envelope plus Ready to Assign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonthSummary {
    /// The month summarized.
    pub month: Month,
    /// One row per live non-Inflow category, ordered by group `sort_order`,
    /// then name, then id (deterministic).
    pub rows: Vec<CategoryRow>,
    /// Ready to Assign at the end of this month.
    pub rta: Money,
}

/// Cleared vs. uncleared balance of one account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountBalance {
    /// Sum of live `Cleared` + `Reconciled` transaction amounts.
    pub cleared: Money,
    /// Sum of live `Uncleared` transaction amounts.
    pub uncleared: Money,
}

impl AccountBalance {
    /// Working balance: cleared + uncleared.
    ///
    /// # Errors
    /// [`CoreError::MoneyOverflow`] if the total leaves `i64`.
    pub fn total(&self) -> Result<Money, CoreError> {
        self.cleared.checked_add(self.uncleared)
    }
}

/// Summarize `month`: every live non-Inflow category row plus RTA.
///
/// # Errors
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn month_summary(state: &BudgetState, month: Month) -> Result<MonthSummary, CoreError> {
    let mut rows = Vec::new();
    for record in state.categories.values() {
        if record.deleted || matches!(record.category.kind, CategoryKind::Inflow) {
            continue;
        }
        let category = &record.category;
        rows.push(CategoryRow {
            category_id: category.id,
            group_id: category.group_id,
            name: category.name.clone(),
            hidden: category.hidden,
            assigned: assigned(state, category.id, month),
            activity: activity(state, category.id, month)?,
            available: available(state, category.id, month)?,
        });
    }
    rows.sort_by(|a, b| {
        let order = |row: &CategoryRow| {
            (
                state
                    .category_groups
                    .get(&row.group_id)
                    .map_or(i32::MAX, |g| g.sort_order),
                row.name.clone(),
                row.category_id,
            )
        };
        order(a).cmp(&order(b))
    });
    Ok(MonthSummary {
        month,
        rows,
        rta: rta(state, month)?,
    })
}

/// Cleared/uncleared balance of an account over all live transactions.
///
/// Split legs are excluded: the parent carries the account movement (its
/// amount equals the legs' sum by validation); legs only categorize it.
/// Counting both would double the money.
///
/// # Errors
/// [`CoreError::NotFound`] for unknown accounts;
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn account_balance(
    state: &BudgetState,
    account: AccountId,
) -> Result<AccountBalance, CoreError> {
    if !state.accounts.contains_key(&account) {
        return Err(CoreError::NotFound {
            entity: crate::error::EntityKind::Account,
            id: account.0,
        });
    }
    let mut cleared = Money::ZERO;
    let mut uncleared = Money::ZERO;
    for txn in state
        .transactions
        .values()
        .filter(|r| !r.deleted)
        .map(|r| &r.transaction)
        .filter(|t| t.account_id == account && t.parent_id.is_none())
    {
        match t_cleared(txn) {
            true => cleared = cleared.checked_add(txn.amount)?,
            false => uncleared = uncleared.checked_add(txn.amount)?,
        }
    }
    Ok(AccountBalance { cleared, uncleared })
}

fn t_cleared(txn: &crate::entities::Transaction) -> bool {
    matches!(
        txn.cleared,
        crate::entities::ClearedStatus::Cleared | crate::entities::ClearedStatus::Reconciled
    )
}

/// The inclusive month range the budget has data for: from the earliest
/// allocation/transaction/settings month through the latest, `None` when the
/// budget is empty. Iterate it with [`Month::range_inclusive`].
#[must_use]
pub fn month_range(state: &BudgetState) -> Option<(Month, Month)> {
    let first = earliest_month(state)?;
    let alloc_last = state.allocations.keys().map(|k| k.month).max();
    let txn_last = state
        .transactions
        .values()
        .filter(|r| !r.deleted)
        .map(|r| Month::from_date(r.transaction.date))
        .max();
    let last = [alloc_last, txn_last, Some(first)]
        .into_iter()
        .flatten()
        .max()?;
    Some((first, last))
}
