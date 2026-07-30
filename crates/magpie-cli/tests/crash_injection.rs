//! Phase 4 exit criteria: kill -9 the client mid-sync at any point; restart
//! converges with no duplicate or lost events.
//!
//! The sync command carries inert crash points (`MAGPIE_SYNC_CRASH_AT`,
//! `commands/sync.rs`) that `std::process::exit(9)` exactly where a kill
//! could land: after push (assignments unrecorded), mid-assignment,
//! after assignment, after appending pulled events (cursor stale), and after
//! the cursor write. Each iteration makes divergent edits on two devices,
//! kills device B's sync at one point, re-syncs for real, and asserts the
//! server's and B's synced event sets are identical (no loss, no dupes) and
//! both devices render the same month summary.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use magpie_core::ids::BudgetId;
use magpie_server::{router, AppState};
use magpie_store::{EventLog, PostgresEventLog, SqliteEventLog};
use magpie_sync::PullResponse;
use uuid::Uuid;

const TOKEN: &str = "e2e-crash-token";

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

/// Run a sync that must die (exit code 9) at the named crash point.
fn magpie_killed_at(db: &Path, server: &str, point: &str) {
    let output = Command::new(env!("CARGO_BIN_EXE_magpie-cli"))
        .arg("--db")
        .arg(db)
        .args(["sync", "--server", server, "--token", TOKEN])
        .env("MAGPIE_SYNC_CRASH_AT", point)
        .output()
        .expect("spawn magpie-cli");
    assert_eq!(
        output.status.code(),
        Some(9),
        "sync must die at {point}\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Every synced event id the server holds for the budget.
async fn server_ids(http: &reqwest::Client, server: &str, budget: BudgetId) -> BTreeSet<Uuid> {
    let response: PullResponse = http
        .get(format!(
            "{server}/v1/budgets/{}/events?since_seq=0",
            budget.0
        ))
        .bearer_auth(TOKEN)
        .send()
        .await
        .expect("pull")
        .json()
        .await
        .expect("pull response");
    response.events.iter().map(|event| event.id.0).collect()
}

/// Every synced (seq NOT NULL) event id in a client file; asserts nothing is
/// left pending.
async fn client_ids(db: &Path, budget: BudgetId) -> BTreeSet<Uuid> {
    let log = SqliteEventLog::open(db).await.expect("open client log");
    assert!(
        log.pending(budget).await.expect("pending").is_empty(),
        "a completed sync must leave nothing pending"
    );
    log.read_all(budget)
        .await
        .expect("read_all")
        .iter()
        .filter(|event| event.seq.is_some())
        .map(|event| event.id.0)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_kill_minus_nine_mid_sync_converges() {
    let log = PostgresEventLog::connect(&dev_postgres_url())
        .await
        .expect("dev postgres reachable (docker compose up -d db)");
    let app = router(AppState {
        log,
        token: TOKEN.to_owned(),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::new();

    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("crash_injection");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.db");
    let b = dir.join("b.db");
    let sync = |db: &Path| magpie(db, &["sync", "--server", &server, "--token", TOKEN]);

    // Shared budget with two categories to edit divergently.
    magpie(
        &a,
        &[
            "budget",
            "create",
            "Crashy",
            "--currency",
            "USD",
            "--first-month",
            "2026-06",
        ],
    );
    magpie(&a, &["group", "add", "Everyday"]);
    magpie(&a, &["category", "add", "Rent", "--group", "Everyday"]);
    magpie(&a, &["category", "add", "Food", "--group", "Everyday"]);
    sync(&a);
    let show = magpie(&a, &["budget", "show"]);
    let budget_line = show
        .lines()
        .find_map(|line| line.strip_prefix("id "))
        .expect("budget show prints the id")
        .trim()
        .to_owned();
    let budget = BudgetId(budget_line.parse().unwrap());
    magpie(&b, &["budget", "join", &budget_line]);
    sync(&b);

    let points = [
        "after-push",
        "mid-assign",
        "after-assign",
        "after-append",
        "after-cursor",
    ];
    for (round, point) in points.iter().enumerate() {
        // Divergent offline edits: A touches Rent, B touches Food. Two
        // pending events on B so mid-assign has a second assignment to lose.
        let amount_a = format!("{}.00", 100 + round);
        let amount_b = format!("{}.00", 50 + round);
        magpie(&a, &["assign", "Rent", &amount_a, "--month", "2026-06"]);
        magpie(&b, &["assign", "Food", &amount_b, "--month", "2026-06"]);
        magpie(&b, &["assign", "Food", &amount_b, "--month", "2026-07"]);
        sync(&a);

        magpie_killed_at(&b, &server, point);
        sync(&b); // restart: the round is idempotent end to end
        sync(&a); // A picks up B's edits

        let on_server = server_ids(&http, &server, budget).await;
        assert_eq!(
            client_ids(&b, budget).await,
            on_server,
            "crash at {point}: B's synced events must equal the server's"
        );
        assert_eq!(
            client_ids(&a, budget).await,
            on_server,
            "crash at {point}: A's synced events must equal the server's"
        );
        assert_eq!(
            magpie(&a, &["report", "month", "2026-06"]),
            magpie(&b, &["report", "month", "2026-06"]),
            "crash at {point}: devices must converge"
        );
    }

    // A fresh device killed mid-bootstrap must also recover on restart.
    let c = dir.join("c.db");
    magpie(&c, &["budget", "join", &budget_line]);
    magpie_killed_at(&c, &server, "bootstrap-after-append");
    sync(&c);
    assert_eq!(
        client_ids(&c, budget).await,
        server_ids(&http, &server, budget).await
    );
    assert_eq!(
        magpie(&a, &["report", "month", "2026-06"]),
        magpie(&c, &["report", "month", "2026-06"]),
        "crash mid-bootstrap: fresh device must converge after restart"
    );
}
