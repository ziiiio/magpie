//! Phase 1 exit criterion (CLAUDE.md hard rule 6): replay determinism.
//!
//! Two guarantees on random valid event sequences (creates, updates, deletes,
//! transfers, category deletion — tombstones and mirroring included):
//!
//! 1. Folding the same events into a fresh `BudgetState` twice produces
//!    identical states (no hidden nondeterminism).
//! 2. The `Changes` emitted along the way, projected into shadow entity maps,
//!    reproduce exactly the maps of the folded state — the core-side basis of
//!    the storage invariant `incremental_apply(events) == rebuild(events)`
//!    that task 2.2 asserts against SQLite.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use magpie_core::event::EventKind;
use magpie_core::money::Money;
use magpie_core::month::Month;
use magpie_core::state::{AllocationKey, BudgetState, Change};
use magpie_core::test_support::{
    categorized_txn, on_budget_account, transfer_pair, two_categories, ACC_A, ACC_B,
};
use magpie_core::CoreError;
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Op {
    Spend { cat_a: bool, amount: i64, day: u32 },
    Transfer { amount: i64, day: u32 },
    Allocate { cat_a: bool, amount: i64 },
    UpdateAmount { ix: usize, amount: i64, day: u32 },
    Delete { ix: usize },
    DeleteCategoryB,
}

fn arb_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => (any::<bool>(), -100_000i64..100_000, 1u32..=28)
            .prop_map(|(cat_a, amount, day)| Op::Spend { cat_a, amount, day }),
        2 => (-50_000i64..50_000, 1u32..=28).prop_map(|(amount, day)| Op::Transfer { amount, day }),
        2 => (any::<bool>(), 0i64..200_000).prop_map(|(cat_a, amount)| Op::Allocate { cat_a, amount }),
        2 => (0usize..64, -100_000i64..100_000, 1u32..=28)
            .prop_map(|(ix, amount, day)| Op::UpdateAmount { ix, amount, day }),
        2 => (0usize..64).prop_map(|ix| Op::Delete { ix }),
        1 => Just(Op::DeleteCategoryB),
    ]
}

/// Build the concrete event list by applying ops against a scratch state
/// (index-based ops resolve against transactions created so far).
fn events_for(ops: &[Op]) -> Vec<EventKind> {
    let mut scratch = BudgetState::new();
    let mut events = Vec::new();
    let push = |scratch: &mut BudgetState, events: &mut Vec<EventKind>, kind: EventKind| {
        match scratch.apply_kind(&kind) {
            Ok(_) => events.push(kind),
            Err(CoreError::NotFound { .. }) => {} // op raced a tombstone; skip
            Err(other) => panic!("generator produced invalid event: {other}"),
        }
    };

    for account in [
        on_budget_account(ACC_A, "Checking"),
        on_budget_account(ACC_B, "Savings"),
    ] {
        push(
            &mut scratch,
            &mut events,
            EventKind::AccountCreated { account },
        );
    }
    let (group, cat_a, cat_b) = two_categories();
    push(
        &mut scratch,
        &mut events,
        EventKind::CategoryGroupCreated { group },
    );
    for category in [cat_a.clone(), cat_b.clone()] {
        push(
            &mut scratch,
            &mut events,
            EventKind::CategoryCreated { category },
        );
    }

    let mut txn_ids = Vec::new();
    for op in ops {
        match op {
            Op::Spend {
                cat_a: a,
                amount,
                day,
            } => {
                let cat = if *a { cat_a.id } else { cat_b.id };
                if scratch.live_category(cat).is_none() {
                    continue;
                }
                let mut txn = categorized_txn(ACC_A, *amount, cat);
                txn.date = NaiveDate::from_ymd_opt(2026, 7, *day).unwrap();
                txn_ids.push(txn.id);
                push(
                    &mut scratch,
                    &mut events,
                    EventKind::TransactionCreated { transaction: txn },
                );
            }
            Op::Transfer { amount, day } => {
                let (mut leg_a, mut leg_b) = transfer_pair(ACC_A, ACC_B, *amount);
                leg_a.date = NaiveDate::from_ymd_opt(2026, 7, *day).unwrap();
                leg_b.date = leg_a.date;
                txn_ids.push(leg_a.id);
                txn_ids.push(leg_b.id);
                push(
                    &mut scratch,
                    &mut events,
                    EventKind::TransactionCreated { transaction: leg_a },
                );
                push(
                    &mut scratch,
                    &mut events,
                    EventKind::TransactionCreated { transaction: leg_b },
                );
            }
            Op::Allocate { cat_a: a, amount } => {
                let cat = if *a { cat_a.id } else { cat_b.id };
                if scratch.live_category(cat).is_none() {
                    continue;
                }
                push(
                    &mut scratch,
                    &mut events,
                    EventKind::AllocationSet {
                        category_id: cat,
                        month: Month::new(2026, 7).unwrap(),
                        assigned: Money(*amount),
                    },
                );
            }
            Op::UpdateAmount { ix, amount, day } => {
                if txn_ids.is_empty() {
                    continue;
                }
                let id = txn_ids[ix % txn_ids.len()];
                let Some(txn) = scratch.live_transaction(id) else {
                    continue;
                };
                let mut updated = txn.clone();
                updated.amount = Money(*amount);
                updated.date = NaiveDate::from_ymd_opt(2026, 7, *day).unwrap();
                push(
                    &mut scratch,
                    &mut events,
                    EventKind::TransactionUpdated {
                        transaction: updated,
                    },
                );
            }
            Op::Delete { ix } => {
                if txn_ids.is_empty() {
                    continue;
                }
                let id = txn_ids[ix % txn_ids.len()];
                if scratch.live_transaction(id).is_none() {
                    continue;
                }
                push(
                    &mut scratch,
                    &mut events,
                    EventKind::TransactionDeleted { transaction_id: id },
                );
            }
            Op::DeleteCategoryB => {
                if scratch.live_category(cat_b.id).is_none()
                    || scratch.live_category(cat_a.id).is_none()
                {
                    continue;
                }
                push(
                    &mut scratch,
                    &mut events,
                    EventKind::CategoryDeleted {
                        category_id: cat_b.id,
                        reassign_to: Some(cat_a.id),
                    },
                );
            }
        }
    }
    events
}

