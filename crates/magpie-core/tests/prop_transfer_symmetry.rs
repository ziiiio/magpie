//! AC for ROADMAP task 1.2: transfer legs stay symmetric under a property
//! test.
//!
//! A pair of on-budget transfer legs is subjected to a random sequence of
//! `TransactionUpdated` events targeting either leg with arbitrary amounts,
//! dates, memos, and (illegal) category attempts. After every event —
//! accepted or rejected — the invariant holds:
//! `amount_a == -amount_b`, `date_a == date_b`, and neither leg has a
//! category.

use chrono::NaiveDate;
use magpie_core::event::EventKind;
use magpie_core::money::Money;
use magpie_core::test_support::{transfer_pair, two_on_budget_accounts, ACC_A, ACC_B};
use magpie_core::CoreError;
use proptest::prelude::*;

#[derive(Debug, Clone)]
struct UpdateOp {
    target_a: bool,
    amount: i64,
    day: u32,
    memo: String,
    try_category: bool,
}

fn arb_op() -> impl Strategy<Value = UpdateOp> {
    (
        any::<bool>(),
        // Includes i64::MIN so the checked_neg rejection path is exercised.
        prop_oneof![any::<i64>(), Just(i64::MIN), Just(0), -100_000i64..100_000],
        1u32..=28,
        "[a-z ]{0,12}",
        prop::bool::weighted(0.2),
    )
        .prop_map(|(target_a, amount, day, memo, try_category)| UpdateOp {
            target_a,
            amount,
            day,
            memo,
            try_category,
        })
}

proptest! {
    #[test]
    fn prop_transfer_legs_stay_symmetric(ops in prop::collection::vec(arb_op(), 1..40)) {
        let mut state = two_on_budget_accounts();
        // A dummy category to attempt illegal categorization with.
        let (group, eating, _) = magpie_core::test_support::two_categories();
        state.apply_kind(&EventKind::CategoryGroupCreated { group }).unwrap();
        state
            .apply_kind(&EventKind::CategoryCreated { category: eating.clone() })
            .unwrap();

        let (leg_a, leg_b) = transfer_pair(ACC_A, ACC_B, -2000);
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: leg_a.clone() })
            .unwrap();
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: leg_b.clone() })
            .unwrap();

        for op in ops {
            let target = if op.target_a { leg_a.id } else { leg_b.id };
            let mut updated = state.live_transaction(target).unwrap().clone();
            updated.amount = Money(op.amount);
            updated.date = NaiveDate::from_ymd_opt(2026, 7, op.day).unwrap();
            updated.memo = op.memo.clone();
            if op.try_category {
                updated.category_id = Some(eating.id);
            }
            let result = state.apply_kind(&EventKind::TransactionUpdated {
                transaction: updated,
            });

            match result {
                Ok(_) => {
                    prop_assert!(!op.try_category, "on↔on transfer must reject categories");
                    prop_assert_ne!(op.amount, i64::MIN, "i64::MIN cannot mirror");
                }
                Err(CoreError::TransferCategoryForbidden { .. }) => {
                    prop_assert!(op.try_category);
                }
                Err(CoreError::MoneyOverflow) => {
                    prop_assert_eq!(op.amount, i64::MIN);
                }
                Err(other) => return Err(TestCaseError::fail(format!("unexpected: {other}"))),
            }

            // The invariant holds whether the event was accepted or rejected.
            let a = state.live_transaction(leg_a.id).unwrap();
            let b = state.live_transaction(leg_b.id).unwrap();
            prop_assert_eq!(a.amount, b.amount.checked_neg().unwrap());
            prop_assert_eq!(a.date, b.date);
            prop_assert!(a.category_id.is_none() && b.category_id.is_none());
            prop_assert_eq!(&a.memo, &b.memo);
        }
    }
}
