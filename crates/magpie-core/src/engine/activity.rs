//! Per-category monthly activity, including credit-card pairing
//! (ARCHITECTURE § 5).
//!
//! For standard categories, `activity(c, m)` is the raw sum of live,
//! categorized transaction amounts in on-budget accounts that month. Splits
//! count per-leg; on↔on transfer legs carry no category and contribute
//! nothing; the categorized on-budget leg of a mixed transfer counts like any
//! outflow/inflow.
//!
//! For `CreditCardPayment` categories, activity is derived:
//!
//! ```text
//! payment_activity(card K, m) =
//!     Σ over standard categories c of funded_move(K, c, m)   (≥ 0 for spends)
//!   − Σ amounts of K's uncategorized on↔on transfer legs in m (payments in)
//!   + raw activity categorized directly to the payment category (rare)
//! ```
//!
//! `funded_move` is the card spending that the envelope actually covered:
//! overspending on a category is attributed to its card spending first (up to
//! that spending), and that unfunded portion stays out of the payment
//! category — it is card debt (`unfunded_credit_overspending`). When several
//! cards spend from one overspent category, the unfunded portion is attributed
//! card-by-card in account-id order (deterministic; rare in practice). Net
//! card refunds in a category move back in full.

use crate::entities::{AccountKind, CategoryKind};
use crate::error::CoreError;
use crate::ids::{AccountId, CategoryId};
use crate::money::Money;
use crate::month::Month;
use crate::state::BudgetState;

use super::carryover::available;

/// Monthly activity for one category (payment categories included).
///
/// # Errors
/// [`CoreError::MoneyOverflow`] if a sum leaves `i64`.
pub fn activity(
    state: &BudgetState,
    category: CategoryId,
    month: Month,
) -> Result<Money, CoreError> {
    match state.categories.get(&category).map(|r| r.category.kind) {
        Some(CategoryKind::CreditCardPayment { account_id }) => {
            payment_activity(state, account_id, category, month)
        }
        _ => raw_activity(state, category, month),
    }
}

/// The plain categorized-transaction sum (no credit-card derivation).
pub(crate) fn raw_activity(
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

/// This month's credit overspending across all standard categories: the
/// portion of each category's overspend attributable to card spending. It is
/// card debt no envelope covers; at rollover it vanishes from category-land
/// without touching RTA (unlike cash overspending).
///
/// # Errors
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn unfunded_credit_overspending(state: &BudgetState, month: Month) -> Result<Money, CoreError> {
    let mut total = Money::ZERO;
    for category in standard_categories(state) {
        let overspend = overspend(state, category, month)?;
        if overspend > Money::ZERO {
            let card_spend = total_card_spend_pos(state, category, month)?;
            total = total.checked_add(overspend.min(card_spend))?;
        }
    }
    Ok(total)
}

/// The cash-attributed portion of a standard category's overspend this month
/// (what hits next month's RTA; the credit-attributed rest becomes card debt).
///
/// # Errors
/// [`CoreError::MoneyOverflow`] on sum overflow.
pub fn cash_overspend_portion(
    state: &BudgetState,
    category: CategoryId,
    month: Month,
) -> Result<Money, CoreError> {
    let overspend = overspend(state, category, month)?;
    if overspend <= Money::ZERO {
        return Ok(Money::ZERO);
    }
    let credit = overspend.min(total_card_spend_pos(state, category, month)?);
    overspend.checked_sub(credit)
}

fn overspend(state: &BudgetState, category: CategoryId, month: Month) -> Result<Money, CoreError> {
    let avail = available(state, category, month)?;
    Ok(avail.checked_neg()?.clamp_non_negative())
}

/// All live card accounts in id order (deterministic attribution).
fn card_accounts(state: &BudgetState) -> impl Iterator<Item = AccountId> + '_ {
    state
        .accounts
        .values()
        .filter(|account| account.kind == AccountKind::CreditCard && account.on_budget)
        .map(|account| account.id)
}

fn standard_categories(state: &BudgetState) -> Vec<CategoryId> {
    state
        .categories
        .values()
        .filter(|record| !record.deleted && record.category.kind == CategoryKind::Standard)
        .map(|record| record.category.id)
        .collect()
}

/// Net of a category's transactions on one card that month (negative=spend).
fn card_category_net(
    state: &BudgetState,
    card: AccountId,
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
                txn.account_id == card
                    && txn.category_id == Some(category)
                    && Month::from_date(txn.date) == month
            })
            .map(|txn| txn.amount),
    )
}

/// Positive card spending on a category summed across all cards.
fn total_card_spend_pos(
    state: &BudgetState,
    category: CategoryId,
    month: Month,
) -> Result<Money, CoreError> {
    let mut total = Money::ZERO;
    for card in card_accounts(state).collect::<Vec<_>>() {
        let net = card_category_net(state, card, category, month)?;
        total = total.checked_add(net.checked_neg()?.clamp_non_negative())?;
    }
    Ok(total)
}

/// The move into `card`'s payment category from category `category` this
/// month: card spending minus this card's attributed share of the category's
/// overspend; net refunds move back in full (negative).
fn funded_move(
    state: &BudgetState,
    card: AccountId,
    category: CategoryId,
    month: Month,
) -> Result<Money, CoreError> {
    let mut remaining =
        overspend(state, category, month)?.min(total_card_spend_pos(state, category, month)?);
    for other in card_accounts(state).collect::<Vec<_>>() {
        let net = card_category_net(state, other, category, month)?;
        let pos = net.checked_neg()?.clamp_non_negative();
        let take = remaining.min(pos);
        remaining = remaining.checked_sub(take)?;
        if other == card {
            return if pos > Money::ZERO {
                pos.checked_sub(take)
            } else {
                // Net refund (or nothing): moves back in full.
                net.checked_neg()
            };
        }
    }
    Ok(Money::ZERO)
}

/// See module docs.
fn payment_activity(
    state: &BudgetState,
    card: AccountId,
    payment_category: CategoryId,
    month: Month,
) -> Result<Money, CoreError> {
    // Direct categorization to the payment category (rare but legal).
    let mut total = raw_activity(state, payment_category, month)?;

    // Payments (and cash advances): uncategorized transfer legs on the card
    // whose far side is on-budget. Money into the card consumes the envelope.
    let transfer_net = Money::checked_sum(
        state
            .transactions
            .values()
            .filter(|record| !record.deleted)
            .map(|record| &record.transaction)
            .filter(|txn| {
                txn.account_id == card
                    && txn.category_id.is_none()
                    && txn.transfer_pair_id.is_some()
                    && Month::from_date(txn.date) == month
            })
            .map(|txn| txn.amount),
    )?;
    total = total.checked_sub(transfer_net)?;

    // Funded spending moves in from every standard category.
    for category in standard_categories(state) {
        total = total.checked_add(funded_move(state, card, category, month)?)?;
    }
    Ok(total)
}
