//! AC for ROADMAP task 3.3: moving money never changes RTA; assigning
//! changes RTA by the exact amount.

use std::process::Command;

fn magpie(db: &std::path::Path, args: &[&str]) -> (String, String, bool) {
    let output = Command::new(env!("CARGO_BIN_EXE_magpie-cli"))
        .arg("--db")
        .arg(db)
        .args(args)
        .output()
        .expect("binary runs");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.success(),
    )
}

fn ok(db: &std::path::Path, args: &[&str]) -> String {
    let (stdout, stderr, success) = magpie(db, args);
    assert!(success, "command {args:?} failed: {stderr}");
    stdout
}

fn rta(db: &std::path::Path, month: &str) -> String {
    ok(db, &["rta", "show", month]).trim().to_owned()
}

#[test]
fn test_e2e_assign_and_move() {
    let dir = std::env::temp_dir().join(format!("magpie-e2e-alloc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let db = dir.join("alloc.db");
    let _ = std::fs::remove_file(&db);

    ok(
        &db,
        &[
            "budget",
            "create",
            "Household",
            "--currency",
            "SGD",
            "--first-month",
            "2026-07",
        ],
    );
    ok(&db, &["account", "add", "Checking", "--kind", "checking"]);
    ok(&db, &["group", "add", "Everyday"]);
    ok(
        &db,
        &["category", "add", "Groceries", "--group", "Everyday"],
    );
    ok(
        &db,
        &["category", "add", "Eating out", "--group", "Everyday"],
    );
    ok(
        &db,
        &[
            "txn",
            "add",
            "--account",
            "Checking",
            "--amount",
            "3000",
            "--date",
            "2026-07-01",
            "--category",
            "Inflow: Ready to Assign",
        ],
    );
    assert_eq!(rta(&db, "2026-07"), "3000.00");

    // Assigning changes RTA by the exact amount…
    ok(&db, &["assign", "Groceries", "500", "--month", "2026-07"]);
    assert_eq!(rta(&db, "2026-07"), "2500.00");
    // …including re-assignment (absolute set: 500 → 600 costs exactly 100).
    ok(&db, &["assign", "Groceries", "600", "--month", "2026-07"]);
    assert_eq!(rta(&db, "2026-07"), "2400.00");

    // Moving money never changes RTA.
    ok(
        &db,
        &[
            "move",
            "Groceries",
            "Eating out",
            "200",
            "--month",
            "2026-07",
        ],
    );
    assert_eq!(rta(&db, "2026-07"), "2400.00");
    let report = ok(&db, &["report", "month", "2026-07"]);
    let groceries = report.lines().find(|l| l.contains("Groceries")).unwrap();
    assert!(groceries.contains("400.00"), "line: {groceries}");
    let eating = report.lines().find(|l| l.contains("Eating out")).unwrap();
    assert!(eating.contains("200.00"), "line: {eating}");

    // Moving more than assigned is rejected before any event is written.
    let (_, stderr, success) = magpie(
        &db,
        &[
            "move",
            "Groceries",
            "Eating out",
            "999",
            "--month",
            "2026-07",
        ],
    );
    assert!(!success);
    assert!(stderr.contains("cannot move"), "{stderr}");
    assert_eq!(rta(&db, "2026-07"), "2400.00");

    // Month navigation: the range lists every month with its RTA.
    let months = ok(&db, &["rta", "months"]);
    assert_eq!(months, "2026-07  2400.00\n");

    // RTA carries forward into empty future months on request.
    assert_eq!(rta(&db, "2026-09"), "2400.00");
}
