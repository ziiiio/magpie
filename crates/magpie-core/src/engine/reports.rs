//! Reports (ROADMAP 6.x): net worth over time and spending by category.
//! Same rules as everything in `engine` — pure functions over
//! [`BudgetState`], all money in minor units, no floats.

use serde::{Deserialize, Serialize};

use crate::entities::CategoryKind;
use crate::error::CoreError;
use crate::ids::CategoryId;
use crate::money::Money;
use crate::month::Month;
use crate::state::BudgetState;

use super::activity;

/// One month's net-worth line across ALL accounts (on-budget and tracking;
/// closed accounts keep contributing their history).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetWorthRow {
    /// The month (balances as of its end).
    pub month: Month,
    /// Sum of accounts with a positive balance.
    pub assets: Money,
    /// Sum of accounts with a negative balance (a negative number).
    pub liabilities: Money,
    /// `assets + liabilities`.
    pub net: Money,
}

/// Net worth at the end of every month in `from..=to`.
///
/// Balance definition matches [`super::account_balance`]: live transactions
/// only, split legs excluded (the parent carries the account movement) —
/// restricted to dates within or before the row's month.
///
/// # Errors
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn net_worth(
    state: &BudgetState,
    from: Month,
    to: Month,
) -> Result<Vec<NetWorthRow>, CoreError> {
    let mut rows = Vec::new();
    for month in from.range_inclusive(to) {
        let mut balances: std::collections::BTreeMap<crate::ids::AccountId, Money> = state
            .accounts
            .keys()
            .map(|&account| (account, Money::ZERO))
            .collect();
        for record in state.transactions.values() {
            let txn = &record.transaction;
            if record.deleted || txn.parent_id.is_some() || Month::from_date(txn.date) > month {
                continue;
            }
            if let Some(balance) = balances.get_mut(&txn.account_id) {
                *balance = balance.checked_add(txn.amount)?;
            }
        }
        let mut assets = Money::ZERO;
        let mut liabilities = Money::ZERO;
        for balance in balances.values() {
            if balance.0 >= 0 {
                assets = assets.checked_add(*balance)?;
            } else {
                liabilities = liabilities.checked_add(*balance)?;
            }
        }
        rows.push(NetWorthRow {
            month,
            assets,
            liabilities,
            net: assets.checked_add(liabilities)?,
        });
    }
    Ok(rows)
}

/// One category's spending line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpendingRow {
    /// The category.
    pub category_id: CategoryId,
    /// Display name at query time.
    pub name: String,
    /// Net activity summed over the range (negative = money out).
    pub spent: Money,
}

/// Spending by category over `from..=to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpendingReport {
    /// First month of the range.
    pub from: Month,
    /// Last month of the range.
    pub to: Month,
    /// Nonzero rows, most spent first (ties: name, then id).
    pub rows: Vec<SpendingRow>,
    /// Sum of all rows.
    pub total: Money,
}

/// Sum each Standard category's net activity over `from..=to`.
///
/// Inflow categories are income, and credit-card payment categories only
/// move money toward the card (their activity is derived) — both are
/// excluded so the report shows spending, once, in the category that spent
/// it. Refunds net against their category, matching monthly activity.
///
/// # Errors
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn spending(state: &BudgetState, from: Month, to: Month) -> Result<SpendingReport, CoreError> {
    let mut rows = Vec::new();
    let mut total = Money::ZERO;
    for record in state.categories.values() {
        if record.deleted || !matches!(record.category.kind, CategoryKind::Standard) {
            continue;
        }
        let mut spent = Money::ZERO;
        for month in from.range_inclusive(to) {
            spent = spent.checked_add(activity(state, record.category.id, month)?)?;
        }
        if spent == Money::ZERO {
            continue;
        }
        total = total.checked_add(spent)?;
        rows.push(SpendingRow {
            category_id: record.category.id,
            name: record.category.name.clone(),
            spent,
        });
    }
    rows.sort_by(|a, b| (a.spent, &a.name, a.category_id).cmp(&(b.spent, &b.name, b.category_id)));
    Ok(SpendingReport {
        from,
        to,
        rows,
        total,
    })
}
