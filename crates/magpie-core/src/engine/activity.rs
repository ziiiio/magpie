//! Per-category monthly activity (ARCHITECTURE § 5).
//!
//! `activity(c, m)` = sum of amounts of all live transactions in on-budget
//! accounts dated in `m` with category `c`. Splits count per-leg (the parent
//! carries no category, so it naturally contributes nothing). On↔on-budget
//! transfer legs carry no category and contribute nothing; the on-budget leg
//! of a mixed transfer is categorized and counts like any outflow/inflow.
//! Credit-card pairing moves layer on top of this in task 1.5.

use crate::error::CoreError;
use crate::ids::CategoryId;
use crate::money::Money;
use crate::month::Month;
use crate::state::BudgetState;

/// Monthly activity for one category.
///
/// # Errors
/// [`CoreError::MoneyOverflow`] if the sum leaves `i64`.
pub fn activity(
    state: &BudgetState,
    category: CategoryId,
    month: Month,
) -> Result<Money, CoreError> {
    Money::checked_sum(
        state
            .transactions
            .values()
            .filter(|record| !record.deleted)
            .map(|record| &record.transaction)
            .filter(|txn| {
                txn.category_id == Some(category)
                    && state.is_on_budget(txn.account_id) == Some(true)
                    && Month::from_date(txn.date) == month
            })
            .map(|txn| txn.amount),
    )
}
