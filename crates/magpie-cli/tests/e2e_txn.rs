//! AC for ROADMAP task 3.2: e2e covers a transfer pair and a 3-leg split;
//! reconcile emits an adjustment transaction.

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
    let dir = std::env::temp_dir().join(format!("magpie-e2e-txn-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    path
}

fn setup(db: &std::path::Path) {
    ok(
        db,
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
    ok(db, &["account", "add", "Checking", "--kind", "checking"]);
    ok(db, &["account", "add", "Savings", "--kind", "savings"]);
    ok(db, &["group", "add", "Everyday"]);
    for cat in ["Groceries", "Eating out", "Fun"] {
        ok(db, &["category", "add", cat, "--group", "Everyday"]);
    }
    // Income so the budget has money.
    ok(
        db,
        &[
            "txn",
            "add",
            "--account",
            "Checking",
            "--amount",
            "3000",
            "--date",
            "2026-07-01",
            "--payee",
            "Employer",
            "--category",
            "Inflow: Ready to Assign",
        ],
    );
}

/// First column of `txn list` rows whose line contains `needle`.
fn id_of(listing: &str, needle: &str) -> String {
    listing
        .lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no txn line containing {needle:?} in:\n{listing}"))
        .split_whitespace()
        .next()
        .expect("id column")
        .to_owned()
}

#[test]
fn test_e2e_transfer_pair_and_delete_cascade() {
    let db = fresh_db("transfer.db");
    setup(&db);

    ok(
        &db,
        &[
            "txn",
            "add",
            "--account",
            "Checking",
            "--amount",
            "-1000",
            "--date",
            "2026-07-05",
            "--transfer-to",
            "Savings",
        ],
    );
    let accounts = ok(&db, &["account", "list"]);
    assert!(accounts.contains("Checking"));
    let checking_line = accounts.lines().find(|l| l.contains("Checking")).unwrap();
    assert!(checking_line.contains("2000.00"), "line: {checking_line}");
    let savings_line = accounts.lines().find(|l| l.contains("Savings")).unwrap();
    assert!(savings_line.contains("1000.00"), "line: {savings_line}");

    // The transfer must not touch any envelope or RTA.
    let report = ok(&db, &["report", "month", "2026-07"]);
    assert!(report.contains("Ready to Assign: 3000.00"), "{report}");

    // Deleting one leg cascades to the pair.
    let listing = ok(&db, &["txn", "list", "--account", "Checking"]);
    let transfer_id = id_of(&listing, "(transfer)");
    ok(&db, &["txn", "delete", &transfer_id]);
    let savings_listing = ok(&db, &["txn", "list", "--account", "Savings"]);
    assert!(
        !savings_listing.contains("(transfer)"),
        "pair leg should be tombstoned: {savings_listing}"
    );
}

#[test]
fn test_e2e_three_leg_split_and_edit() {
    let db = fresh_db("split.db");
    setup(&db);

    ok(
        &db,
        &[
            "txn",
            "add",
            "--account",
            "Checking",
            "--amount",
            "-60",
            "--date",
            "2026-07-10",
            "--payee",
            "Supermarket",
            "--split",
            "Groceries=-30",
            "--split",
            "Eating out=-20",
            "--split",
            "Fun=-10",
        ],
    );
    let report = ok(&db, &["report", "month", "2026-07"]);
    let grocery_line = report.lines().find(|l| l.contains("Groceries")).unwrap();
    assert!(grocery_line.contains("-30.00"), "line: {grocery_line}");
    let fun_line = report.lines().find(|l| l.contains("Fun")).unwrap();
    assert!(fun_line.contains("-10.00"), "line: {fun_line}");

    // Regression: account balances count the split PARENT only (legs are
    // categorization detail). Pre-fix, parent −60 and legs −60 double-counted
    // to −120; the correct net is −60 → 2940.00.
    let accounts = ok(&db, &["account", "list"]);
    let checking_line = accounts.lines().find(|l| l.contains("Checking")).unwrap();
    assert!(checking_line.contains("2940.00"), "line: {checking_line}");

    // A declared --amount that disagrees with the legs is rejected.
    let (_, stderr, success) = magpie(
        &db,
        &[
            "txn",
            "add",
            "--account",
            "Checking",
            "--amount",
            "-99",
            "--date",
            "2026-07-11",
            "--split",
            "Groceries=-30",
            "--split",
            "Fun=-20",
        ],
    );
    assert!(!success);
    assert!(stderr.contains("does not match split total"), "{stderr}");

    // Editing a leg re-validates the family sum.
    let listing = ok(&db, &["txn", "list", "--account", "Checking"]);
    let leg_id = id_of(&listing, "Fun");
    let (_, stderr, success) = magpie(&db, &["txn", "edit", &leg_id, "--amount", "-5"]);
    assert!(!success, "family-sum break must be rejected");
    assert!(stderr.contains("does not sum"), "{stderr}");
}

#[test]
fn test_e2e_reconcile_emits_adjustment() {
    let db = fresh_db("reconcile.db");
    setup(&db);

    ok(
        &db,
        &[
            "txn",
            "add",
            "--account",
            "Checking",
            "--amount",
            "-120.50",
            "--date",
            "2026-07-12",
            "--payee",
            "Kopitiam",
            "--category",
            "Eating out",
        ],
    );
    // Clear the income and the spend.
    let listing = ok(&db, &["txn", "list", "--account", "Checking"]);
    let income_id = id_of(&listing, "Employer");
    let spend_id = id_of(&listing, "Kopitiam");
    ok(&db, &["txn", "clear", &income_id]);
    ok(&db, &["txn", "clear", &spend_id]);

    // Statement says 2870.00 — 9.50 less than our cleared 2879.50.
    let out = ok(
        &db,
        &[
            "txn",
            "reconcile",
            "Checking",
            "--balance",
            "2870",
            "--date",
            "2026-07-31",
        ],
    );
    assert!(out.contains("Adjustment -9.50"), "{out}");

    let listing = ok(&db, &["txn", "list", "--account", "Checking"]);
    assert!(
        listing.contains("Reconciliation adjustment"),
        "adjustment transaction exists: {listing}"
    );
    // Everything cleared is now locked (R), nothing left merely cleared.
    let reconciled = listing.lines().filter(|l| l.contains(" R ")).count();
    assert_eq!(
        reconciled, 3,
        "income + spend + adjustment locked: {listing}"
    );

    // Re-reconciling at the same balance is a no-op (no new adjustment).
    let out = ok(
        &db,
        &[
            "txn",
            "reconcile",
            "Checking",
            "--balance",
            "2870",
            "--date",
            "2026-08-01",
        ],
    );
    assert!(!out.contains("Adjustment"), "{out}");
}
