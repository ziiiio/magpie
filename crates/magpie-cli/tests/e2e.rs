//! AC for ROADMAP task 3.1: an e2e script creates a budget, accounts, and
//! category groups through the real binary, and `report month` renders the
//! month summary table (structure per golden scenario 01's entities; amounts
//! are all zero until transactions/allocations arrive in tasks 3.2/3.3 —
//! interpretation flagged in the task's commit message).

use std::path::PathBuf;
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

fn fresh_db(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("magpie-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn test_e2e_crud_and_month_report() {
    let db = fresh_db("crud.db");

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
    ok(
        &db,
        &["account", "add", "DBS Checking", "--kind", "checking"],
    );
    ok(&db, &["account", "add", "Wallet", "--kind", "cash"]);
    ok(&db, &["group", "add", "Everyday"]);
    ok(
        &db,
        &["category", "add", "Groceries", "--group", "Everyday"],
    );
    ok(
        &db,
        &["category", "add", "Eating out", "--group", "Everyday"],
    );

    let show = ok(&db, &["budget", "show"]);
    let mut lines = show.lines();
    assert_eq!(lines.next(), Some("Household (SGD), first month 2026-07"));
    assert!(
        lines.next().is_some_and(|line| line.starts_with("id ")),
        "budget show must print the budget id (needed for `budget join`): {show:?}"
    );

    let accounts = ok(&db, &["account", "list"]);
    assert!(accounts.contains("DBS Checking"));
    assert!(accounts.contains("Wallet"));
    assert!(accounts.contains("0.00"));

    let categories = ok(&db, &["category", "list"]);
    assert!(categories.contains("Everyday"));
    assert!(categories.contains("  Groceries"));
    assert!(categories.contains("[inflow]"));

    let report = ok(&db, &["report", "month", "2026-07"]);
    let expected = "\
Budget: Household (SGD) — 2026-07
Ready to Assign: 0.00

CATEGORY                              ASSIGNED    ACTIVITY   AVAILABLE
Everyday
  Eating out                              0.00        0.00        0.00
  Groceries                               0.00        0.00        0.00
";
    assert_eq!(report, expected, "report table drifted");

    // Close an account; it stays listed but flagged.
    ok(&db, &["account", "close", "Wallet"]);
    let accounts = ok(&db, &["account", "list"]);
    assert!(accounts.contains("[closed]"));

    // Guard rails: a second `budget create` in the same file must fail.
    let (_, stderr, success) = magpie(
        &db,
        &[
            "budget",
            "create",
            "Another",
            "--currency",
            "SGD",
            "--first-month",
            "2026-07",
        ],
    );
    assert!(!success);
    assert!(stderr.contains("already contains a budget"));

    // Unknown group is a clean error, not a panic.
    let (_, stderr, success) = magpie(&db, &["category", "add", "X", "--group", "Nope"]);
    assert!(!success);
    assert!(stderr.contains("no category group named"));
}

#[test]
fn test_e2e_credit_card_gets_payment_category() {
    let db = fresh_db("cc.db");
    ok(
        &db,
        &[
            "budget",
            "create",
            "H",
            "--currency",
            "SGD",
            "--first-month",
            "2026-07",
        ],
    );
    ok(&db, &["account", "add", "Visa", "--kind", "credit-card"]);
    let categories = ok(&db, &["category", "list"]);
    assert!(categories.contains("Credit Card Payments"));
    assert!(categories.contains("Visa Payment [card payment]"));
}
