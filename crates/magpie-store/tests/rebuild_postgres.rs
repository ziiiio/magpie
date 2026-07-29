//! AC for ROADMAP task 2.2 (Postgres side): drop-and-replay rebuild works
//! against the dev Postgres — the same path `scripts/rebuild-readmodels.sh`
//! drives.

use magpie_core::event::{Event, EventKind};
use magpie_core::ids::{BudgetId, DeviceId, EventId};
use magpie_core::money::Money;
use magpie_core::month::Month;
use magpie_core::test_support::{categorized_txn, on_budget_account, two_categories, ACC_A};
use magpie_store::rebuild::rebuild_postgres_all;
use magpie_store::{EventLog, PostgresEventLog};
use sqlx::Row;
use uuid::Uuid;

fn dev_postgres_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://magpie:magpie@localhost:5433/magpie".to_owned())
}

#[tokio::test]
async fn test_rebuild_all_populates_read_models_for_valid_budget() {
    let log = PostgresEventLog::connect(&dev_postgres_url())
        .await
        .expect("dev postgres reachable (docker compose up -d db)");
    let budget = BudgetId(Uuid::new_v4());
    let device = DeviceId(Uuid::new_v4());

    let (group, groceries, _) = two_categories();
    let groceries_id = groceries.id;
    let mut txn = categorized_txn(ACC_A, -12050, groceries_id);
    txn.date = chrono::NaiveDate::from_ymd_opt(2026, 7, 10).unwrap();
    let kinds = vec![
        EventKind::AccountCreated {
            account: on_budget_account(ACC_A, "Checking"),
        },
        EventKind::CategoryGroupCreated { group },
        EventKind::CategoryCreated {
            category: groceries,
        },
        EventKind::AllocationSet {
            category_id: groceries_id,
            month: Month::new(2026, 7).unwrap(),
            assigned: Money(50000),
        },
        EventKind::TransactionCreated { transaction: txn },
    ];
    let events: Vec<Event> = kinds
        .into_iter()
        .enumerate()
        .map(|(ix, kind)| Event {
            id: EventId(Uuid::new_v4()),
            budget_id: budget,
            device_id: device,
            lamport: ix as u64 + 1,
            seq: Some(ix as u64 + 1),
            kind,
        })
        .collect();
    log.append(&events).await.unwrap();

    let report = rebuild_postgres_all(&log).await.unwrap();
    assert!(report.rebuilt >= 1, "at least our budget rebuilds");

    let row = sqlx::query(
        "SELECT assigned, activity, available FROM rm_month_summary \
         WHERE budget_id = $1 AND category_id = $2 AND month = '2026-07'",
    )
    .bind(budget.0)
    .bind(groceries_id.0)
    .fetch_one(log.pool())
    .await
    .unwrap();
    assert_eq!(row.get::<i64, _>("assigned"), 50000);
    assert_eq!(row.get::<i64, _>("activity"), -12050);
    assert_eq!(row.get::<i64, _>("available"), 37950);
}
