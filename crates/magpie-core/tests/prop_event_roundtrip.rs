//! AC for ROADMAP task 1.1: serde JSON round-trip property test for every
//! `EventKind` variant.
//!
//! Each proptest case generates one randomized instance of EVERY variant (so
//! coverage of all variants is guaranteed per case, not merely probable) and
//! asserts `deserialize(serialize(kind)) == kind`, wrapped in a full `Event`.

use chrono::NaiveDate;
use magpie_core::entities::{
    Account, AccountKind, Category, CategoryGroup, CategoryKind, ClearedStatus, Payee, Transaction,
};
use magpie_core::event::{Event, EventKind};
use magpie_core::ids::{
    AccountId, BudgetId, CategoryGroupId, CategoryId, DeviceId, EventId, PayeeId, TransactionId,
};
use magpie_core::money::Money;
use magpie_core::month::Month;
use proptest::prelude::*;
use uuid::Uuid;

fn arb_uuid() -> impl Strategy<Value = Uuid> {
    any::<u128>().prop_map(Uuid::from_u128)
}

fn arb_money() -> impl Strategy<Value = Money> {
    any::<i64>().prop_map(Money)
}

fn arb_month() -> impl Strategy<Value = Month> {
    (1900u16..=2999, 1u8..=12).prop_map(|(y, m)| Month::new(y, m).expect("month in range"))
}

fn arb_date() -> impl Strategy<Value = NaiveDate> {
    (2000i32..=2099, 1u32..=12, 1u32..=28)
        .prop_map(|(y, m, d)| NaiveDate::from_ymd_opt(y, m, d).expect("valid civil date"))
}

fn arb_name() -> impl Strategy<Value = String> {
    // Covers ASCII, unicode, quotes, and emptiness — the JSON-hostile cases.
    prop_oneof![
        Just(String::new()),
        "[a-zA-Z0-9 .,'\"\\\\-]{1,24}",
        "\\PC{1,8}",
    ]
}

