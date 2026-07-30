//! Age of Money (ROADMAP 6.2): how old, in days, is the cash being spent —
//! FIFO over the budget's combined cash pool.
//!
//! Algorithm (this file is normative; the golden fixture
//! `10_age_of_money.toml` pins a hand-computed result):
//!
//! - The cash pool is every on-budget account except credit cards. Cards are
//!   debt: a swipe spends no cash, the payment (cash → card transfer) does.
//! - Transactions in cash accounts are processed in `(date, id)` order,
//!   excluding split legs (parents carry the account movement) and
//!   excluding BOTH legs of cash↔cash transfers — money shuffled inside the
//!   pool is neither income nor consumption.
//! - Inflows (amount > 0) enqueue `(date, amount)` chunks. Outflows consume
//!   from the oldest chunk first; each outflow's age = days between its
//!   date and the date of the oldest chunk it starts consuming (0 when the
//!   pool is overdrawn — you cannot age money you don't have).
//! - Every cash outflow consumes (spends, card payments, transfers to
//!   tracking), but only non-transfer outflows are SPENDING and contribute
//!   an age sample.
//! - Age of Money = the mean of the last 10 samples (all of them when
//!   fewer), rounded down. `None` until the first cash spend.

use std::collections::VecDeque;

use crate::entities::AccountKind;
use crate::error::CoreError;
use crate::state::BudgetState;

/// Compute the Age of Money over the full ledger. See the module docs for
/// the normative algorithm.
///
/// # Errors
/// Currently infallible; `Result` keeps the signature uniform with the rest
/// of the engine and free to gain overflow checks.
pub fn age_of_money(state: &BudgetState) -> Result<Option<u64>, CoreError> {
    let is_cash = |account| {
        state
            .accounts
            .get(&account)
            .is_some_and(|a| a.on_budget && !matches!(a.kind, AccountKind::CreditCard))
    };

    let mut flows: Vec<_> = state
        .transactions
        .values()
        .filter(|record| !record.deleted)
        .map(|record| &record.transaction)
        .filter(|txn| txn.parent_id.is_none() && is_cash(txn.account_id))
        .filter(|txn| {
            // Drop cash↔cash transfer legs (both sides inside the pool).
            txn.transfer_pair_id.is_none_or(|pair| {
                !state
                    .transactions
                    .get(&pair)
                    .is_some_and(|p| is_cash(p.transaction.account_id))
            })
        })
        .collect();
    flows.sort_by_key(|txn| (txn.date, txn.id));

    let mut queue: VecDeque<(chrono::NaiveDate, i64)> = VecDeque::new();
    let mut samples: VecDeque<u64> = VecDeque::new();
    for txn in flows {
        if txn.amount.0 > 0 {
            queue.push_back((txn.date, txn.amount.0));
            continue;
        }
        if txn.amount.0 == 0 {
            continue;
        }
        let mut remaining = txn.amount.0.unsigned_abs();
        let age = queue.front().map_or(0, |&(date, _)| {
            u64::try_from((txn.date - date).num_days()).unwrap_or(0)
        });
        while remaining > 0 {
            let Some(front) = queue.front_mut() else {
                break; // overdrawn: the rest consumes nothing
            };
            let take = remaining.min(front.1.unsigned_abs());
            front.1 -= i64::try_from(take).unwrap_or(i64::MAX);
            remaining -= take;
            if front.1 == 0 {
                queue.pop_front();
            }
        }
        if txn.transfer_pair_id.is_none() {
            samples.push_back(age);
            if samples.len() > 10 {
                samples.pop_front();
            }
        }
    }
    if samples.is_empty() {
        return Ok(None);
    }
    let sum: u64 = samples.iter().sum();
    Ok(Some(sum / samples.len() as u64))
}
