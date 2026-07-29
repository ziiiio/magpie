//! `BudgetState`: current entity state derived by folding events, plus the
//! `Changes` each application emits for incremental read-model projection.
//!
//! `apply` never panics on invalid input: every event is validated against the
//! prior state (see `validate`) and all fallible arithmetic happens before any
//! mutation, so an `Err` leaves the state untouched.
//!
//! Tombstones: nothing is removed from the maps. Deleted transactions,
//! categories, and merged payees stay present with `deleted = true` so read
//! models can project the tombstone and replay stays deterministic.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::entities::{Account, Category, CategoryGroup, Payee, Transaction};
use crate::error::CoreError;
use crate::event::{Event, EventKind};
use crate::ids::{AccountId, CategoryGroupId, CategoryId, PayeeId, TransactionId};
use crate::money::Money;
use crate::month::Month;
use crate::validate;

/// A payee plus its tombstone flag (set by `PayeeMerged`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayeeRecord {
    /// The payee value.
    pub payee: Payee,
    /// Tombstoned by a merge; transactions have been re-pointed.
    pub deleted: bool,
}

/// A category plus its tombstone flag (set by `CategoryDeleted`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryRecord {
    /// The category value.
    pub category: Category,
    /// Tombstoned by `CategoryDeleted`.
    pub deleted: bool,
}

/// A transaction plus its tombstone flag (set by `TransactionDeleted`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransactionRecord {
    /// The transaction value.
    pub transaction: Transaction,
    /// Tombstoned by `TransactionDeleted` (directly or by cascade).
    pub deleted: bool,
}

/// Budget-level settings as of the latest `BudgetSettingsUpdated`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetSettings {
    /// Display name.
    pub name: String,
    /// ISO 4217 currency code.
    pub currency: String,
    /// First month the budget covers.
    pub first_month: Month,
}

/// Key for the allocations map: one absolute assignment per category × month.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AllocationKey {
    /// The category assigned to.
    pub category_id: CategoryId,
    /// The month assigned in.
    pub month: Month,
}

/// The full derived entity state of one budget.
///
/// All maps are `BTreeMap` so iteration order — and therefore replay and
/// projection — is deterministic (CLAUDE.md hard rule 6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetState {
    /// Accounts by id (closed accounts stay; `closed` flags them).
    pub accounts: BTreeMap<AccountId, Account>,
    /// Payees by id, with tombstones.
    pub payees: BTreeMap<PayeeId, PayeeRecord>,
    /// Category groups by id.
    pub category_groups: BTreeMap<CategoryGroupId, CategoryGroup>,
    /// Categories by id, with tombstones.
    pub categories: BTreeMap<CategoryId, CategoryRecord>,
    /// Transactions by id, with tombstones.
    pub transactions: BTreeMap<TransactionId, TransactionRecord>,
    /// Latest absolute assignment per (category, month). Serialized as an
    /// entry list: struct keys are not representable as JSON object keys,
    /// and snapshots (task 2.3) serialize the whole state to JSON.
    #[serde(with = "allocations_as_entries")]
    pub allocations: BTreeMap<AllocationKey, Money>,
    /// Budget settings, if a `BudgetSettingsUpdated` has been applied.
    pub settings: Option<BudgetSettings>,
}