fn arb_account() -> impl Strategy<Value = Account> {
    (
        arb_uuid(),
        arb_name(),
        prop_oneof![
            Just(AccountKind::Checking),
            Just(AccountKind::Savings),
            Just(AccountKind::Cash),
            Just(AccountKind::CreditCard),
            Just(AccountKind::Tracking),
        ],
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(|(id, name, kind, on_budget, closed)| Account {
            id: AccountId(id),
            name,
            kind,
            on_budget,
            closed,
        })
}

fn arb_payee() -> impl Strategy<Value = Payee> {
    (arb_uuid(), arb_name(), proptest::option::of(arb_uuid())).prop_map(|(id, name, transfer)| {
        Payee {
            id: PayeeId(id),
            name,
            transfer_account_id: transfer.map(AccountId),
        }
    })
}

fn arb_group() -> impl Strategy<Value = CategoryGroup> {
    (arb_uuid(), arb_name(), any::<i32>()).prop_map(|(id, name, sort_order)| CategoryGroup {
        id: CategoryGroupId(id),
        name,
        sort_order,
    })
}

fn arb_category() -> impl Strategy<Value = Category> {
    (
        arb_uuid(),
        arb_uuid(),
        arb_name(),
        any::<bool>(),
        prop_oneof![
            Just(CategoryKind::Standard),
            Just(CategoryKind::Inflow),
            arb_uuid().prop_map(|account| CategoryKind::CreditCardPayment {
                account_id: AccountId(account),
            }),
        ],
    )
        .prop_map(|(id, group, name, hidden, kind)| Category {
            id: CategoryId(id),
            group_id: CategoryGroupId(group),
            name,
            hidden,
            kind,
        })
}

fn arb_transaction() -> impl Strategy<Value = Transaction> {
    (
        arb_uuid(),
        arb_uuid(),
        arb_date(),
        proptest::option::of(arb_uuid()),
        proptest::option::of(arb_uuid()),
        arb_money(),
        arb_name(),
        prop_oneof![
            Just(ClearedStatus::Uncleared),
            Just(ClearedStatus::Cleared),
            Just(ClearedStatus::Reconciled),
        ],
        proptest::option::of(arb_uuid()),
        proptest::option::of(arb_uuid()),
        proptest::option::of("[A-Za-z0-9:.-]{1,24}"),
    )
        .prop_map(
            |(id, account, date, payee, category, amount, memo, cleared, parent, pair, import)| {
                Transaction {
                    id: TransactionId(id),
                    account_id: AccountId(account),
                    date,
                    payee_id: payee.map(PayeeId),
                    category_id: category.map(CategoryId),
                    amount,
                    memo,
                    cleared,
                    parent_id: parent.map(TransactionId),
                    transfer_pair_id: pair.map(TransactionId),
                    import_id: import,
                }
            },
        )
}

/// One randomized instance of every `EventKind` variant. The `match` in
/// `variant_tag` below is exhaustive, so adding a variant without extending
/// this list is a compile error there and an assertion failure here.
fn arb_one_of_each_variant() -> impl Strategy<Value = Vec<EventKind>> {
    let created = (
        arb_account(),
        arb_account(),
        arb_uuid(),
        arb_payee(),
        arb_payee(),
        (arb_uuid(), arb_uuid()),
    )
        .prop_map(|(a, a2, closed, p, p2, (merged, into))| {
            vec![
                EventKind::AccountCreated { account: a },
                EventKind::AccountUpdated { account: a2 },
                EventKind::AccountClosed {
                    account_id: AccountId(closed),
                },
                EventKind::PayeeCreated { payee: p },
                EventKind::PayeeUpdated { payee: p2 },
                EventKind::PayeeMerged {
                    payee_id: PayeeId(merged),
                    into: PayeeId(into),
                },
            ]
        });
    let categories = (
        arb_group(),
        arb_group(),
        arb_category(),
        arb_category(),
        arb_uuid(),
        (arb_uuid(), proptest::option::of(arb_uuid())),
    )
        .prop_map(|(g, g2, c, c2, hidden, (deleted, reassign))| {
            vec![
                EventKind::CategoryGroupCreated { group: g },
                EventKind::CategoryGroupUpdated { group: g2 },
                EventKind::CategoryCreated { category: c },
                EventKind::CategoryUpdated { category: c2 },
                EventKind::CategoryHidden {
                    category_id: CategoryId(hidden),
                },
                EventKind::CategoryDeleted {
                    category_id: CategoryId(deleted),
                    reassign_to: reassign.map(CategoryId),
                },
            ]
        });
    let transactions = (
        arb_transaction(),
        arb_transaction(),
        arb_uuid(),
        (arb_uuid(), arb_month(), arb_money()),
        (arb_name(), "[A-Z]{3}", arb_month()),
    )
        .prop_map(
            |(t, t2, deleted, (cat, month, assigned), (name, currency, first))| {
                vec![
                    EventKind::TransactionCreated { transaction: t },
                    EventKind::TransactionUpdated { transaction: t2 },
                    EventKind::TransactionDeleted {
                        transaction_id: TransactionId(deleted),
                    },
                    EventKind::AllocationSet {
                        category_id: CategoryId(cat),
                        month,
                        assigned,
                    },
                    EventKind::BudgetSettingsUpdated {
                        name,
                        currency,
                        first_month: first,
                    },
                ]
            },
        );
    (created, categories, transactions).prop_map(|(mut a, b, c)| {
        a.extend(b);
        a.extend(c);
        a
    })
}

/// Exhaustive by construction: the compiler forces this list to grow with the
/// enum, and the test below forces the strategy to keep up with this list.
fn variant_tag(kind: &EventKind) -> &'static str {
    match kind {
        EventKind::AccountCreated { .. } => "AccountCreated",
        EventKind::AccountUpdated { .. } => "AccountUpdated",
        EventKind::AccountClosed { .. } => "AccountClosed",
        EventKind::PayeeCreated { .. } => "PayeeCreated",
        EventKind::PayeeUpdated { .. } => "PayeeUpdated",
        EventKind::PayeeMerged { .. } => "PayeeMerged",
        EventKind::CategoryGroupCreated { .. } => "CategoryGroupCreated",
        EventKind::CategoryGroupUpdated { .. } => "CategoryGroupUpdated",
        EventKind::CategoryCreated { .. } => "CategoryCreated",
        EventKind::CategoryUpdated { .. } => "CategoryUpdated",
        EventKind::CategoryHidden { .. } => "CategoryHidden",
        EventKind::CategoryDeleted { .. } => "CategoryDeleted",
        EventKind::TransactionCreated { .. } => "TransactionCreated",
        EventKind::TransactionUpdated { .. } => "TransactionUpdated",
        EventKind::TransactionDeleted { .. } => "TransactionDeleted",
        EventKind::AllocationSet { .. } => "AllocationSet",
        EventKind::BudgetSettingsUpdated { .. } => "BudgetSettingsUpdated",
    }
}

const VARIANT_COUNT: usize = 17;

proptest! {
    #[test]
    fn prop_every_event_kind_round_trips_through_json(
        kinds in arb_one_of_each_variant(),
        budget in arb_uuid(),
        device in arb_uuid(),
        event_id in arb_uuid(),
        lamport in any::<u64>(),
        seq in proptest::option::of(any::<u64>()),
    ) {
        let tags: std::collections::BTreeSet<_> = kinds.iter().map(variant_tag).collect();
        prop_assert_eq!(tags.len(), VARIANT_COUNT, "strategy must emit every variant");

        for kind in kinds {
            // The kind alone: this is the `kind_json` storage format.
            let json = serde_json::to_string(&kind).unwrap();
            let back: EventKind = serde_json::from_str(&json).unwrap();
            prop_assert_eq!(&back, &kind, "kind round-trip failed for {}", json);

            // Wrapped in a full Event: the wire format.
            let event = Event {
                id: EventId(Uuid::from_u128(event_id.as_u128())),
                budget_id: BudgetId(budget),
                device_id: DeviceId(device),
                lamport,
                seq,
                kind,
            };
            let json = serde_json::to_string(&event).unwrap();
            let back: Event = serde_json::from_str(&json).unwrap();
            prop_assert_eq!(back, event);
        }
    }
}

#[test]
fn test_event_kind_json_shape_is_internally_tagged() {
    let kind = EventKind::AllocationSet {
        category_id: CategoryId(Uuid::nil()),
        month: Month::new(2026, 7).unwrap(),
        assigned: Money(12_50),
    };
    let value: serde_json::Value = serde_json::to_value(&kind).unwrap();
    assert_eq!(value["type"], "AllocationSet");
    assert_eq!(value["month"], "2026-07");
    assert_eq!(value["assigned"], 1250);
}
