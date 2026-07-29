//! AC for ROADMAP task 2.2: incremental projection == drop-and-replay
//! rebuild, on randomized event streams, against real SQLite.
//!
//! Budget A applies every event's `Changes` incrementally; budget B is
//! rebuilt once from the final state. Their full read-model dumps (all eight
//! tables, ordered) must be identical.

use chrono::NaiveDate;
use magpie_core::event::EventKind;
use magpie_core::ids::BudgetId;
use magpie_core::money::Money;
use magpie_core::month::Month;
use magpie_core::state::BudgetState;
use magpie_core::test_support::{
    card_account, categorized_txn, on_budget_account, payment_category, transfer_pair,
    two_categories, ACC_A, ACC_B, CARD,
};
use magpie_core::CoreError;
use magpie_store::{SqliteEventLog, SqliteReadModels};
use proptest::prelude::*;
use uuid::Uuid;

#[derive(Debug, Clone)]
enum Op {
    Spend {
        cat_a: bool,
        on_card: bool,
        amount: i64,
        month_ix: u8,
        day: u32,
    },
    Transfer {
        amount: i64,
        month_ix: u8,
        day: u32,
    },
    Allocate {
        cat_a: bool,
        amount: i64,
        month_ix: u8,
    },
    UpdateAmount {
        ix: usize,
        amount: i64,
        month_ix: u8,
        day: u32,
    },
    Delete {
        ix: usize,
    },
    DeleteCategoryB,
}

fn arb_op() -> impl Strategy<Value = Op> {
    let month_ix = 0u8..3;
    let day = 1u32..=28;
    prop_oneof![
        4 => (any::<bool>(), any::<bool>(), -100_000i64..100_000, month_ix.clone(), day.clone())
            .prop_map(|(cat_a, on_card, amount, month_ix, day)| Op::Spend {
                cat_a, on_card, amount, month_ix, day
            }),
        2 => (-50_000i64..50_000, month_ix.clone(), day.clone())
            .prop_map(|(amount, month_ix, day)| Op::Transfer { amount, month_ix, day }),
        2 => (any::<bool>(), 0i64..200_000, month_ix.clone())
            .prop_map(|(cat_a, amount, month_ix)| Op::Allocate { cat_a, amount, month_ix }),
        2 => (0usize..64, -100_000i64..100_000, month_ix, day)
            .prop_map(|(ix, amount, month_ix, day)| Op::UpdateAmount { ix, amount, month_ix, day }),
        2 => (0usize..64).prop_map(|ix| Op::Delete { ix }),
        1 => Just(Op::DeleteCategoryB),
    ]
}

fn date_of(month_ix: u8, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, u32::from(4 + month_ix), day).expect("valid date")
}

/// Resolve ops into a concrete valid event list (validated on a scratch
/// state; ops that raced a tombstone are skipped).
fn events_for(ops: &[Op]) -> Vec<EventKind> {
    let mut scratch = BudgetState::new();
    let mut events = Vec::new();
    let push =
        |scratch: &mut BudgetState, events: &mut Vec<EventKind>, kind: EventKind| match scratch
            .apply_kind(&kind)
        {
            Ok(_) => events.push(kind),
            Err(CoreError::NotFound { .. }) => {}
            Err(other) => panic!("generator produced invalid event: {other}"),
        };

    for account in [
        on_budget_account(ACC_A, "Checking"),
        on_budget_account(ACC_B, "Savings"),
        card_account(CARD, "Visa"),
    ] {
        push(
            &mut scratch,
            &mut events,
            EventKind::AccountCreated { account },
        );
    }
    let (group, cat_a, cat_b) = two_categories();
    let cc_payment = payment_category(group.id, CARD);
    push(
        &mut scratch,
        &mut events,
        EventKind::CategoryGroupCreated { group },
    );
    for category in [cat_a.clone(), cat_b.clone(), cc_payment] {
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
                on_card,
                amount,
                month_ix,
                day,
            } => {
                let cat = if *a { cat_a.id } else { cat_b.id };
                if scratch.live_category(cat).is_none() {
                    continue;
                }
                let account = if *on_card { CARD } else { ACC_A };
                let mut txn = categorized_txn(account, *amount, cat);
                txn.date = date_of(*month_ix, *day);
                txn_ids.push(txn.id);
                push(
                    &mut scratch,
                    &mut events,
                    EventKind::TransactionCreated { transaction: txn },
                );
            }
            Op::Transfer {
                amount,
                month_ix,
                day,
            } => {
                let (mut leg_a, mut leg_b) = transfer_pair(ACC_A, ACC_B, *amount);
                leg_a.date = date_of(*month_ix, *day);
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
            Op::Allocate {
                cat_a: a,
                amount,
                month_ix,
            } => {
                let cat = if *a { cat_a.id } else { cat_b.id };
                if scratch.live_category(cat).is_none() {
                    continue;
                }
                push(
                    &mut scratch,
                    &mut events,
                    EventKind::AllocationSet {
                        category_id: cat,
                        month: Month::new(2026, 4 + month_ix).unwrap(),
                        assigned: Money(*amount),
                    },
                );
            }
            Op::UpdateAmount {
                ix,
                amount,
                month_ix,
                day,
            } => {
                if txn_ids.is_empty() {
                    continue;
                }
                let id = txn_ids[ix % txn_ids.len()];
                let Some(txn) = scratch.live_transaction(id) else {
                    continue;
                };
                let mut updated = txn.clone();
                updated.amount = Money(*amount);
                updated.date = date_of(*month_ix, *day);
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

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn prop_incremental_equals_rebuild(ops in prop::collection::vec(arb_op(), 0..40)) {
        let events = events_for(&ops);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let log = SqliteEventLog::in_memory().await.unwrap();
            let models = SqliteReadModels::new(log.pool().clone());
            let incremental = BudgetId(Uuid::from_u128(0xAAAA));
            let rebuilt = BudgetId(Uuid::from_u128(0xBBBB));

            // Path 1: incremental — project every event's Changes as it lands.
            let mut state = BudgetState::new();
            for kind in &events {
                let changes = state.apply_kind(kind).expect("valid by construction");
                models
                    .apply_changes(incremental, &state, &changes)
                    .await
                    .unwrap();
            }

            // Path 2: rebuild — fold everything, then drop-and-replay once.
            let mut state2 = BudgetState::new();
            for kind in &events {
                state2.apply_kind(kind).expect("valid by construction");
            }
            models.rebuild(rebuilt, &state2).await.unwrap();

            let dump_incremental = models.dump(incremental).await.unwrap();
            let dump_rebuilt = models.dump(rebuilt).await.unwrap();
            assert_eq!(
                dump_incremental, dump_rebuilt,
                "incremental projection diverged from rebuild"
            );
        });
        prop_assert!(true);
    }
}
