//! Event validation against prior state (ARCHITECTURE § 3–5 rules;
//! CLAUDE.md "things agents get wrong").
//!
//! `plan` performs EVERY check and EVERY fallible computation for an event and
//! returns a [`Plan`] of pre-computed effects, so `BudgetState::commit` can
//! mutate infallibly and an invalid event can never half-apply.
//!
//! Interpretations encoded here (flagged in the task 1.2 PR; the tests are the
//! spec):
//! - **Splits build bottom-up.** Legs are created first (their `parent_id`
//!   points at a not-yet-existing id); creating the parent then validates the
//!   family sum. Any event that would leave legs not summing to a live
//!   parent's amount is rejected; deleting the parent cascades to its legs.
//! - **Transfers**: the client creates both legs explicitly; the second leg
//!   must mirror the first exactly (negated amount, same date, crossed pair
//!   ids, different accounts). Updates to one leg are mirrored to the other
//!   by core (amount negated, date and memo copied; account, category,
//!   cleared, payee stay per-leg). Deleting either leg tombstones both.
//! - **Category placement**: on↔on transfers carry no category on either
//!   leg; on↔off transfers carry the category on the on-budget leg;
//!   off-budget transactions never carry categories.
//! - `parent_id` / `transfer_pair_id` are immutable once written; splits and
//!   transfers cannot combine on one transaction in v1.

use crate::entities::Transaction;
use crate::error::{CoreError, EntityKind};
use crate::event::EventKind;
use crate::ids::TransactionId;
use crate::money::Money;
use crate::state::BudgetState;

/// Pre-computed effects of a valid event.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// For transfer-leg updates: the pair's full new (mirrored) value.
    pub(crate) mirror: Option<Transaction>,
    /// For deletions: every transaction id to tombstone (target + cascade).
    pub(crate) tombstones: Vec<TransactionId>,
}