mod allocations_as_entries {
    use super::{AllocationKey, BTreeMap, Money};
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(
        map: &BTreeMap<AllocationKey, Money>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(map.iter())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<AllocationKey, Money>, D::Error> {
        let entries = Vec::<(AllocationKey, Money)>::deserialize(deserializer)?;
        Ok(entries.into_iter().collect())
    }
}

/// What one event application changed, for incremental read-model projection.
/// Replaying `Changes` against read models must equal a full rebuild.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    /// An account was created or its full new value set.
    AccountUpserted(Account),
    /// A payee was created/updated/tombstoned.
    PayeeUpserted(PayeeRecord),
    /// A category group was created or updated.
    CategoryGroupUpserted(CategoryGroup),
    /// A category was created/updated/tombstoned.
    CategoryUpserted(CategoryRecord),
    /// A transaction was created/updated/tombstoned (incl. mirrored transfer
    /// legs, cascade deletions, and re-pointed transactions).
    TransactionUpserted {
        /// The full new row.
        record: Box<TransactionRecord>,
        /// The pre-event row when this upsert modified an existing one
        /// (updates, mirrors, tombstones, re-points); `None` for creations.
        /// Read-model projection uses it to find months/accounts/categories
        /// whose derived rows need recomputation.
        previous: Option<Box<TransactionRecord>>,
    },
    /// An absolute allocation was set.
    AllocationSet {
        /// The category assigned to.
        category_id: CategoryId,
        /// The month assigned in.
        month: Month,
        /// The new absolute amount.
        assigned: Money,
    },
    /// Budget settings changed.
    SettingsUpdated(BudgetSettings),
}

/// Ordered list of changes emitted by one `apply`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changes(pub Vec<Change>);

impl BudgetState {
    /// Fresh empty state.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The non-deleted transaction with this id, if any.
    #[must_use]
    pub fn live_transaction(&self, id: TransactionId) -> Option<&Transaction> {
        self.transactions
            .get(&id)
            .filter(|r| !r.deleted)
            .map(|r| &r.transaction)
    }

    /// The non-deleted category with this id, if any.
    #[must_use]
    pub fn live_category(&self, id: CategoryId) -> Option<&Category> {
        self.categories
            .get(&id)
            .filter(|r| !r.deleted)
            .map(|r| &r.category)
    }

    /// The non-deleted payee with this id, if any.
    #[must_use]
    pub fn live_payee(&self, id: PayeeId) -> Option<&Payee> {
        self.payees
            .get(&id)
            .filter(|r| !r.deleted)
            .map(|r| &r.payee)
    }

    /// All live split legs of the given parent, in id order.
    pub fn live_legs(&self, parent: TransactionId) -> impl Iterator<Item = &Transaction> {
        self.transactions.values().filter_map(move |r| {
            (!r.deleted && r.transaction.parent_id == Some(parent)).then_some(&r.transaction)
        })
    }

    /// Whether the account exists and is on-budget.
    #[must_use]
    pub fn is_on_budget(&self, id: AccountId) -> Option<bool> {
        self.accounts.get(&id).map(|a| a.on_budget)
    }

    /// Validate and apply one event, mutating `self` and returning the
    /// changes for read-model projection.
    ///
    /// # Errors
    /// A typed [`CoreError`] if the event is invalid against the current
    /// state; `self` is unchanged in that case.
    pub fn apply(&mut self, event: &Event) -> Result<Changes, CoreError> {
        self.apply_kind(&event.kind)
    }

    /// [`BudgetState::apply`] for a bare kind (storage replays `kind_json`).
    ///
    /// # Errors
    /// See [`BudgetState::apply`].
    pub fn apply_kind(&mut self, kind: &EventKind) -> Result<Changes, CoreError> {
        // Phase 1: every check and every fallible computation. No mutation.
        let plan = validate::plan(self, kind)?;
        // Phase 2: infallible mutation.
        Ok(self.commit(kind, plan))
    }

