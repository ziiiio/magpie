//! Carryover and available (ARCHITECTURE § 5).
//!
//! `available(c, m) = carryover(c, m) + assigned(c, m) + activity(c, m)`
//!
//! `carryover(c, m) = max(available(c, m-1), 0)` for standard categories:
//! cash overspending does NOT roll forward (it is deducted from next month's
//! Ready to Assign instead — task 1.4). For `CreditCardPayment` categories
//! negative balances DO roll forward: they are debt. These differ on purpose;
//! see ARCHITECTURE § 5 before touching either.

use crate::entities::CategoryKind;
use crate::error::CoreError;
use crate::ids::CategoryId;
use crate::money::Money;
use crate::month::Month;
use crate::state::{AllocationKey, BudgetState};

use super::activity;

/// The absolute assignment for (category, month), 0 when never set.
#[must_use]
pub fn assigned(state: &BudgetState, category: CategoryId, month: Month) -> Money {
    state
        .allocations
        .get(&AllocationKey {
            category_id: category,
            month,
        })
        .copied()
        .unwrap_or(Money::ZERO)
}

/// What rolls into `month` from the previous month for this category.
///
/// # Errors
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn carryover(
    state: &BudgetState,
    category: CategoryId,
    month: Month,
) -> Result<Money, CoreError> {
    let Some(floor) = earliest_month(state) else {
        return Ok(Money::ZERO);
    };
    if month <= floor {
        return Ok(Money::ZERO);
    }
    let prev = available_from(state, category, floor, month.pred())?;
    Ok(roll(state, category, prev))
}

/// `carryover + assigned + activity` for the month.
///
/// # Errors
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn available(
    state: &BudgetState,
    category: CategoryId,
    month: Month,
) -> Result<Money, CoreError> {
    let floor = earliest_month(state).unwrap_or(month);
    available_from(state, category, floor.min(month), month)
}

/// Fold `available` from `floor` through `month` inclusive.
fn available_from(
    state: &BudgetState,
    category: CategoryId,
    floor: Month,
    month: Month,
) -> Result<Money, CoreError> {
    let mut avail = Money::ZERO;
    for m in floor.range_inclusive(month) {
        let carry = if m == floor {
            Money::ZERO
        } else {
            roll(state, category, avail)
        };
        avail = carry
            .checked_add(assigned(state, category, m))?
            .checked_add(activity(state, category, m)?)?;
    }
    Ok(avail)
}

/// Apply the category-kind-specific rollover rule to last month's available.
fn roll(state: &BudgetState, category: CategoryId, prev_available: Money) -> Money {
    let is_debt_category = matches!(
        state.categories.get(&category),
        Some(record) if matches!(record.category.kind, CategoryKind::CreditCardPayment { .. })
    );
    if is_debt_category {
        prev_available
    } else {
        prev_available.clamp_non_negative()
    }
}

/// The first month any data exists for: the budget's `first_month` if set,
/// else the earliest allocation or live-transaction month.
#[must_use]
pub fn earliest_month(state: &BudgetState) -> Option<Month> {
    let settings_floor = state.settings.as_ref().map(|s| s.first_month);
    let alloc_floor = state.allocations.keys().map(|k| k.month).min();
    let txn_floor = state
        .transactions
        .values()
        .filter(|r| !r.deleted)
        .map(|r| Month::from_date(r.transaction.date))
        .min();
    [settings_floor, alloc_floor, txn_floor]
        .into_iter()
        .flatten()
        .min()
}
