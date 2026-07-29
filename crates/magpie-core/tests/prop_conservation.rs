//! AC for ROADMAP task 1.4: the conservation law on random event streams.
//!
//! `sum(available(c, m)) + rta(m) == cash in on-budget accounts at end of m`
//! for every month in the stream's range, on fully categorized streams (every
//! on-budget transaction is Inflow-categorized, envelope-categorized, or an
//! on↔on transfer — uncategorized "inbox" transactions sit outside budget
//! math by design).
//!
//! If this test fails, the engine is wrong — never adjust the test
//! (CLAUDE.md testing policy).

use chrono::NaiveDate;
use magpie_core::engine;
use magpie_core::entities::CategoryKind;
use magpie_core::event::EventKind;
use magpie_core::money::Money;
use magpie_core::month::Month;
use magpie_core::state::BudgetState;
use magpie_core::test_support::{
    card_account, categorized_txn, on_budget_account, payment_category, plain_txn,
    tracking_account, transfer_pair, two_categories, ACC_A, ACC_B, CARD, TRACKING,
};
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Op {
    /// Income into ACC_A categorized to Inflow.
    Income { amount: i64, month_ix: u8, day: u32 },
    /// Categorized spend from an on-budget account.
    Spend {
        from_a: bool,
        category_ix: u8,
        amount: i64,
        month_ix: u8,
        day: u32,
    },
    /// Absolute allocation.
    Allocate {
        category_ix: u8,
        amount: i64,
        month_ix: u8,
    },
    /// On↔on transfer (no category, must be conservation-neutral).
    TransferOnOn { amount: i64, month_ix: u8, day: u32 },
    /// On→tracking transfer, categorized on the on-budget leg (outflow).
    TransferOut {
        category_ix: u8,
        amount: i64,
        month_ix: u8,
        day: u32,
    },
    /// Categorized spend on the credit card (may overspend the envelope).
    CardSpend {
        category_ix: u8,
        amount: i64,
        month_ix: u8,
        day: u32,
    },
    /// Card payment: on↔on transfer checking → card, no category.
    CardPayment { amount: i64, month_ix: u8, day: u32 },
}

const BASE_YEAR: u16 = 2026;

fn month_of(ix: u8) -> Month {
    Month::new(BASE_YEAR, 3 + ix).expect("month in range") // Mar..Jun
}

fn date_of(ix: u8, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(i32::from(BASE_YEAR), u32::from(3 + ix), day).expect("valid date")
}

