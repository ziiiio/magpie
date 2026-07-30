//! AC for ROADMAP task 5.2: re-importing the same file is a full no-op, and
//! a statement with 2 near-duplicates matches exactly the intended manual
//! transactions (no duplicates created, `import_id` linkage persisted).

use std::path::{Path, PathBuf};
use std::process::Command;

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

#[test]
fn test_import_matches_near_duplicates_and_reimport_is_noop() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("import_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("budget.db");

    magpie(
        &db,
        &[
            "budget",
            "create",
            "Import",
            "--currency",
            "SGD",
            "--first-month",
            "2026-07",
        ],
    );
    magpie(&db, &["group", "add", "Everyday"]);
    magpie(&db, &["category", "add", "Coffee", "--group", "Everyday"]);
    magpie(&db, &["account", "add", "DBS", "--kind", "checking"]);

    // Two manually-entered near-duplicates: same amount, three days apart,
    // already categorized. The statement posts each one day later.
    for date in ["2026-07-01", "2026-07-04"] {
        magpie(
            &db,
            &[
                "txn",
                "add",
                "--account",
                "DBS",
                "--amount",
                "-4.50",
                "--date",
                date,
                "--payee",
                "Kopi Corner",
                "--category",
                "Coffee",
            ],
        );
    }

    let statement = dir.join("statement.csv");
    std::fs::write(
        &statement,
        "Date,Payee,Amount\n\
         2026-07-02,KOPI CORNER PTE XXXX-1111,-4.50\n\
         2026-07-05,KOPI CORNER PTE XXXX-1111,-4.50\n\
         2026-07-20,ACME SALARY,2500.00\n",
    )
    .unwrap();
    let statement = statement.to_str().unwrap().to_owned();

    // First import: the two -4.50 lines must MATCH the manual entries (one
    // each, nearest date), the salary line is new.
    let out = magpie(&db, &["import", "--account", "DBS", "--file", &statement]);
    assert_eq!(
        out.trim(),
        "Imported 1 new, matched 2, skipped 0 already-imported"
    );
    let list = magpie(&db, &["txn", "list", "--account", "DBS"]);
    assert_eq!(
        list.lines().count(),
        3,
        "2 manual + 1 imported, no duplicates:\n{list}"
    );
    assert!(list.contains("Acme Salary"), "payee normalized:\n{list}");

    let report_after_first = magpie(&db, &["report", "month", "2026-07"]);

    // Second import of the same file: full no-op.
    let out = magpie(&db, &["import", "--account", "DBS", "--file", &statement]);
    assert_eq!(
        out.trim(),
        "Imported 0 new, matched 0, skipped 3 already-imported"
    );
    assert_eq!(
        magpie(&db, &["txn", "list", "--account", "DBS"])
            .lines()
            .count(),
        3
    );
    assert_eq!(
        magpie(&db, &["report", "month", "2026-07"]),
        report_after_first,
        "re-import must not move any number"
    );

    // The matched manual entries kept their category (only import_id was
    // stamped on).
    let list = magpie(&db, &["txn", "list", "--account", "DBS"]);
    assert_eq!(
        list.matches("Coffee").count(),
        2,
        "matching must not clobber categories:\n{list}"
    );
}

/// AC for ROADMAP task 5.3 (rules half): a repeat payee learned from the
/// seeded ledger auto-categorizes new imported lines; QIF goes through the
/// same pipeline end to end.
#[test]
fn test_payee_rules_autocategorize_from_history() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("rules_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("budget.db");

    magpie(
        &db,
        &[
            "budget",
            "create",
            "Rules",
            "--currency",
            "SGD",
            "--first-month",
            "2026-07",
        ],
    );
    magpie(&db, &["group", "add", "Everyday"]);
    magpie(&db, &["category", "add", "Coffee", "--group", "Everyday"]);
    magpie(&db, &["account", "add", "DBS", "--kind", "checking"]);
    // Seeded history: this payee has always been Coffee.
    magpie(
        &db,
        &[
            "txn",
            "add",
            "--account",
            "DBS",
            "--amount",
            "-4.50",
            "--date",
            "2026-07-01",
            "--payee",
            "Kopi Corner",
            "--category",
            "Coffee",
        ],
    );

    // A new (unmatched: different amount) line for the same payee, via QIF.
    let statement = dir.join("statement.qif");
    std::fs::write(
        &statement,
        "!Type:Bank\nD20/07'26\nT-6.00\nPKOPI CORNER\n^\n",
    )
    .unwrap();
    let out = magpie(
        &db,
        &[
            "import",
            "--account",
            "DBS",
            "--file",
            statement.to_str().unwrap(),
            "--format",
            "qif",
            "--date-format",
            "dmy",
        ],
    );
    assert_eq!(
        out.trim(),
        "Imported 1 new, matched 0, skipped 0 already-imported"
    );

    let list = magpie(&db, &["txn", "list", "--account", "DBS"]);
    assert_eq!(
        list.matches("Coffee").count(),
        2,
        "imported line must inherit the learned category:\n{list}"
    );
    assert!(list.contains("-6.00"), "the new line landed:\n{list}");
}