    /// Execute the pre-validated event. Must be infallible.
    fn commit(&mut self, kind: &EventKind, plan: validate::Plan) -> Changes {
        let mut out = Vec::new();
        match kind {
            EventKind::AccountCreated { account } | EventKind::AccountUpdated { account } => {
                self.accounts.insert(account.id, account.clone());
                out.push(Change::AccountUpserted(account.clone()));
            }
            EventKind::AccountClosed { account_id } => {
                // Presence validated; entry certain.
                if let Some(account) = self.accounts.get_mut(account_id) {
                    account.closed = true;
                    out.push(Change::AccountUpserted(account.clone()));
                }
            }
            EventKind::PayeeCreated { payee } | EventKind::PayeeUpdated { payee } => {
                let record = PayeeRecord {
                    payee: payee.clone(),
                    deleted: false,
                };
                self.payees.insert(payee.id, record.clone());
                out.push(Change::PayeeUpserted(record));
            }
            EventKind::PayeeMerged { payee_id, into } => {
                if let Some(record) = self.payees.get_mut(payee_id) {
                    record.deleted = true;
                    out.push(Change::PayeeUpserted(record.clone()));
                }
                for record in self.transactions.values_mut() {
                    if !record.deleted && record.transaction.payee_id == Some(*payee_id) {
                        let previous = Box::new(record.clone());
                        record.transaction.payee_id = Some(*into);
                        out.push(Change::TransactionUpserted {
                            record: Box::new(record.clone()),
                            previous: Some(previous),
                        });
                    }
                }
            }
            EventKind::CategoryGroupCreated { group }
            | EventKind::CategoryGroupUpdated { group } => {
                self.category_groups.insert(group.id, group.clone());
                out.push(Change::CategoryGroupUpserted(group.clone()));
            }
            EventKind::CategoryCreated { category } | EventKind::CategoryUpdated { category } => {
                let record = CategoryRecord {
                    category: category.clone(),
                    deleted: false,
                };
                self.categories.insert(category.id, record.clone());
                out.push(Change::CategoryUpserted(record));
            }
            EventKind::CategoryHidden { category_id } => {
                if let Some(record) = self.categories.get_mut(category_id) {
                    record.category.hidden = true;
                    out.push(Change::CategoryUpserted(record.clone()));
                }
            }
            EventKind::CategoryDeleted {
                category_id,
                reassign_to,
            } => {
                if let Some(record) = self.categories.get_mut(category_id) {
                    record.deleted = true;
                    out.push(Change::CategoryUpserted(record.clone()));
                }
                // Historical allocations stay in the map; the engine ignores
                // deleted categories when it computes month summaries (1.3+).
                for record in self.transactions.values_mut() {
                    if !record.deleted && record.transaction.category_id == Some(*category_id) {
                        let previous = Box::new(record.clone());
                        record.transaction.category_id = *reassign_to;
                        out.push(Change::TransactionUpserted {
                            record: Box::new(record.clone()),
                            previous: Some(previous),
                        });
                    }
                }
            }
            EventKind::TransactionCreated { transaction }
            | EventKind::TransactionUpdated { transaction } => {
                let record = TransactionRecord {
                    transaction: transaction.clone(),
                    deleted: false,
                };
                let previous = self.transactions.insert(transaction.id, record.clone());
                out.push(Change::TransactionUpserted {
                    record: Box::new(record),
                    previous: previous.map(Box::new),
                });
                // Mirror to the transfer pair, if the plan computed one.
                if let Some(mirror) = plan.mirror {
                    let record = TransactionRecord {
                        transaction: mirror,
                        deleted: false,
                    };
                    let previous = self
                        .transactions
                        .insert(record.transaction.id, record.clone());
                    out.push(Change::TransactionUpserted {
                        record: Box::new(record),
                        previous: previous.map(Box::new),
                    });
                }
            }
            EventKind::TransactionDeleted { transaction_id } => {
                // The plan lists the whole family to tombstone: the target,
                // its transfer pair, and (for split parents) all live legs.
                for id in &plan.tombstones {
                    if let Some(record) = self.transactions.get_mut(id) {
                        let previous = Box::new(record.clone());
                        record.deleted = true;
                        out.push(Change::TransactionUpserted {
                            record: Box::new(record.clone()),
                            previous: Some(previous),
                        });
                    }
                }
                debug_assert!(plan.tombstones.contains(transaction_id));
            }
            EventKind::AllocationSet {
                category_id,
                month,
                assigned,
            } => {
                self.allocations.insert(
                    AllocationKey {
                        category_id: *category_id,
                        month: *month,
                    },
                    *assigned,
                );
                out.push(Change::AllocationSet {
                    category_id: *category_id,
                    month: *month,
                    assigned: *assigned,
                });
            }
            EventKind::BudgetSettingsUpdated {
                name,
                currency,
                first_month,
            } => {
                let settings = BudgetSettings {
                    name: name.clone(),
                    currency: currency.clone(),
                    first_month: *first_month,
                };
                self.settings = Some(settings.clone());
                out.push(Change::SettingsUpdated(settings));
            }
        }
        Changes(out)
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use uuid::Uuid;

    use super::*;
    use crate::entities::{AccountKind, CategoryKind, ClearedStatus};
    use crate::test_support::*;

    #[test]
    fn test_tombstone_keeps_transaction_in_map() {
        let mut state = state_with_checking_account();
        let txn = plain_txn(ACC_A, -500, None);
        let id = txn.id;
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: txn })
            .unwrap();
        state
            .apply_kind(&EventKind::TransactionDeleted { transaction_id: id })
            .unwrap();
        let record = state.transactions.get(&id).expect("tombstone stays");
        assert!(record.deleted);
        assert!(state.live_transaction(id).is_none());
    }

    #[test]
    fn test_payee_merge_tombstones_and_repoints() {
        let mut state = state_with_checking_account();
        let kopi = payee("Kopitiam");
        let kopi2 = payee("Kopitiam SG");
        state
            .apply_kind(&EventKind::PayeeCreated {
                payee: kopi.clone(),
            })
            .unwrap();
        state
            .apply_kind(&EventKind::PayeeCreated {
                payee: kopi2.clone(),
            })
            .unwrap();
        let txn = plain_txn(ACC_A, -300, Some(kopi2.id));
        let txn_id = txn.id;
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: txn })
            .unwrap();
        let changes = state
            .apply_kind(&EventKind::PayeeMerged {
                payee_id: kopi2.id,
                into: kopi.id,
            })
            .unwrap();
        assert!(state.payees[&kopi2.id].deleted);
        assert_eq!(
            state.live_transaction(txn_id).unwrap().payee_id,
            Some(kopi.id)
        );
        assert_eq!(changes.0.len(), 2, "payee tombstone + repointed txn");
    }

    #[test]
    fn test_category_delete_reassigns_transactions() {
        let mut state = state_with_checking_account();
        let (group, eating, groceries) = two_categories();
        for kind in [
            EventKind::CategoryGroupCreated {
                group: group.clone(),
            },
            EventKind::CategoryCreated {
                category: eating.clone(),
            },
            EventKind::CategoryCreated {
                category: groceries.clone(),
            },
        ] {
            state.apply_kind(&kind).unwrap();
        }
        let txn = categorized_txn(ACC_A, -700, eating.id);
        let txn_id = txn.id;
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: txn })
            .unwrap();
        state
            .apply_kind(&EventKind::CategoryDeleted {
                category_id: eating.id,
                reassign_to: Some(groceries.id),
            })
            .unwrap();
        assert!(state.categories[&eating.id].deleted);
        assert_eq!(
            state.live_transaction(txn_id).unwrap().category_id,
            Some(groceries.id)
        );
    }

    #[test]
    fn test_error_leaves_state_unchanged() {
        let mut state = state_with_checking_account();
        let before = state.clone();
        let mut txn = plain_txn(ACC_A, -500, None);
        txn.account_id = AccountId(Uuid::from_u128(0xdead)); // unknown account
        let err = state
            .apply_kind(&EventKind::TransactionCreated { transaction: txn })
            .unwrap_err();
        assert!(matches!(err, CoreError::NotFound { .. }));
        assert_eq!(state, before);
    }

    #[test]
    fn test_split_family_bottom_up_and_cascade_delete() {
        let mut state = state_with_checking_account();
        let (group, eating, groceries) = two_categories();
        for kind in [
            EventKind::CategoryGroupCreated { group },
            EventKind::CategoryCreated {
                category: eating.clone(),
            },
            EventKind::CategoryCreated {
                category: groceries.clone(),
            },
        ] {
            state.apply_kind(&kind).unwrap();
        }
        let parent_id = TransactionId(Uuid::from_u128(0x5001));
        let mut leg1 = categorized_txn(ACC_A, -300, eating.id);
        leg1.parent_id = Some(parent_id);
        let mut leg2 = categorized_txn(ACC_A, -900, groceries.id);
        leg2.parent_id = Some(parent_id);
        let mut parent = plain_txn(ACC_A, -1200, None);
        parent.id = parent_id;
        state
            .apply_kind(&EventKind::TransactionCreated {
                transaction: leg1.clone(),
            })
            .unwrap();
        state
            .apply_kind(&EventKind::TransactionCreated {
                transaction: leg2.clone(),
            })
            .unwrap();
        state
            .apply_kind(&EventKind::TransactionCreated {
                transaction: parent,
            })
            .unwrap();
        // Deleting the parent cascades to both legs.
        state
            .apply_kind(&EventKind::TransactionDeleted {
                transaction_id: parent_id,
            })
            .unwrap();
        assert!(state.live_transaction(parent_id).is_none());
        assert!(state.live_transaction(leg1.id).is_none());
        assert!(state.live_transaction(leg2.id).is_none());
    }

    #[test]
    fn test_split_parent_amount_must_match_legs() {
        let mut state = state_with_checking_account();
        let (group, eating, _) = two_categories();
        state
            .apply_kind(&EventKind::CategoryGroupCreated { group })
            .unwrap();
        state
            .apply_kind(&EventKind::CategoryCreated {
                category: eating.clone(),
            })
            .unwrap();
        let parent_id = TransactionId(Uuid::from_u128(0x5002));
        let mut leg = categorized_txn(ACC_A, -300, eating.id);
        leg.parent_id = Some(parent_id);
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: leg })
            .unwrap();
        let mut parent = plain_txn(ACC_A, -999, None);
        parent.id = parent_id;
        let err = state
            .apply_kind(&EventKind::TransactionCreated {
                transaction: parent,
            })
            .unwrap_err();
        assert_eq!(err, CoreError::SplitSumMismatch { parent_id });
    }

    #[test]
    fn test_tracking_account_must_be_off_budget() {
        let mut state = BudgetState::new();
        let account = Account {
            id: AccountId(Uuid::from_u128(0xA)),
            name: "Brokerage".into(),
            kind: AccountKind::Tracking,
            on_budget: true,
            closed: false,
        };
        let err = state
            .apply_kind(&EventKind::AccountCreated { account })
            .unwrap_err();
        assert!(matches!(
            err,
            CoreError::TrackingAccountMustBeOffBudget { .. }
        ));
    }

    #[test]
    fn test_on_budget_transfer_rejects_category() {
        let mut state = two_on_budget_accounts();
        let (group, eating, _) = two_categories();
        state
            .apply_kind(&EventKind::CategoryGroupCreated { group })
            .unwrap();
        state
            .apply_kind(&EventKind::CategoryCreated {
                category: eating.clone(),
            })
            .unwrap();
        let (leg_a, mut leg_b) = transfer_pair(ACC_A, ACC_B, -2000);
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: leg_a })
            .unwrap();
        leg_b.category_id = Some(eating.id);
        let err = state
            .apply_kind(&EventKind::TransactionCreated { transaction: leg_b })
            .unwrap_err();
        assert!(matches!(err, CoreError::TransferCategoryForbidden { .. }));
    }

    #[test]
    fn test_transfer_update_mirrors_pair() {
        let mut state = two_on_budget_accounts();
        let (leg_a, leg_b) = transfer_pair(ACC_A, ACC_B, -2000);
        state
            .apply_kind(&EventKind::TransactionCreated {
                transaction: leg_a.clone(),
            })
            .unwrap();
        state
            .apply_kind(&EventKind::TransactionCreated {
                transaction: leg_b.clone(),
            })
            .unwrap();
        let mut updated = leg_a.clone();
        updated.amount = Money(-3500);
        updated.date = NaiveDate::from_ymd_opt(2026, 7, 20).unwrap();
        updated.memo = "rent share".into();
        let changes = state
            .apply_kind(&EventKind::TransactionUpdated {
                transaction: updated,
            })
            .unwrap();
        assert_eq!(changes.0.len(), 2, "both legs upserted");
        let mirrored = state.live_transaction(leg_b.id).unwrap();
        assert_eq!(mirrored.amount, Money(3500));
        assert_eq!(mirrored.date, NaiveDate::from_ymd_opt(2026, 7, 20).unwrap());
        assert_eq!(mirrored.memo, "rent share");
        // The mirrored leg keeps its own account and cleared status.
        assert_eq!(mirrored.account_id, ACC_B);
        assert_eq!(mirrored.cleared, ClearedStatus::Uncleared);
    }

    #[test]
    fn test_transfer_delete_tombstones_both_legs() {
        let mut state = two_on_budget_accounts();
        let (leg_a, leg_b) = transfer_pair(ACC_A, ACC_B, -2000);
        state
            .apply_kind(&EventKind::TransactionCreated {
                transaction: leg_a.clone(),
            })
            .unwrap();
        state
            .apply_kind(&EventKind::TransactionCreated {
                transaction: leg_b.clone(),
            })
            .unwrap();
        state
            .apply_kind(&EventKind::TransactionDeleted {
                transaction_id: leg_a.id,
            })
            .unwrap();
        assert!(state.live_transaction(leg_a.id).is_none());
        assert!(state.live_transaction(leg_b.id).is_none());
    }

    #[test]
    fn test_mixed_transfer_requires_category_on_budget_leg() {
        let mut state = on_budget_plus_tracking();
        let (leg_a, leg_b) = transfer_pair(ACC_A, TRACKING, -2000);
        // On-budget leg has no category -> rejected when the pair completes.
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: leg_a })
            .unwrap();
        let err = state
            .apply_kind(&EventKind::TransactionCreated { transaction: leg_b })
            .unwrap_err();
        assert!(matches!(err, CoreError::TransferCategoryRequired { .. }));
    }

    #[test]
    fn test_off_budget_transaction_rejects_category() {
        let mut state = on_budget_plus_tracking();
        let (group, eating, _) = two_categories();
        state
            .apply_kind(&EventKind::CategoryGroupCreated { group })
            .unwrap();
        state
            .apply_kind(&EventKind::CategoryCreated {
                category: eating.clone(),
            })
            .unwrap();
        let txn = categorized_txn(TRACKING, -700, eating.id);
        let err = state
            .apply_kind(&EventKind::TransactionCreated { transaction: txn })
            .unwrap_err();
        assert!(matches!(err, CoreError::OffBudgetCategoryForbidden { .. }));
    }

    #[test]
    fn test_structural_fields_are_immutable_on_update() {
        let mut state = two_on_budget_accounts();
        let (leg_a, leg_b) = transfer_pair(ACC_A, ACC_B, -2000);
        state
            .apply_kind(&EventKind::TransactionCreated {
                transaction: leg_a.clone(),
            })
            .unwrap();
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: leg_b })
            .unwrap();
        let mut updated = leg_a;
        updated.transfer_pair_id = None;
        let err = state
            .apply_kind(&EventKind::TransactionUpdated {
                transaction: updated,
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::StructuralFieldImmutable { .. }));
    }

    #[test]
    fn test_category_kind_credit_card_payment_shape() {
        // Regression guard: CreditCardPayment keeps its account_id payload
        // (the pairing lifecycle itself is task 1.5).
        let kind = CategoryKind::CreditCardPayment { account_id: ACC_A };
        assert!(matches!(
            kind,
            CategoryKind::CreditCardPayment { account_id } if account_id == ACC_A
        ));
    }
}
