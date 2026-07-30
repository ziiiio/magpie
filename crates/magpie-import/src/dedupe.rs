//! Dedupe/match stage (ARCHITECTURE § 8 stage 3): decide, per staged
//! transaction, whether it was already imported, matches a manually-entered
//! ledger transaction, or is new.
//!
//! Pure over its inputs: the caller supplies the target account's live
//! ledger transactions (parents and plain transactions — split legs live
//! inside their parent's total and must not be offered for matching).
//!
//! `import_id` scheme (ADR 0006, stable forever):
//! - `FITID:<bank id>` when the statement provides a unique id (OFX);
//! - `MAGPIE:<amount minor>:<ISO date>:<occurrence>` otherwise, where
//!   `occurrence` numbers identical (amount, date) lines within one
//!   statement — N genuine duplicates import as N transactions, and a
//!   re-import maps every line back to its exact id (full no-op).

use std::collections::{BTreeMap, BTreeSet};

use magpie_core::entities::Transaction;
use magpie_core::ids::TransactionId;

use crate::staging::StagedTransaction;

/// Days of date drift tolerated when matching a statement line to a
/// manually-entered transaction (banks post late).
pub const MATCH_WINDOW_DAYS: i64 = 3;

/// What to do with one staged transaction (same order as the input batch).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Disposition {
    /// A ledger transaction already carries this `import_id` — skip.
    AlreadyImported {
        /// The id both sides carry.
        import_id: String,
    },
    /// An unmatched ledger transaction (same account slice, equal amount,
    /// within ±[`MATCH_WINDOW_DAYS`]) is this statement line — link it by
    /// setting `import_id` on it instead of creating a duplicate.
    MatchExisting {
        /// The id to stamp onto the ledger transaction.
        import_id: String,
        /// The ledger transaction to link.
        transaction_id: TransactionId,
    },
    /// Nothing like it in the ledger — create a new uncleared transaction
    /// carrying `import_id`.
    CreateNew {
        /// The id the new transaction must carry.
        import_id: String,
    },
}

/// Compute the disposition of every staged transaction against the target
/// account's live ledger (pass parents and plain transactions only, no
/// split legs). Matching is deterministic: statement order, nearest date
/// first (tie: earlier ledger date, then ledger order), each ledger
/// transaction claimed at most once per batch.
#[must_use]
pub fn plan(staged: &[StagedTransaction], ledger: &[Transaction]) -> Vec<Disposition> {
    let imported: BTreeSet<&str> = ledger
        .iter()
        .filter_map(|txn| txn.import_id.as_deref())
        .collect();
    let mut claimed: BTreeSet<TransactionId> = BTreeSet::new();
    let mut occurrences: BTreeMap<(i64, chrono::NaiveDate), u32> = BTreeMap::new();

    staged
        .iter()
        .map(|line| {
            let occurrence = occurrences
                .entry((line.amount.0, line.date))
                .and_modify(|n| *n += 1)
                .or_insert(1);
            let import_id = import_id(line, *occurrence);
            if imported.contains(import_id.as_str()) {
                return Disposition::AlreadyImported { import_id };
            }
            let candidate = ledger
                .iter()
                .enumerate()
                .filter(|(_, txn)| {
                    txn.import_id.is_none()
                        && !claimed.contains(&txn.id)
                        && txn.amount == line.amount
                        && (txn.date - line.date).num_days().abs() <= MATCH_WINDOW_DAYS
                })
                .min_by_key(|(index, txn)| {
                    ((txn.date - line.date).num_days().abs(), txn.date, *index)
                });
            match candidate {
                Some((_, txn)) => {
                    claimed.insert(txn.id);
                    Disposition::MatchExisting {
                        import_id,
                        transaction_id: txn.id,
                    }
                }
                None => Disposition::CreateNew { import_id },
            }
        })
        .collect()
}

/// The stable import id of one statement line (ADR 0006).
#[must_use]
pub fn import_id(line: &StagedTransaction, occurrence: u32) -> String {
    match &line.external_id {
        Some(id) => format!("FITID:{id}"),
        None => format!("MAGPIE:{}:{}:{occurrence}", line.amount.0, line.date),
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use magpie_core::entities::{ClearedStatus, Transaction};
    use magpie_core::ids::{AccountId, TransactionId};
    use magpie_core::money::Money;
    use uuid::Uuid;

    use super::*;

    fn date(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 7, d).unwrap()
    }

    fn staged(day: u32, cents: i64) -> StagedTransaction {
        StagedTransaction {
            date: date(day),
            payee_raw: "X".into(),
            payee: "X".into(),
            memo: String::new(),
            amount: Money(cents),
            external_id: None,
        }
    }

    fn ledger_txn(id: u128, day: u32, cents: i64, import_id: Option<&str>) -> Transaction {
        Transaction {
            id: TransactionId(Uuid::from_u128(id)),
            account_id: AccountId(Uuid::from_u128(0xA)),
            date: date(day),
            payee_id: None,
            category_id: None,
            amount: Money(cents),
            memo: String::new(),
            cleared: ClearedStatus::Uncleared,
            parent_id: None,
            transfer_pair_id: None,
            import_id: import_id.map(str::to_owned),
        }
    }

    #[test]
    fn test_near_duplicates_match_intended_pairs() {
        // Two manual coffee purchases, same amount, two days apart; the
        // statement posts each a day late. Nearest-date must pair
        // 02→01 and 05→04 — never both onto one.
        let ledger = [ledger_txn(1, 1, -450, None), ledger_txn(2, 4, -450, None)];
        let batch = [staged(2, -450), staged(5, -450)];
        let plan = plan(&batch, &ledger);
        assert_eq!(
            plan,
            vec![
                Disposition::MatchExisting {
                    import_id: "MAGPIE:-450:2026-07-02:1".into(),
                    transaction_id: ledger[0].id,
                },
                Disposition::MatchExisting {
                    import_id: "MAGPIE:-450:2026-07-05:1".into(),
                    transaction_id: ledger[1].id,
                },
            ]
        );
    }

    #[test]
    fn test_already_imported_and_occurrence_numbering() {
        // Ledger holds the first of two identical statement lines from a
        // previous partial import; re-importing skips it, imports the twin.
        let ledger = [ledger_txn(1, 10, -900, Some("MAGPIE:-900:2026-07-10:1"))];
        let batch = [staged(10, -900), staged(10, -900)];
        let plan = plan(&batch, &ledger);
        assert_eq!(
            plan,
            vec![
                Disposition::AlreadyImported {
                    import_id: "MAGPIE:-900:2026-07-10:1".into(),
                },
                Disposition::CreateNew {
                    import_id: "MAGPIE:-900:2026-07-10:2".into(),
                },
            ]
        );
    }

    #[test]
    fn test_window_amount_and_claim_rules() {
        let ledger = [
            ledger_txn(1, 10, -500, None),            // 4 days off: outside window
            ledger_txn(2, 5, -501, None),             // wrong amount
            ledger_txn(3, 5, -500, Some("FITID:zz")), // already linked
        ];
        let plan = plan(&[staged(6, -500)], &ledger);
        assert_eq!(
            plan,
            vec![Disposition::CreateNew {
                import_id: "MAGPIE:-500:2026-07-06:1".into(),
            }]
        );
    }

    #[test]
    fn test_external_id_wins() {
        let mut line = staged(1, -100);
        line.external_id = Some("20260701-abc".into());
        assert_eq!(import_id(&line, 1), "FITID:20260701-abc");
    }
}
