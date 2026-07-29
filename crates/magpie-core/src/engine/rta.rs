//! Ready to Assign (ARCHITECTURE § 5), implemented incrementally:
//!
//! ```text
//! rta(m) = rta(m-1)
//!        + inflow_to_rta(m)                    // activity of Inflow categories
//!        - total_assigned(m)                   // absolute allocations that month
//!        + sum of cash overspending from (m-1) // negative availables that reset
//! ```
//!
//! The conservation law ties it to category-land and cash:
//! `sum(available(c, m)) + rta(m) == cash in on-budget accounts at end of m`
//! for fully categorized streams (every on-budget transaction is Inflow-
//! categorized, envelope-categorized, or an on↔on transfer). The property
//! test `prop_conservation` asserts this on random event streams; if it
//! fails, the engine is wrong — never adjust the test (CLAUDE.md).
//!
//! Deleted categories: their allocations and availables drop out of every sum
//! (money returns to RTA); `CategoryDeleted` re-points their transactions.

use crate::entities::CategoryKind;
use crate::error::CoreError;
use crate::money::Money;
use crate::month::Month;
use crate::state::BudgetState;

use super::activity;
use super::carryover::earliest_month;

/// Ready to Assign at the end of `month`.
///
/// # Errors
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn rta(state: &BudgetState, month: Month) -> Result<Money, CoreError> {
    let Some(floor) = earliest_month(state) else {
        return Ok(Money::ZERO);
    };
    if month < floor {
        return Ok(Money::ZERO);
    }
    let mut total = Money::ZERO;
    for m in floor.range_inclusive(month) {
        if m > floor {
            total = total.checked_add(cash_overspending(state, m.pred())?)?;
        }
        total = total
            .checked_add(inflow_to_rta(state, m)?)?
            .checked_sub(total_assigned(state, m)?)?;
    }
    Ok(total)
}

/// Activity of Inflow-kind categories in `month` (income routed to RTA).
///
/// # Errors
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn inflow_to_rta(state: &BudgetState, month: Month) -> Result<Money, CoreError> {
    Money::checked_sum(
        live_categories_of_kind(state, |kind| matches!(kind, CategoryKind::Inflow))
            .map(|id| activity(state, id, month))
            .collect::<Result<Vec<_>, _>>()?,
    )
}

/// Sum of absolute allocations in `month` across live categories.
///
/// # Errors
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn total_assigned(state: &BudgetState, month: Month) -> Result<Money, CoreError> {
    Money::checked_sum(
        state
            .allocations
            .iter()
            .filter(|(key, _)| key.month == month && state.live_category(key.category_id).is_some())
            .map(|(_, assigned)| *assigned),
    )
}

/// Sum of negative availables that reset at the end of `month` AND hit the
/// next month's RTA — the cash-attributed portion only. The credit-attributed
/// portion (up to each category's card spending) is card debt: it resets too
/// but never touches RTA (ARCHITECTURE § 5; CLAUDE.md "things agents get
/// wrong"). CreditCardPayment categories are excluded entirely: their debt
/// rolls forward.
///
/// # Errors
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn cash_overspending(state: &BudgetState, month: Month) -> Result<Money, CoreError> {
    let standard = live_categories_of_kind(state, |kind| matches!(kind, CategoryKind::Standard))
        .collect::<Vec<_>>();
    let mut total = Money::ZERO;
    for id in standard {
        let cash_portion = super::activity::cash_overspend_portion(state, id, month)?;
        total = total.checked_sub(cash_portion)?;
    }
    Ok(total)
}

fn live_categories_of_kind<'a>(
    state: &'a BudgetState,
    pred: impl Fn(&CategoryKind) -> bool + 'a,
) -> impl Iterator<Item = crate::ids::CategoryId> + 'a {
    state
        .categories
        .values()
        .filter(move |record| !record.deleted && pred(&record.category.kind))
        .map(|record| record.category.id)
}