/// Validate `kind` against `state` and produce the mutation plan.
pub(crate) fn plan(state: &BudgetState, kind: &EventKind) -> Result<Plan, CoreError> {
    match kind {
        EventKind::AccountCreated { account } => {
            if state.accounts.contains_key(&account.id) {
                return Err(CoreError::IdInUse {
                    entity: EntityKind::Account,
                    id: account.id.0,
                });
            }
            check_account(account)?;
            Ok(Plan::default())
        }
        EventKind::AccountUpdated { account } => {
            if !state.accounts.contains_key(&account.id) {
                return Err(not_found(EntityKind::Account, account.id.0));
            }
            check_account(account)?;
            Ok(Plan::default())
        }
        EventKind::AccountClosed { account_id } => {
            if !state.accounts.contains_key(account_id) {
                return Err(not_found(EntityKind::Account, account_id.0));
            }
            Ok(Plan::default())
        }
        EventKind::PayeeCreated { payee } => {
            if state.payees.contains_key(&payee.id) {
                return Err(CoreError::IdInUse {
                    entity: EntityKind::Payee,
                    id: payee.id.0,
                });
            }
            check_payee_refs(state, payee)?;
            Ok(Plan::default())
        }
        EventKind::PayeeUpdated { payee } => {
            if state.live_payee(payee.id).is_none() {
                return Err(not_found(EntityKind::Payee, payee.id.0));
            }
            check_payee_refs(state, payee)?;
            Ok(Plan::default())
        }
        EventKind::PayeeMerged { payee_id, into } => {
            if payee_id == into {
                return Err(CoreError::SelfMerge {
                    payee_id: *payee_id,
                });
            }
            for id in [payee_id, into] {
                if state.live_payee(*id).is_none() {
                    return Err(not_found(EntityKind::Payee, id.0));
                }
            }
            Ok(Plan::default())
        }
        EventKind::CategoryGroupCreated { group } => {
            if state.category_groups.contains_key(&group.id) {
                return Err(CoreError::IdInUse {
                    entity: EntityKind::CategoryGroup,
                    id: group.id.0,
                });
            }
            Ok(Plan::default())
        }
        EventKind::CategoryGroupUpdated { group } => {
            if !state.category_groups.contains_key(&group.id) {
                return Err(not_found(EntityKind::CategoryGroup, group.id.0));
            }
            Ok(Plan::default())
        }
        EventKind::CategoryCreated { category } => {
            if state.categories.contains_key(&category.id) {
                return Err(CoreError::IdInUse {
                    entity: EntityKind::Category,
                    id: category.id.0,
                });
            }
            check_category_refs(state, category)?;
            Ok(Plan::default())
        }
        EventKind::CategoryUpdated { category } => {
            let Some(old) = state.live_category(category.id) else {
                return Err(not_found(EntityKind::Category, category.id.0));
            };
            if old.kind != category.kind {
                return Err(CoreError::CategoryKindImmutable {
                    category_id: category.id,
                });
            }
            check_category_refs(state, category)?;
            Ok(Plan::default())
        }
        EventKind::CategoryHidden { category_id } => {
            if state.live_category(*category_id).is_none() {
                return Err(not_found(EntityKind::Category, category_id.0));
            }
            Ok(Plan::default())
        }
        EventKind::CategoryDeleted {
            category_id,
            reassign_to,
        } => {
            let Some(category) = state.live_category(*category_id) else {
                return Err(not_found(EntityKind::Category, category_id.0));
            };
            // Lockstep lifecycle: a payment category leaves only with its
            // (closed) card account.
            if let crate::entities::CategoryKind::CreditCardPayment { account_id } = category.kind {
                if state.accounts.get(&account_id).is_some_and(|a| !a.closed) {
                    return Err(CoreError::PaymentCategoryDeletionForbidden {
                        category_id: *category_id,
                    });
                }
            }
            if let Some(target) = reassign_to {
                if target == category_id || state.live_category(*target).is_none() {
                    return Err(not_found(EntityKind::Category, target.0));
                }
            }
            Ok(Plan::default())
        }
        EventKind::TransactionCreated { transaction } => {
            if state.transactions.contains_key(&transaction.id) {
                return Err(CoreError::IdInUse {
                    entity: EntityKind::Transaction,
                    id: transaction.id.0,
                });
            }
            check_transaction(state, transaction, None)?;
            Ok(Plan::default())
        }
        EventKind::TransactionUpdated { transaction } => {
            let Some(old) = state.live_transaction(transaction.id) else {
                return Err(not_found(EntityKind::Transaction, transaction.id.0));
            };
            if old.parent_id != transaction.parent_id
                || old.transfer_pair_id != transaction.transfer_pair_id
            {
                return Err(CoreError::StructuralFieldImmutable {
                    transaction_id: transaction.id,
                });
            }
            check_transaction(state, transaction, Some(old))?;
            let mirror = match transaction
                .transfer_pair_id
                .and_then(|p| state.live_transaction(p))
            {
                Some(pair) => {
                    let mut mirror = pair.clone();
                    mirror.amount = transaction.amount.checked_neg()?;
                    mirror.date = transaction.date;
                    mirror.memo = transaction.memo.clone();
                    Some(mirror)
                }
                None => None,
            };
            Ok(Plan {
                mirror,
                tombstones: Vec::new(),
            })
        }
        EventKind::TransactionDeleted { transaction_id } => {
            let Some(target) = state.live_transaction(*transaction_id) else {
                return Err(not_found(EntityKind::Transaction, transaction_id.0));
            };
            // Deleting a leg while its parent lives would break the family
            // sum; the parent is the deletion handle.
            if let Some(parent) = target.parent_id {
                if state.live_transaction(parent).is_some() {
                    return Err(CoreError::SplitSumMismatch { parent_id: parent });
                }
            }
            let mut tombstones = vec![*transaction_id];
            if let Some(pair) = target.transfer_pair_id {
                if state.live_transaction(pair).is_some() {
                    tombstones.push(pair);
                }
            }
            // Split parent: cascade to all live legs.
            tombstones.extend(state.live_legs(*transaction_id).map(|leg| leg.id));
            Ok(Plan {
                mirror: None,
                tombstones,
            })
        }
        EventKind::AllocationSet { category_id, .. } => {
            let Some(category) = state.live_category(*category_id) else {
                return Err(not_found(EntityKind::Category, category_id.0));
            };
            // Inflow IS Ready to Assign; assigning to it would leak money out
            // of the conservation law (engine::rta module docs).
            if matches!(category.kind, crate::entities::CategoryKind::Inflow) {
                return Err(CoreError::AllocationToInflowForbidden {
                    category_id: *category_id,
                });
            }
            Ok(Plan::default())
        }
        EventKind::BudgetSettingsUpdated { .. } => Ok(Plan::default()),
    }
}

