//! AC for ROADMAP task 2.3: bootstrap from snapshot + tail equals full
//! replay, on a 10k+ event fixture (both engines).

use chrono::NaiveDate;
use magpie_core::event::{Event, EventKind};
use magpie_core::ids::{BudgetId, DeviceId, EventId};
use magpie_core::money::Money;
use magpie_core::month::Month;
use magpie_core::state::BudgetState;
use magpie_core::test_support::{categorized_txn, on_budget_account, two_categories, ACC_A, ACC_B};
use magpie_store::rebuild::replay;
use magpie_store::{
    bootstrap, EventLog, PostgresEventLog, PostgresSnapshots, SqliteEventLog, SqliteSnapshots,
};
use uuid::Uuid;

const TOTAL: u64 = 10_500;
const SNAP_AT: u64 = 6_000;

fn dev_postgres_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://magpie:magpie@localhost:5433/magpie".to_owned())
}

/// A 10k+ event valid stream: setup, then cycles of spends, allocations, and
/// amount updates across a year of months.
fn fixture_events(budget: BudgetId) -> Vec<Event> {
    let device = DeviceId(Uuid::from_u128(budget.0.as_u128() ^ 0xDE1));
    let mut scratch = BudgetState::new();
    let mut kinds: Vec<EventKind> = Vec::new();
    let push = |scratch: &mut BudgetState, kinds: &mut Vec<EventKind>, kind: EventKind| {
        scratch.apply_kind(&kind).expect("stream is valid");
        kinds.push(kind);
    };

    for account in [
        on_budget_account(ACC_A, "Checking"),
        on_budget_account(ACC_B, "Savings"),
    ] {
        push(
            &mut scratch,
            &mut kinds,
            EventKind::AccountCreated { account },
        );
    }
    let (group, cat_a, cat_b) = two_categories();
    push(
        &mut scratch,
        &mut kinds,
        EventKind::CategoryGroupCreated { group },
    );
    for category in [cat_a.clone(), cat_b.clone()] {
        push(
            &mut scratch,
            &mut kinds,
            EventKind::CategoryCreated { category },
        );
    }

    let mut txn_ids = Vec::new();
    let mut i: u64 = 0;
    while (kinds.len() as u64) < TOTAL {
        i += 1;
        let month = 1 + (i % 12) as u8;
        let day = 1 + (i % 28) as u32;
        let cat = if i.is_multiple_of(2) {
            cat_a.id
        } else {
            cat_b.id
        };
        match i % 5 {
            0 => push(
                &mut scratch,
                &mut kinds,
                EventKind::AllocationSet {
                    category_id: cat,
                    month: Month::new(2026, month).unwrap(),
                    assigned: Money(((i % 700) * 100) as i64),
                },
            ),
            4 if !txn_ids.is_empty() => {
                // Update an earlier transaction's amount/date.
                let target = txn_ids[(i as usize * 7) % txn_ids.len()];
                let mut updated = scratch
                    .live_transaction(target)
                    .expect("created transactions stay live in this stream")
                    .clone();
                updated.amount = Money(-((i % 90_000) as i64) - 1);
                updated.date = NaiveDate::from_ymd_opt(2026, u32::from(month), day).unwrap();
                push(
                    &mut scratch,
                    &mut kinds,
                    EventKind::TransactionUpdated {
                        transaction: updated,
                    },
                );
            }
            _ => {
                let account = if i.is_multiple_of(3) { ACC_B } else { ACC_A };
                let mut txn = categorized_txn(account, -((i % 50_000) as i64) - 1, cat);
                txn.date = NaiveDate::from_ymd_opt(2026, u32::from(month), day).unwrap();
                txn_ids.push(txn.id);
                push(
                    &mut scratch,
                    &mut kinds,
                    EventKind::TransactionCreated { transaction: txn },
                );
            }
        }
    }

    kinds
        .into_iter()
        .enumerate()
        .map(|(ix, kind)| Event {
            id: EventId(Uuid::from_u128(
                budget.0.as_u128() ^ (0x5AAA_0000_0000 + ix as u128),
            )),
            budget_id: budget,
            device_id: device,
            lamport: ix as u64 + 1,
            seq: Some(ix as u64 + 1),
            kind,
        })
        .collect()
}

/// Fold the first `upto` events (by seq) into a state.
fn fold(events: &[Event], upto: u64) -> BudgetState {
    let mut state = BudgetState::new();
    for event in events.iter().filter(|e| e.seq.unwrap() <= upto) {
        state.apply(event).expect("fixture stream is valid");
    }
    state
}

#[tokio::test]
async fn test_sqlite_bootstrap_equals_full_replay() {
    let budget = BudgetId(Uuid::from_u128(0x005A_B007));
    let events = fixture_events(budget);
    assert!(events.len() as u64 >= 10_000);

    let log = SqliteEventLog::in_memory().await.unwrap();
    log.append(&events).await.unwrap();
    let snaps = SqliteSnapshots::new(log.pool().clone());
    snaps
        .write(budget, SNAP_AT, &fold(&events, SNAP_AT))
        .await
        .unwrap();

    let snapshot = snaps.latest(budget).await.unwrap();
    assert_eq!(snapshot.as_ref().map(|s| s.seq), Some(SNAP_AT));
    let bootstrapped = bootstrap(&log, snapshot, budget).await.unwrap();
    let full = replay(&log, budget).await.unwrap();
    assert_eq!(bootstrapped, full, "snapshot + tail must equal full replay");
}

#[tokio::test]
async fn test_postgres_bootstrap_equals_full_replay() {
    let budget = BudgetId(Uuid::new_v4());
    let events = fixture_events(budget);

    let log = PostgresEventLog::connect(&dev_postgres_url())
        .await
        .expect("dev postgres reachable (docker compose up -d db)");
    log.append(&events).await.unwrap();
    let snaps = PostgresSnapshots::new(log.pool().clone());
    snaps
        .write(budget, SNAP_AT, &fold(&events, SNAP_AT))
        .await
        .unwrap();

    let snapshot = snaps.latest(budget).await.unwrap();
    let bootstrapped = bootstrap(&log, snapshot, budget).await.unwrap();
    let full = replay(&log, budget).await.unwrap();
    assert_eq!(bootstrapped, full, "snapshot + tail must equal full replay");
}

#[tokio::test]
async fn test_bootstrap_without_snapshot_is_full_replay() {
    let budget = BudgetId(Uuid::from_u128(0x005A_B008));
    let events = fixture_events(budget);
    let log = SqliteEventLog::in_memory().await.unwrap();
    log.append(&events).await.unwrap();
    let bootstrapped = bootstrap(&log, None, budget).await.unwrap();
    assert_eq!(bootstrapped, replay(&log, budget).await.unwrap());
}
