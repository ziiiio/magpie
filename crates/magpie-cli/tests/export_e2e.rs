//! AC for ROADMAP task 6.3: `export` -> fresh `budget restore` -> identical
//! rebuild hashes. "Hash" is taken at full strength: the restored file's
//! event log is verbatim-identical, and a from-scratch lenient replay of
//! both logs serializes to byte-identical `BudgetState` JSON (BTreeMaps make
//! that canonical). CLI reports must agree too.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

use magpie_core::ids::BudgetId;
use magpie_store::rebuild::replay_lenient;
use magpie_store::{EventLog, SqliteEventLog};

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

/// Lenient full replay -> canonical JSON -> hash (and the JSON itself for a
/// readable diff on failure).
async fn rebuild_hash(db: &Path, budget: BudgetId) -> (u64, String) {
    let log = SqliteEventLog::open(db).await.expect("open log");
    let (state, skipped) = replay_lenient(&log, budget).await.expect("replay");
    assert!(skipped.is_empty(), "fixture log has no LWW losers");
    let json = serde_json::to_string(&state).expect("state encodes");
    let mut hasher = DefaultHasher::new();
    json.hash(&mut hasher);
    (hasher.finish(), json)
}

#[tokio::test]
async fn test_export_then_fresh_restore_rebuilds_identically() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("export_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let original = dir.join("original.db");
    let restored = dir.join("restored.db");

    // A budget exercising every event kind family: structure, inflow,
    // plain/categorized spends, a split, a transfer, an allocation, a
    // cleared txn, and a delete.
    magpie(
        &original,
        &[
            "budget",
            "create",
            "Exported",
            "--currency",
            "SGD",
            "--first-month",
            "2026-06",
        ],
    );
    magpie(&original, &["group", "add", "Everyday"]);
    magpie(
        &original,
        &["category", "add", "Food", "--group", "Everyday"],
    );
    magpie(
        &original,
        &["category", "add", "Fun", "--group", "Everyday"],
    );
    magpie(&original, &["account", "add", "DBS", "--kind", "checking"]);
    magpie(&original, &["account", "add", "Wallet", "--kind", "cash"]);
    magpie(
        &original,
        &[
            "txn",
            "add",
            "--account",
            "DBS",
            "--amount",
            "3000",
            "--date",
            "2026-06-01",
            "--payee",
            "Job",
            "--category",
            "Inflow: Ready to Assign",
        ],
    );
    magpie(
        &original,
        &[
            "txn",
            "add",
            "--account",
            "DBS",
            "--amount",
            "-120.50",
            "--date",
            "2026-06-05",
            "--payee",
            "Makan",
            "--category",
            "Food",
        ],
    );
    let doomed = magpie(
        &original,
        &[
            "txn",
            "add",
            "--account",
            "DBS",
            "--amount",
            "-9.99",
            "--date",
            "2026-06-06",
            "--payee",
            "Oops",
        ],
    );
    let doomed = doomed.trim().rsplit(' ').next().unwrap().to_owned();
    magpie(&original, &["txn", "delete", &doomed]);
    magpie(
        &original,
        &[
            "txn",
            "add",
            "--account",
            "DBS",
            "--date",
            "2026-06-10",
            "--payee",
            "Super",
            "--split",
            "Food=-80.00",
            "--split",
            "Fun=-20.00",
        ],
    );
    magpie(
        &original,
        &[
            "txn",
            "add",
            "--account",
            "DBS",
            "--amount",
            "-150",
            "--date",
            "2026-06-15",
            "--transfer-to",
            "Wallet",
        ],
    );
    magpie(&original, &["assign", "Food", "300", "--month", "2026-06"]);

    // Export, restore into a fresh file.
    let export = dir.join("export.json");
    let out = magpie(&original, &["export", "--out", export.to_str().unwrap()]);
    let events_exported: usize = out
        .split_whitespace()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .expect("export prints a count");
    magpie(&restored, &["budget", "restore", export.to_str().unwrap()]);

    // Same budget id, verbatim-identical logs.
    let budget_line = |db: &Path| {
        magpie(db, &["budget", "show"])
            .lines()
            .find_map(|l| l.strip_prefix("id ").map(str::to_owned))
            .expect("budget show prints the id")
    };
    assert_eq!(budget_line(&original), budget_line(&restored));
    let budget = BudgetId(budget_line(&original).trim().parse().unwrap());
    let log_a = SqliteEventLog::open(&original).await.unwrap();
    let log_b = SqliteEventLog::open(&restored).await.unwrap();
    let events_a = log_a.read_all(budget).await.unwrap();
    let events_b = log_b.read_all(budget).await.unwrap();
    assert_eq!(events_a.len(), events_exported);
    assert_eq!(events_a, events_b, "full fidelity: logs must be verbatim");

    // Identical rebuild hashes (and identical canonical state behind them).
    let (hash_a, json_a) = rebuild_hash(&original, budget).await;
    let (hash_b, json_b) = rebuild_hash(&restored, budget).await;
    assert_eq!(json_a, json_b, "rebuilt states must be byte-identical");
    assert_eq!(hash_a, hash_b, "rebuild hashes must match");

    // And everything user-visible agrees.
    for report in [
        vec!["report", "month", "2026-06"],
        vec!["report", "net-worth"],
        vec!["report", "spending"],
        vec!["report", "age"],
        vec!["txn", "list", "--account", "DBS"],
    ] {
        assert_eq!(
            magpie(&original, &report),
            magpie(&restored, &report),
            "{report:?} must render identically"
        );
    }
}