fn not_found(entity: EntityKind, id: uuid::Uuid) -> CoreError {
    CoreError::NotFound { entity, id }
}

fn check_account(account: &crate::entities::Account) -> Result<(), CoreError> {
    if account.kind == crate::entities::AccountKind::Tracking && account.on_budget {
        return Err(CoreError::TrackingAccountMustBeOffBudget {
            account_id: account.id,
        });
    }
    if account.kind == crate::entities::AccountKind::CreditCard && !account.on_budget {
        return Err(CoreError::CardAccountMustBeOnBudget {
            account_id: account.id,
        });
    }
    Ok(())
}

fn check_payee_refs(state: &BudgetState, payee: &crate::entities::Payee) -> Result<(), CoreError> {
    if let Some(account_id) = payee.transfer_account_id {
        if !state.accounts.contains_key(&account_id) {
            return Err(not_found(EntityKind::Account, account_id.0));
        }
    }
    Ok(())
}

fn check_category_refs(
    state: &BudgetState,
    category: &crate::entities::Category,
) -> Result<(), CoreError> {
    if !state.category_groups.contains_key(&category.group_id) {
        return Err(not_found(EntityKind::CategoryGroup, category.group_id.0));
    }
    if let crate::entities::CategoryKind::CreditCardPayment { account_id } = category.kind {
        let Some(account) = state.accounts.get(&account_id) else {
            return Err(not_found(EntityKind::Account, account_id.0));
        };
        if account.kind != crate::entities::AccountKind::CreditCard {
            return Err(CoreError::PaymentCategoryRequiresCardAccount {
                category_id: category.id,
            });
        }
        // Exactly one live payment category per card.
        let duplicate = state.categories.values().any(|record| {
            !record.deleted
                && record.category.id != category.id
                && matches!(
                    record.category.kind,
                    crate::entities::CategoryKind::CreditCardPayment { account_id: other }
                        if other == account_id
                )
        });
        if duplicate {
            return Err(CoreError::DuplicatePaymentCategory { account_id });
        }
    }
    Ok(())
}

/// All transaction rules. `old` is the pre-update value for updates, `None`
/// for creations.
fn check_transaction(
    state: &BudgetState,
    txn: &Transaction,
    old: Option<&Transaction>,
) -> Result<(), CoreError> {
    let Some(on_budget) = state.is_on_budget(txn.account_id) else {
        return Err(not_found(EntityKind::Account, txn.account_id.0));
    };
    if let Some(payee_id) = txn.payee_id {
        if state.live_payee(payee_id).is_none() {
            return Err(not_found(EntityKind::Payee, payee_id.0));
        }
    }
    if let Some(category_id) = txn.category_id {
        let Some(category) = state.live_category(category_id) else {
            return Err(not_found(EntityKind::Category, category_id.0));
        };
        // Card credits raise the card balance, not cash; routing them to RTA
        // would break the conservation law (engine::rta docs).
        let on_card = matches!(
            state.accounts.get(&txn.account_id),
            Some(account) if account.kind == crate::entities::AccountKind::CreditCard
        );
        if on_card && matches!(category.kind, crate::entities::CategoryKind::Inflow) {
            return Err(CoreError::CardInflowForbidden {
                transaction_id: txn.id,
            });
        }
    }
    if txn.parent_id.is_some() && txn.transfer_pair_id.is_some() {
        return Err(CoreError::SplitTransferCombination {
            transaction_id: txn.id,
        });
    }
    if !on_budget && txn.category_id.is_some() {
        return Err(CoreError::OffBudgetCategoryForbidden {
            transaction_id: txn.id,
        });
    }

    check_split_rules(state, txn, old)?;

    if let Some(pair_id) = txn.transfer_pair_id {
        if let Some(pair) = state.live_transaction(pair_id) {
            check_transfer_pair(state, txn, pair, old.is_some())?;
        }
    }
    Ok(())
}