fn arb_op() -> impl Strategy<Value = Op> {
    let month_ix = 0u8..3;
    let day = 1u32..=28;
    prop_oneof![
        (1i64..500_000, month_ix.clone(), day.clone()).prop_map(|(amount, month_ix, day)| {
            Op::Income {
                amount,
                month_ix,
                day,
            }
        }),
        (
            any::<bool>(),
            0u8..2,
            -200_000i64..-1,
            month_ix.clone(),
            day.clone()
        )
            .prop_map(|(from_a, category_ix, amount, month_ix, day)| Op::Spend {
                from_a,
                category_ix,
                amount,
                month_ix,
                day
            }),
        (0u8..2, 0i64..300_000, month_ix.clone()).prop_map(|(category_ix, amount, month_ix)| {
            Op::Allocate {
                category_ix,
                amount,
                month_ix,
            }
        }),
        (-100_000i64..100_000, month_ix.clone(), day.clone()).prop_map(
            |(amount, month_ix, day)| Op::TransferOnOn {
                amount,
                month_ix,
                day
            }
        ),
        (0u8..2, -100_000i64..-1, month_ix.clone(), day.clone()).prop_map(
            |(category_ix, amount, month_ix, day)| Op::TransferOut {
                category_ix,
                amount,
                month_ix,
                day
            }
        ),
        (0u8..2, -150_000i64..-1, month_ix.clone(), day.clone()).prop_map(
            |(category_ix, amount, month_ix, day)| Op::CardSpend {
                category_ix,
                amount,
                month_ix,
                day
            }
        ),
        (1i64..100_000, month_ix, day).prop_map(|(amount, month_ix, day)| Op::CardPayment {
            amount,
            month_ix,
            day
        }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn prop_conservation_law(ops in prop::collection::vec(arb_op(), 0..60)) {
        let mut state = BudgetState::new();
        for account in [
            on_budget_account(ACC_A, "Checking"),
            on_budget_account(ACC_B, "Savings"),
        ] {
            state.apply_kind(&EventKind::AccountCreated { account }).unwrap();
        }
        state
            .apply_kind(&EventKind::AccountCreated {
                account: tracking_account(TRACKING, "Brokerage"),
            })
            .unwrap();
        state
            .apply_kind(&EventKind::AccountCreated {
                account: card_account(CARD, "Visa"),
            })
            .unwrap();
        let (group, cat_a, cat_b) = two_categories();
        let cc_payment = payment_category(group.id, CARD);
        let inflow = magpie_core::entities::Category {
            id: magpie_core::ids::CategoryId(magpie_core::test_support::fresh_uuid()),
            group_id: group.id,
            name: "Inflow: Ready to Assign".into(),
            hidden: false,
            kind: CategoryKind::Inflow,
        };
        state.apply_kind(&EventKind::CategoryGroupCreated { group }).unwrap();
        for category in [cat_a.clone(), cat_b.clone(), inflow.clone(), cc_payment.clone()] {
            state.apply_kind(&EventKind::CategoryCreated { category }).unwrap();
        }
        let cats = [cat_a.id, cat_b.id];
        let envelopes = [cat_a.id, cat_b.id, cc_payment.id];

        for op in ops {
            match op {
                Op::Income { amount, month_ix, day } => {
                    let mut txn = categorized_txn(ACC_A, amount, inflow.id);
                    txn.date = date_of(month_ix, day);
                    state.apply_kind(&EventKind::TransactionCreated { transaction: txn }).unwrap();
                }
                Op::Spend { from_a, category_ix, amount, month_ix, day } => {
                    let account = if from_a { ACC_A } else { ACC_B };
                    let mut txn = categorized_txn(account, amount, cats[usize::from(category_ix)]);
                    txn.date = date_of(month_ix, day);
                    state.apply_kind(&EventKind::TransactionCreated { transaction: txn }).unwrap();
                }
                Op::Allocate { category_ix, amount, month_ix } => {
                    state
                        .apply_kind(&EventKind::AllocationSet {
                            category_id: cats[usize::from(category_ix)],
                            month: month_of(month_ix),
                            assigned: Money(amount),
                        })
                        .unwrap();
                }
                Op::TransferOnOn { amount, month_ix, day } => {
                    let (mut leg_a, mut leg_b) = transfer_pair(ACC_A, ACC_B, amount);
                    leg_a.date = date_of(month_ix, day);
                    leg_b.date = leg_a.date;
                    state.apply_kind(&EventKind::TransactionCreated { transaction: leg_a }).unwrap();
                    state.apply_kind(&EventKind::TransactionCreated { transaction: leg_b }).unwrap();
                }
                Op::TransferOut { category_ix, amount, month_ix, day } => {
                    let (mut leg_a, mut leg_b) = transfer_pair(ACC_A, TRACKING, amount);
                    leg_a.category_id = Some(cats[usize::from(category_ix)]);
                    leg_a.date = date_of(month_ix, day);
                    leg_b.date = leg_a.date;
                    state.apply_kind(&EventKind::TransactionCreated { transaction: leg_a }).unwrap();
                    state.apply_kind(&EventKind::TransactionCreated { transaction: leg_b }).unwrap();
                }
                Op::CardSpend { category_ix, amount, month_ix, day } => {
                    let mut txn = categorized_txn(CARD, amount, cats[usize::from(category_ix)]);
                    txn.date = date_of(month_ix, day);
                    state.apply_kind(&EventKind::TransactionCreated { transaction: txn }).unwrap();
                }
                Op::CardPayment { amount, month_ix, day } => {
                    let (mut leg_a, mut leg_b) = transfer_pair(ACC_A, CARD, -amount);
                    leg_a.date = date_of(month_ix, day);
                    leg_b.date = leg_a.date;
                    state.apply_kind(&EventKind::TransactionCreated { transaction: leg_a }).unwrap();
                    state.apply_kind(&EventKind::TransactionCreated { transaction: leg_b }).unwrap();
                }
            }
        }

        // Check every month from floor through one past the data range. With
        // card accounts the identity reads (see engine::activity docs):
        //   envelopes + rta + current-month unfunded credit overspend
        //     == cash in NON-CARD on-budget accounts
        // (card balances are liabilities budgeted via the payment category;
        // the unfunded term exists only until the month rolls over).
        for ix in 0..=3u8 {
            let month = month_of(ix);
            let mut envelope_sum = Money::ZERO;
            for cat in envelopes {
                envelope_sum = envelope_sum
                    .checked_add(engine::available(&state, cat, month).unwrap())
                    .unwrap();
            }
            let rta = engine::rta(&state, month).unwrap();
            let unfunded = engine::unfunded_credit_overspending(&state, month).unwrap();
            let cash = Money::checked_sum(
                state
                    .transactions
                    .values()
                    .filter(|r| !r.deleted)
                    .map(|r| &r.transaction)
                    .filter(|t| {
                        let account = &state.accounts[&t.account_id];
                        account.on_budget
                            && account.kind != magpie_core::entities::AccountKind::CreditCard
                            && Month::from_date(t.date) <= month
                    })
                    .map(|t| t.amount),
            )
            .unwrap();
            prop_assert_eq!(
                envelope_sum
                    .checked_add(rta)
                    .unwrap()
                    .checked_add(unfunded)
                    .unwrap(),
                cash,
                "conservation broke in {}: envelopes {} + rta {} + unfunded {} != cash {}",
                month,
                envelope_sum,
                rta,
                unfunded,
                cash
            );
        }
    }
}

#[test]
fn test_allocation_to_inflow_is_rejected() {
    let mut state = BudgetState::new();
    let (group, _, _) = two_categories();
    let inflow = magpie_core::entities::Category {
        id: magpie_core::ids::CategoryId(magpie_core::test_support::fresh_uuid()),
        group_id: group.id,
        name: "Inflow".into(),
        hidden: false,
        kind: CategoryKind::Inflow,
    };
    state
        .apply_kind(&EventKind::CategoryGroupCreated { group })
        .unwrap();
    state
        .apply_kind(&EventKind::CategoryCreated {
            category: inflow.clone(),
        })
        .unwrap();
    let err = state
        .apply_kind(&EventKind::AllocationSet {
            category_id: inflow.id,
            month: Month::new(2026, 7).unwrap(),
            assigned: Money(100),
        })
        .unwrap_err();
    assert!(matches!(
        err,
        magpie_core::CoreError::AllocationToInflowForbidden { .. }
    ));
    let _ = plain_txn(ACC_A, 0, None); // keep the shared builder exercised
}
