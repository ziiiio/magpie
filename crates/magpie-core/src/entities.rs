//! Entity structs per ARCHITECTURE.md § 3.1.
//!
//! These are plain data carriers; semantic rules (e.g. "`Tracking` implies
//! `on_budget = false`", transfer/category constraints) are enforced by
//! `validate` and `state`, not by construction.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::ids::{AccountId, BudgetId, CategoryGroupId, CategoryId, PayeeId, TransactionId};
use crate::money::Money;
use crate::month::Month;

/// A budget: one event log, one currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    /// Identity of the budget.
    pub id: BudgetId,
    /// Display name.
    pub name: String,
    /// ISO 4217 currency code (exactly one currency per budget in v1).
    pub currency: String,
    /// First month the budget covers.
    pub first_month: Month,
}

/// The kind of an account. `Tracking` accounts are off-budget by definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccountKind {
    /// On-budget checking account.
    Checking,
    /// On-budget savings account.
    Savings,
    /// On-budget cash.
    Cash,
    /// On-budget credit card; pairs with a `CreditCardPayment` category.
    CreditCard,
    /// Off-budget tracking account (implies `on_budget = false`).
    Tracking,
}

/// A bank/cash/card account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Identity of the account.
    pub id: AccountId,
    /// Display name.
    pub name: String,
    /// Account kind.
    pub kind: AccountKind,
    /// Whether the account participates in envelope budgeting.
    pub on_budget: bool,
    /// Closed accounts are hidden from entry UIs but keep their history.
    pub closed: bool,
}

/// A payee. `transfer_account_id` set means "Transfer to/from account X".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payee {
    /// Identity of the payee.
    pub id: PayeeId,
    /// Display name.
    pub name: String,
    /// When set, this payee represents a transfer with the named account.
    pub transfer_account_id: Option<AccountId>,
}

/// A group of categories, ordered in the UI by `sort_order`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryGroup {
    /// Identity of the group.
    pub id: CategoryGroupId,
    /// Display name.
    pub name: String,
    /// UI ordering key.
    pub sort_order: i32,
}

/// The kind of a category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CategoryKind {
    /// Ordinary envelope.
    Standard,
    /// The payment envelope paired 1:1 with a credit-card account.
    CreditCardPayment {
        /// The paired credit-card account.
        account_id: AccountId,
    },
    /// Inflow: Ready to Assign.
    Inflow,
}

/// A budget category (envelope).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    /// Identity of the category.
    pub id: CategoryId,
    /// Owning group.
    pub group_id: CategoryGroupId,
    /// Display name.
    pub name: String,
    /// Hidden categories keep history but leave entry UIs.
    pub hidden: bool,
    /// Category kind.
    pub kind: CategoryKind,
}

/// Clearing status of a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClearedStatus {
    /// Entered but not seen on a statement.
    Uncleared,
    /// Seen on a statement.
    Cleared,
    /// Locked by a reconciliation.
    Reconciled,
}

/// A transaction or a split leg (leg iff `parent_id` is set).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    /// Identity of the transaction.
    pub id: TransactionId,
    /// Account the transaction belongs to.
    pub account_id: AccountId,
    /// Civil date, interpreted in the budget's locale by clients only.
    pub date: NaiveDate,
    /// Payee, if any.
    pub payee_id: Option<PayeeId>,
    /// Category. `None` for on-budget↔on-budget transfers and split parents.
    pub category_id: Option<CategoryId>,
    /// Signed amount in minor units: negative = outflow.
    pub amount: Money,
    /// Free-form memo.
    pub memo: String,
    /// Clearing status.
    pub cleared: ClearedStatus,
    /// Set on split legs; points at the parent transaction.
    pub parent_id: Option<TransactionId>,
    /// Links the two legs of a transfer.
    pub transfer_pair_id: Option<TransactionId>,
    /// Statement-import linkage (ADR 0006): set when this transaction was
    /// created or matched by an import; the same statement line always maps
    /// to the same id, making re-imports no-ops. Absent in pre-5.2 events
    /// (serde default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_id: Option<String>,
}

/// Absolute assignment of money to a category for a month
/// (one row per category × month).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonthAllocation {
    /// Owning budget.
    pub budget_id: BudgetId,
    /// The category assigned to.
    pub category_id: CategoryId,
    /// The month assigned in.
    pub month: Month,
    /// Absolute assigned amount (not a delta).
    pub assigned: Money,
}