fn check_split_rules(
    state: &BudgetState,
    txn: &Transaction,
    old: Option<&Transaction>,
) -> Result<(), CoreError> {
    // As a leg (parent_id set):
    if let Some(parent_id) = txn.parent_id {
        match state.transactions.get(&parent_id) {
            Some(record) if record.deleted => {
                return Err(not_found(EntityKind::Transaction, parent_id.0));
            }
            Some(record) => {
                let parent = &record.transaction;
                if parent.parent_id.is_some() {
                    return Err(CoreError::NestedSplit {
                        transaction_id: txn.id,
                    });
                }
                // Family sum with this leg's new value in place.
                let others = Money::checked_sum(
                    state
                        .live_legs(parent_id)
                        .filter(|leg| leg.id != txn.id)
                        .map(|leg| leg.amount),
                )?;
                if others.checked_add(txn.amount)? != parent.amount {
                    return Err(CoreError::SplitSumMismatch { parent_id });
                }
            }
            None => {} // bottom-up: parent arrives later and validates the sum
        }
        if txn.category_id.is_none() {
            return Err(CoreError::SplitLegRequiresCategory {
                transaction_id: txn.id,
            });
        }
    }

    // As a (potential) parent: any live legs already point at this id?
    let legs_sum = Money::checked_sum(
        state
            .live_legs(txn.id)
            .filter(|leg| old.is_none() || leg.id != txn.id)
            .map(|leg| leg.amount),
    )?;
    let has_legs = state.live_legs(txn.id).next().is_some();
    if has_legs {
        if txn.parent_id.is_some() {
            return Err(CoreError::NestedSplit {
                transaction_id: txn.id,
            });
        }
        if txn.category_id.is_some() {
            return Err(CoreError::SplitParentHasCategory {
                transaction_id: txn.id,
            });
        }
        if txn.transfer_pair_id.is_some() {
            return Err(CoreError::SplitTransferCombination {
                transaction_id: txn.id,
            });
        }
        if legs_sum != txn.amount {
            return Err(CoreError::SplitSumMismatch { parent_id: txn.id });
        }
    }
    Ok(())
}

/// Rules for a leg whose pair is live. `is_update` relaxes the exact-mirror
/// requirement because the plan mirrors the pair right after.
fn check_transfer_pair(
    state: &BudgetState,
    txn: &Transaction,
    pair: &Transaction,
    is_update: bool,
) -> Result<(), CoreError> {
    if pair.transfer_pair_id != Some(txn.id) {
        return Err(CoreError::TransferPairMismatch {
            transaction_id: txn.id,
        });
    }
    if pair.account_id == txn.account_id {
        return Err(CoreError::TransferSameAccount {
            transaction_id: txn.id,
        });
    }
    if !is_update && (txn.amount != pair.amount.checked_neg()? || txn.date != pair.date) {
        return Err(CoreError::TransferPairMismatch {
            transaction_id: txn.id,
        });
    }
    // Category placement matrix. Both accounts exist (pair was validated on
    // application; txn's account checked by the caller).
    let txn_on = state.is_on_budget(txn.account_id).unwrap_or(false);
    let pair_on = state.is_on_budget(pair.account_id).unwrap_or(false);
    match (txn_on, pair_on) {
        (true, true) => {
            if txn.category_id.is_some() {
                return Err(CoreError::TransferCategoryForbidden {
                    transaction_id: txn.id,
                });
            }
            if pair.category_id.is_some() {
                return Err(CoreError::TransferCategoryForbidden {
                    transaction_id: pair.id,
                });
            }
        }
        (true, false) => {
            if txn.category_id.is_none() {
                return Err(CoreError::TransferCategoryRequired {
                    transaction_id: txn.id,
                });
            }
        }
        (false, true) => {
            if pair.category_id.is_none() {
                return Err(CoreError::TransferCategoryRequired {
                    transaction_id: pair.id,
                });
            }
        }
        // Off ↔ off: both legs categoryless via the off-budget rule.
        (false, false) => {}
    }
    Ok(())
}