/// Project a stream of `Changes` into shadow maps mirroring `BudgetState`.
#[derive(Default, PartialEq, Debug)]
struct Shadow {
    accounts: BTreeMap<magpie_core::AccountId, magpie_core::Account>,
    payees: BTreeMap<magpie_core::PayeeId, magpie_core::state::PayeeRecord>,
    groups: BTreeMap<magpie_core::CategoryGroupId, magpie_core::CategoryGroup>,
    categories: BTreeMap<magpie_core::CategoryId, magpie_core::state::CategoryRecord>,
    transactions: BTreeMap<magpie_core::TransactionId, magpie_core::state::TransactionRecord>,
    allocations: BTreeMap<AllocationKey, Money>,
    settings: Option<magpie_core::state::BudgetSettings>,
}

impl Shadow {
    fn apply(&mut self, change: &Change) {
        match change {
            Change::AccountUpserted(a) => {
                self.accounts.insert(a.id, a.clone());
            }
            Change::PayeeUpserted(r) => {
                self.payees.insert(r.payee.id, r.clone());
            }
            Change::CategoryGroupUpserted(g) => {
                self.groups.insert(g.id, g.clone());
            }
            Change::CategoryUpserted(r) => {
                self.categories.insert(r.category.id, r.clone());
            }
            Change::TransactionUpserted { record, .. } => {
                self.transactions
                    .insert(record.transaction.id, (**record).clone());
            }
            Change::AllocationSet {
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
            }
            Change::SettingsUpdated(s) => self.settings = Some(s.clone()),
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn prop_replay_determinism(ops in prop::collection::vec(arb_op(), 0..80)) {
        let events = events_for(&ops);

        // Fold once, collecting changes.
        let mut state1 = BudgetState::new();
        let mut shadow = Shadow::default();
        for kind in &events {
            let changes = state1.apply_kind(kind).expect("valid by construction");
            for change in &changes.0 {
                shadow.apply(change);
            }
        }

        // Fold again: identical result.
        let mut state2 = BudgetState::new();
        for kind in &events {
            state2.apply_kind(kind).expect("valid by construction");
        }
        prop_assert_eq!(&state1, &state2);

        // Incremental projection == full state.
        prop_assert_eq!(&shadow.accounts, &state1.accounts);
        prop_assert_eq!(&shadow.payees, &state1.payees);
        prop_assert_eq!(&shadow.groups, &state1.category_groups);
        prop_assert_eq!(&shadow.categories, &state1.categories);
        prop_assert_eq!(&shadow.transactions, &state1.transactions);
        prop_assert_eq!(&shadow.allocations, &state1.allocations);
        prop_assert_eq!(&shadow.settings, &state1.settings);
    }
}
