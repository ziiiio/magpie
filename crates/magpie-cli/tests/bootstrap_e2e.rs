//! AC for ROADMAP task 4.3: a fresh device bootstraps a 10k-event budget via
//! snapshot + tail in < 2s locally, and later devices see post-snapshot
//! edits through the tail.
//!
//! Seeds the dev Postgres log directly (bypassing ingest, seqs preassigned),
//! warms the snapshot endpoint once — standing in for the compaction the
//! server performs after every 10k ingested events — then times a fresh
//! device's `budget join` + `sync`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use magpie_core::entities::{Category, CategoryGroup, CategoryKind};
use magpie_core::event::{Event, EventKind};
use magpie_core::ids::{BudgetId, CategoryGroupId, CategoryId, DeviceId, EventId};
use magpie_core::money::Money;
use magpie_core::month::Month;
use magpie_server::{router, AppState};
use magpie_store::{EventLog, PostgresEventLog, SqliteEventLog};
use uuid::Uuid;

const TOKEN: &str = "e2e-bootstrap-token";

fn dev_postgres_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://magpie:magpie@localhost:5433/magpie".to_owned())
}

fn magpie(db: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_magpie-cli"))
        .arg("--db")
        .arg(db)
        .args(args)
        .output()
        .expect("spawn magpie-cli");
    assert!(
        output.status.success(),
        "magpie {args:?} failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf8 stdout")
}

/// Build the seed log: budget structure + 10k allocation events, seqs 1..=N.
fn seed_events(budget: BudgetId) -> Vec<Event> {
    let device = DeviceId(Uuid::from_u128(0xDE));
    let internal_group = CategoryGroup {
        id: CategoryGroupId(Uuid::from_u128(0x1)),
        name: "Internal".to_owned(),
        sort_order: i32::MAX,
    };
    let inflow = Category {
        id: CategoryId(Uuid::from_u128(0x2)),
        group_id: internal_group.id,
        name: "Inflow: Ready to Assign".to_owned(),
        hidden: false,
        kind: CategoryKind::Inflow,
    };
    let bills = CategoryGroup {
        id: CategoryGroupId(Uuid::from_u128(0x3)),
        name: "Bills".to_owned(),
        sort_order: 0,
    };
    let rent = Category {
        id: CategoryId(Uuid::from_u128(0x4)),
        group_id: bills.id,
        name: "Rent".to_owned(),
        hidden: false,
        kind: CategoryKind::Standard,
    };
    let month = Month::new(2026, 6).unwrap();
    let rent_id = rent.id;
    let mut kinds = vec![
        EventKind::BudgetSettingsUpdated {
            name: "Big".to_owned(),
            currency: "USD".to_owned(),
            first_month: Month::new(2026, 1).unwrap(),
        },
        EventKind::CategoryGroupCreated {
            group: internal_group,
        },
        EventKind::CategoryCreated { category: inflow },
        EventKind::CategoryGroupCreated { group: bills },
        EventKind::CategoryCreated { category: rent },
    ];
    // 10k absolute re-assignments; the last one (7000 cents) must win.
    kinds.extend((1..=10_000).map(|i| EventKind::AllocationSet {
        category_id: rent_id,
        month,
        assigned: Money(i64::from(i) * 7 / 10),
    }));
    let last = kinds.len();
    if let Some(EventKind::AllocationSet { assigned, .. }) = kinds.last_mut() {
        *assigned = Money(70_000);
    }
    assert_eq!(last, 10_005);
    kinds
        .into_iter()
        .zip(1u64..)
        .map(|(kind, seq)| Event {
            id: EventId(Uuid::new_v4()),
            budget_id: budget,
            device_id: device,
            lamport: seq,
            seq: Some(seq),
            kind,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_fresh_device_bootstraps_10k_events_via_snapshot() {
    let log = PostgresEventLog::connect(&dev_postgres_url())
        .await
        .expect("dev postgres reachable (docker compose up -d db)");
    let budget = BudgetId(Uuid::new_v4());
    log.append(&seed_events(budget)).await.expect("seed log");

    let app = router(AppState {
        log,
        token: TOKEN.to_owned(),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    // Warm once: the lazy compaction pass the server would have run at the
    // 10k-th ingested event. Not part of the client's bootstrap time.
    let warmed: magpie_sync::SnapshotResponse = reqwest::Client::new()
        .get(format!("{server}/v1/budgets/{}/snapshot", budget.0))
        .bearer_auth(TOKEN)
        .send()
        .await
        .expect("warm snapshot endpoint")
        .json()
        .await
        .expect("snapshot response");
    let snapshot = warmed.snapshot.expect("10k events must produce a snapshot");
    assert_eq!(snapshot.seq, 10_005);
    assert!(warmed.events.is_empty(), "no tail right after compaction");

    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("bootstrap_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // AC: fresh device bootstraps in < 2s.
    let b = dir.join("b.db");
    magpie(&b, &["budget", "join", &budget.0.to_string()]);
    let started = Instant::now();
    let out = magpie(&b, &["sync", "--server", &server, "--token", TOKEN]);
    let elapsed = started.elapsed();
    assert!(
        out.contains("Bootstrapped from snapshot at seq 10005"),
        "must take the snapshot path: {out}"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "bootstrap took {elapsed:?} (AC: < 2s)"
    );

    let report = magpie(&b, &["report", "month", "2026-06"]);
    assert!(
        report.contains("700.00"),
        "last allocation must be visible: {report}"
    );
    // The local log holds only the (empty) tail — that is the point.
    let local = SqliteEventLog::open(&b).await.unwrap();
    assert_eq!(local.read_all(budget).await.unwrap().len(), 0);

    // Post-snapshot edits flow to later fresh devices through the tail.
    magpie(&b, &["assign", "Rent", "50.00", "--month", "2026-06"]);
    magpie(&b, &["sync", "--server", &server, "--token", TOKEN]);
    let c = dir.join("c.db");
    magpie(&c, &["budget", "join", &budget.0.to_string()]);
    let out = magpie(&c, &["sync", "--server", &server, "--token", TOKEN]);
    assert!(
        out.contains("Bootstrapped from snapshot at seq 10005"),
        "snapshot is not yet stale (tail < 10k): {out}"
    );
    assert_eq!(
        magpie(&b, &["report", "month", "2026-06"]),
        magpie(&c, &["report", "month", "2026-06"]),
        "bootstrap + tail must equal the editing device's state"
    );
}
