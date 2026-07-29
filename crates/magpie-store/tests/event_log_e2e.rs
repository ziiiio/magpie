//! AC for ROADMAP task 2.1: append 1k events on BOTH engines and read them
//! back in replay order.
//!
//! SQLite runs in-memory. Postgres uses `DATABASE_URL` (defaults to the
//! docker dev db from docker-compose.yml — `docker compose up -d db`); the
//! test fails, not skips, when the database is unreachable, because CI
//! provides a postgres service and local dev is expected to run the dev db.

use magpie_core::event::{Event, EventKind};
use magpie_core::ids::{BudgetId, CategoryId, DeviceId, EventId};
use magpie_core::money::Money;
use magpie_core::month::Month;
use magpie_store::{EventLog, PostgresEventLog, SqliteEventLog};
use uuid::Uuid;

fn dev_postgres_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://magpie:magpie@localhost:5433/magpie".to_owned())
}

/// 600 synced events (seq 1..=600) + 400 pending (lamport 1..=400), appended
/// in an interleaved, non-replay order.
fn thousand_events(budget: BudgetId, device: DeviceId) -> Vec<Event> {
    let kind = |i: u64| EventKind::AllocationSet {
        category_id: CategoryId(Uuid::from_u128(0xCA7 + u128::from(i % 7))),
        month: Month::new(2026, u8::try_from(1 + (i % 12)).unwrap()).unwrap(),
        assigned: Money(i64::try_from(i).unwrap() * 100),
    };
    // Event ids are derived from the budget id so reruns against the durable
    // dev Postgres (fresh budget per run) never collide on the primary key.
    let event_id =
        |tag: u128, i: u64| EventId(Uuid::from_u128(budget.0.as_u128() ^ tag ^ u128::from(i)));
    let mut events = Vec::new();
    for i in 1..=600u64 {
        events.push(Event {
            id: event_id(0x5EC0_0000_0000, i),
            budget_id: budget,
            device_id: device,
            lamport: 1000 + i,
            seq: Some(i),
            kind: kind(i),
        });
    }
    for i in 1..=400u64 {
        events.push(Event {
            id: event_id(0x9E4D_0000_0000, i),
            budget_id: budget,
            device_id: device,
            lamport: i,
            seq: None,
            kind: kind(i),
        });
    }
    // Interleave so insertion order is far from replay order.
    events.reverse();
    events
}

fn assert_replay_order(events: &[Event]) {
    assert_eq!(events.len(), 1000);
    let (synced, pending) = events.split_at(600);
    for (ix, event) in synced.iter().enumerate() {
        assert_eq!(event.seq, Some(ix as u64 + 1), "synced events by seq");
    }
    for (ix, event) in pending.iter().enumerate() {
        assert_eq!(event.seq, None);
        assert_eq!(event.lamport, ix as u64 + 1, "pending events by lamport");
    }
    // Payloads survive the round trip.
    assert!(matches!(
        &synced[41].kind,
        EventKind::AllocationSet { assigned, .. } if *assigned == Money(4200)
    ));
}

#[tokio::test]
async fn test_sqlite_appends_1k_and_reads_in_order() {
    let log = SqliteEventLog::in_memory().await.unwrap();
    let budget = BudgetId(Uuid::from_u128(0xB0D9E7));
    let device = DeviceId(Uuid::from_u128(0xDE71CE));
    log.append(&thousand_events(budget, device)).await.unwrap();

    assert_replay_order(&log.read_all(budget).await.unwrap());

    let since = log.read_since(budget, 595).await.unwrap();
    assert_eq!(
        since.iter().map(|e| e.seq.unwrap()).collect::<Vec<_>>(),
        vec![596, 597, 598, 599, 600]
    );

    // Pending queue + seq assignment (the client-side sync half).
    let pending = log.pending(budget).await.unwrap();
    assert_eq!(pending.len(), 400);
    log.assign_seq(pending[0].id, 601).await.unwrap();
    let pending_after = log.pending(budget).await.unwrap();
    assert_eq!(pending_after.len(), 399);
    let all = log.read_all(budget).await.unwrap();
    assert_eq!(all[600].seq, Some(601));

    // Other budgets stay invisible.
    let other = log
        .read_all(BudgetId(Uuid::from_u128(0x0DDB)))
        .await
        .unwrap();
    assert!(other.is_empty());
}

#[tokio::test]
async fn test_postgres_appends_1k_and_reads_in_order() {
    let log = PostgresEventLog::connect(&dev_postgres_url())
        .await
        .expect("dev postgres reachable (docker compose up -d db)");
    // Fresh budget id per run: the dev database is shared and durable.
    let budget = BudgetId(Uuid::new_v4());
    let device = DeviceId(Uuid::new_v4());
    log.append(&thousand_events(budget, device)).await.unwrap();

    assert_replay_order(&log.read_all(budget).await.unwrap());

    let since = log.read_since(budget, 598).await.unwrap();
    assert_eq!(
        since.iter().map(|e| e.seq.unwrap()).collect::<Vec<_>>(),
        vec![599, 600]
    );
}
