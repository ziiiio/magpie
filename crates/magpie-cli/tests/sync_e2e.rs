//! AC for ROADMAP task 4.2: e2e two-device test — divergent offline edits on
//! both devices converge to identical `month_summary` on both after sync.
//!
//! Drives the real CLI binary against an in-process magpie-server (ephemeral
//! port) backed by the dev Postgres (docker compose up -d db), mirroring the
//! setup of magpie-server/tests/ingest.rs.

use std::path::{Path, PathBuf};
use std::process::Command;

use magpie_server::{router, AppState};
use magpie_store::PostgresEventLog;

const TOKEN: &str = "e2e-sync-token";

fn dev_postgres_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://magpie:magpie@localhost:5433/magpie".to_owned())
}

/// Run the CLI against `db`, asserting success and returning stdout.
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_two_devices_converge_after_divergent_offline_edits() {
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

    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sync_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.db");
    let b = dir.join("b.db");
    let sync = |db: &Path| magpie(db, &["sync", "--server", &server, "--token", TOKEN]);

    // Device A builds a budget and pushes it.
    magpie(
        &a,
        &[
            "budget",
            "create",
            "Shared",
            "--currency",
            "USD",
            "--first-month",
            "2026-06",
        ],
    );
    magpie(&a, &["group", "add", "Bills"]);
    magpie(&a, &["category", "add", "Rent", "--group", "Bills"]);
    magpie(&a, &["account", "add", "Checking", "--kind", "checking"]);
    magpie(
        &a,
        &[
            "txn",
            "add",
            "--account",
            "Checking",
            "--amount",
            "1000.00",
            "--date",
            "2026-06-01",
            "--payee",
            "Employer",
            "--category",
            "Inflow: Ready to Assign",
        ],
    );
    let added = magpie(
        &a,
        &[
            "txn",
            "add",
            "--account",
            "Checking",
            "--amount",
            "-250.00",
            "--date",
            "2026-06-02",
            "--payee",
            "Landlord",
            "--category",
            "Rent",
        ],
    );
    let rent_txn = added.trim().rsplit(' ').next().unwrap().to_owned();
    sync(&a);

    // Device B joins the budget and pulls the full history.
    let show = magpie(&a, &["budget", "show"]);
    let budget_id = show
        .lines()
        .find_map(|line| line.strip_prefix("id "))
        .expect("budget show prints the id")
        .trim()
        .to_owned();
    magpie(&b, &["budget", "join", &budget_id]);
    sync(&b);
    assert_eq!(
        magpie(&a, &["report", "month", "2026-06"]),
        magpie(&b, &["report", "month", "2026-06"]),
        "fresh second device must match after its first sync"
    );

    // Divergent offline edits. Both devices set the same allocation (absolute,
    // so pure LWW), and B edits the transaction A deletes — after sync the
    // edit is a deterministic LWW loser on every device.
    magpie(&a, &["assign", "Rent", "300.00", "--month", "2026-06"]);
    magpie(&a, &["txn", "delete", &rent_txn]);
    magpie(&b, &["assign", "Rent", "200.00", "--month", "2026-06"]);
    magpie(&b, &["txn", "edit", &rent_txn, "--amount", "-275.00"]);

    // A pushes first (earlier seq), then B (later seq), then A pulls B's.
    sync(&a);
    sync(&b);
    sync(&a);

    let report_a = magpie(&a, &["report", "month", "2026-06"]);
    let report_b = magpie(&b, &["report", "month", "2026-06"]);
    assert_eq!(report_a, report_b, "divergent edits must converge");

    // B's allocation carries the later seq, so its absolute value wins.
    assert!(
        report_a.contains("200.00"),
        "later-seq allocation must win LWW:\n{report_a}"
    );
    assert!(
        !report_a.contains("300.00"),
        "earlier-seq allocation must lose LWW:\n{report_a}"
    );
    // The transaction stays deleted: no Rent activity, no resurrected amount.
    assert!(
        !report_a.contains("275.00") && !report_a.contains("250.00"),
        "edit of a deleted transaction must not resurrect it:\n{report_a}"
    );
}
