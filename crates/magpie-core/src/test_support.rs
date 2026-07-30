//! Deterministic builders for tests (unit, integration, and golden runners).
//! Hidden from docs; not part of the public API contract.
//!
//! Ids are drawn from a process-wide counter so every builder call yields a
//! fresh, reproducible id without randomness (core purity, CLAUDE.md rule 2).

use std::sync::atomic::{AtomicU64, Ordering};

use chrono::NaiveDate;
use uuid::Uuid;

use crate::entities::{
    Account, AccountKind, Category, CategoryGroup, CategoryKind, ClearedStatus, Payee, Transaction,
};
use crate::event::EventKind;
use crate::ids::{AccountId, CategoryGroupId, CategoryId, PayeeId, TransactionId};
use crate::money::Money;
use crate::state::BudgetState;

/// Fixed id: an on-budget checking account.
pub const ACC_A: AccountId = AccountId(Uuid::from_u128(0xA001));
/// Fixed id: a second on-budget account.
pub const ACC_B: AccountId = AccountId(Uuid::from_u128(0xA002));
/// Fixed id: an off-budget tracking account.
pub const TRACKING: AccountId = AccountId(Uuid::from_u128(0xA003));
/// Fixed id: an on-budget credit-card account.
pub const CARD: AccountId = AccountId(Uuid::from_u128(0xA004));

static NEXT_ID: AtomicU64 = AtomicU64::new(0x1000_0000);

/// A fresh unique id (deterministic per process, unique across calls).
#[must_use]
pub fn fresh_uuid() -> Uuid {
    Uuid::from_u128(u128::from(NEXT_ID.fetch_add(1, Ordering::Relaxed)))
}

/// Default transaction date used by builders.
#[must_use]
pub fn default_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 7, 15).expect("valid date")
}

/// An on-budget account with the given id and name.
#[must_use]
pub fn on_budget_account(id: AccountId, name: &str) -> Account {
    Account {
        id,
        name: name.to_owned(),
        kind: AccountKind::Checking,
        on_budget: true,
        closed: false,
    }
}

/// An off-budget tracking account with the given id.
#[must_use]
pub fn tracking_account(id: AccountId, name: &str) -> Account {
    Account {
        id,
        name: name.to_owned(),
        kind: AccountKind::Tracking,
        on_budget: false,
        closed: false,
    }
}

/// An on-budget credit-card account with the given id.
#[must_use]
pub fn card_account(id: AccountId, name: &str) -> Account {
    Account {
        id,
        name: name.to_owned(),
        kind: AccountKind::CreditCard,
        on_budget: true,
        closed: false,
    }
}

/// The payment category paired with `card`, in `group`.
#[must_use]
pub fn payment_category(group: CategoryGroupId, card: AccountId) -> Category {
    Category {
        id: CategoryId(fresh_uuid()),
        group_id: group,
        name: "Card Payment".to_owned(),
        hidden: false,
        kind: CategoryKind::CreditCardPayment { account_id: card },
    }
}

/// State with `ACC_A` (checking) only.
#[must_use]
pub fn state_with_checking_account() -> BudgetState {
    let mut state = BudgetState::new();
    state
        .apply_kind(&EventKind::AccountCreated {
            account: on_budget_account(ACC_A, "Checking"),
        })
        .expect("valid fixture");
    state
}

/// State with `ACC_A` and `ACC_B`, both on-budget.
#[must_use]
pub fn two_on_budget_accounts() -> BudgetState {
    let mut state = state_with_checking_account();
    state
        .apply_kind(&EventKind::AccountCreated {
            account: on_budget_account(ACC_B, "Savings"),
        })
        .expect("valid fixture");
    state
}

/// State with `ACC_A` (on-budget) and `TRACKING` (off-budget).
#[must_use]
pub fn on_budget_plus_tracking() -> BudgetState {
    let mut state = state_with_checking_account();
    state
        .apply_kind(&EventKind::AccountCreated {
            account: tracking_account(TRACKING, "Brokerage"),
        })
        .expect("valid fixture");
    state
}

/// A payee with a fresh id.
#[must_use]
pub fn payee(name: &str) -> Payee {
    Payee {
        id: PayeeId(fresh_uuid()),
        name: name.to_owned(),
        transfer_account_id: None,
    }
}

/// A category group ("Everyday") plus two standard categories in it.
#[must_use]
pub fn two_categories() -> (CategoryGroup, Category, Category) {
    let group = CategoryGroup {
        id: CategoryGroupId(fresh_uuid()),
        name: "Everyday".to_owned(),
        sort_order: 0,
    };
    let eating = Category {
        id: CategoryId(fresh_uuid()),
        group_id: group.id,
        name: "Eating out".to_owned(),
        hidden: false,
        kind: CategoryKind::Standard,
    };
    let groceries = Category {
        id: CategoryId(fresh_uuid()),
        group_id: group.id,
        name: "Groceries".to_owned(),
        hidden: false,
        kind: CategoryKind::Standard,
    };
    (group, eating, groceries)
}

/// An uncategorized transaction in `account` for `amount` minor units.
#[must_use]
pub fn plain_txn(account: AccountId, amount: i64, payee_id: Option<PayeeId>) -> Transaction {
    Transaction {
        id: TransactionId(fresh_uuid()),
        account_id: account,
        date: default_date(),
        payee_id,
        category_id: None,
        amount: Money(amount),
        memo: String::new(),
        cleared: ClearedStatus::Uncleared,
        parent_id: None,
        transfer_pair_id: None,
        import_id: None,
    }
}

/// A categorized transaction.
#[must_use]
pub fn categorized_txn(account: AccountId, amount: i64, category: CategoryId) -> Transaction {
    let mut txn = plain_txn(account, amount, None);
    txn.category_id = Some(category);
    txn
}

/// A linked pair of transfer legs: `amount` leaves `from`, arrives in `to`.
/// Neither leg carries a category (adjust for mixed transfers in the test).
#[must_use]
pub fn transfer_pair(from: AccountId, to: AccountId, amount: i64) -> (Transaction, Transaction) {
    let mut leg_a = plain_txn(from, amount, None);
    let mut leg_b = plain_txn(to, -amount, None);
    leg_a.transfer_pair_id = Some(leg_b.id);
    leg_b.transfer_pair_id = Some(leg_a.id);
    leg_b.date = leg_a.date;
    (leg_a, leg_b)
}
