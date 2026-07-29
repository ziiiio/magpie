//! `CoreError` — the error type of `magpie-core`.
//!
//! Core never panics on invalid input; validation errors are values
//! (CODEBASE_GUIDE.md conventions). Variants are added as the domain grows.

use thiserror::Error;

/// Errors produced by the pure domain core.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum CoreError {
    /// A money computation overflowed `i64` minor units.
    #[error("money arithmetic overflowed i64 minor units")]
    MoneyOverflow,

    /// A month number outside `1..=12` was supplied.
    #[error("invalid month {year:04}-{month:02}: month must be 1..=12")]
    InvalidMonth {
        /// The year component as supplied.
        year: u16,
        /// The rejected month component.
        month: u8,
    },

    /// A string did not parse as `YYYY-MM`.
    #[error("cannot parse {0:?} as a month (expected YYYY-MM)")]
    UnparsableMonth(String),

    /// An event referenced an entity that does not exist (or is tombstoned).
    #[error("{entity:?} {id} not found (or deleted)")]
    NotFound {
        /// What kind of entity was referenced.
        entity: EntityKind,
        /// The id that failed to resolve.
        id: uuid::Uuid,
    },

    /// A `*Created` event reused an id that is already present in the log.
    #[error("{entity:?} id {id} is already in use")]
    IdInUse {
        /// What kind of entity was created.
        entity: EntityKind,
        /// The duplicated id.
        id: uuid::Uuid,
    },

    /// `Tracking` accounts are off-budget by definition (ARCHITECTURE § 3.1).
    #[error("tracking account {account_id} must have on_budget = false")]
    TrackingAccountMustBeOffBudget {
        /// The offending account.
        account_id: crate::ids::AccountId,
    },

    /// A transfer between two on-budget accounts must have no category
    /// (ARCHITECTURE § 5; the type system allows it, the validator rejects it).
    #[error("transfer {transaction_id} between on-budget accounts must have no category")]
    TransferCategoryForbidden {
        /// The offending leg.
        transaction_id: crate::ids::TransactionId,
    },

    /// The on-budget leg of an on↔off-budget transfer requires a category
    /// (it behaves as outflow/inflow, ARCHITECTURE § 5).
    #[error("on-budget leg {transaction_id} of a mixed transfer requires a category")]
    TransferCategoryRequired {
        /// The offending leg.
        transaction_id: crate::ids::TransactionId,
    },

    /// Transactions in off-budget (tracking) accounts carry no category.
    #[error("transaction {transaction_id} in an off-budget account must have no category")]
    OffBudgetCategoryForbidden {
        /// The offending transaction.
        transaction_id: crate::ids::TransactionId,
    },

    /// The two legs of a transfer disagree (amounts must mirror exactly,
    /// dates must match, accounts must differ, pair ids must point at each
    /// other).
    #[error("transfer legs of {transaction_id} are not symmetric")]
    TransferPairMismatch {
        /// The leg being applied.
        transaction_id: crate::ids::TransactionId,
    },

    /// A transfer cannot have both legs in the same account.
    #[error("transfer {transaction_id} has both legs in the same account")]
    TransferSameAccount {
        /// The offending leg.
        transaction_id: crate::ids::TransactionId,
    },

    /// A split parent carries no category; its legs do (CLAUDE.md).
    #[error("split parent {transaction_id} must have no category")]
    SplitParentHasCategory {
        /// The offending parent.
        transaction_id: crate::ids::TransactionId,
    },

    /// The split parent's amount must equal the sum of its live legs.
    #[error("split family of parent {parent_id} does not sum to the parent amount")]
    SplitSumMismatch {
        /// The family's parent.
        parent_id: crate::ids::TransactionId,
    },

    /// Split legs carry the categories; an uncategorized leg is invalid.
    #[error("split leg {transaction_id} requires a category")]
    SplitLegRequiresCategory {
        /// The offending leg.
        transaction_id: crate::ids::TransactionId,
    },

    /// Split legs cannot themselves be split parents.
    #[error("transaction {transaction_id} nests splits (leg of a leg)")]
    NestedSplit {
        /// The offending transaction.
        transaction_id: crate::ids::TransactionId,
    },

    /// A transaction cannot be both a split leg and a transfer leg in v1.
    #[error("transaction {transaction_id} is both a split leg and a transfer leg")]
    SplitTransferCombination {
        /// The offending transaction.
        transaction_id: crate::ids::TransactionId,
    },

    /// `parent_id` and `transfer_pair_id` are immutable once set.
    #[error("structural fields of {transaction_id} (parent/transfer pair) are immutable")]
    StructuralFieldImmutable {
        /// The transaction being updated.
        transaction_id: crate::ids::TransactionId,
    },

    /// Money cannot be assigned to an Inflow category — Inflow *is* Ready to
    /// Assign; allocating to it would leak money out of the conservation law.
    #[error("cannot allocate to inflow category {category_id}")]
    AllocationToInflowForbidden {
        /// The Inflow category targeted.
        category_id: crate::ids::CategoryId,
    },

    /// Credit-card accounts participate in budgeting (their spending funds
    /// the payment category); they cannot be off-budget.
    #[error("credit-card account {account_id} must be on-budget")]
    CardAccountMustBeOnBudget {
        /// The offending account.
        account_id: crate::ids::AccountId,
    },

    /// Each credit-card account has exactly one payment category.
    #[error("card account {account_id} already has a payment category")]
    DuplicatePaymentCategory {
        /// The card account.
        account_id: crate::ids::AccountId,
    },

    /// A `CreditCardPayment` category must reference a credit-card account.
    #[error("payment category {category_id} must reference a credit-card account")]
    PaymentCategoryRequiresCardAccount {
        /// The offending category.
        category_id: crate::ids::CategoryId,
    },

    /// Payment categories live in lockstep with their card account: they can
    /// only be deleted once the account is closed.
    #[error("payment category {category_id} cannot be deleted while its card account is open")]
    PaymentCategoryDeletionForbidden {
        /// The offending category.
        category_id: crate::ids::CategoryId,
    },

    /// A category's kind is immutable after creation.
    #[error("category {category_id} cannot change kind")]
    CategoryKindImmutable {
        /// The category being updated.
        category_id: crate::ids::CategoryId,
    },

    /// Card transactions cannot be categorized to Inflow: card credits raise
    /// the card balance, not cash, so routing them to RTA would break the
    /// conservation law.
    #[error("card transaction {transaction_id} cannot be categorized to Inflow")]
    CardInflowForbidden {
        /// The offending transaction.
        transaction_id: crate::ids::TransactionId,
    },

    /// A payee cannot be merged into itself.
    #[error("payee {payee_id} cannot merge into itself")]
    SelfMerge {
        /// The payee in question.
        payee_id: crate::ids::PayeeId,
    },
}

/// The kind of entity an id-resolution error refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityKind {
    /// An account.
    Account,
    /// A payee.
    Payee,
    /// A category group.
    CategoryGroup,
    /// A category.
    Category,
    /// A transaction.
    Transaction,
}
