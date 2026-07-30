//! The staging model: what every parser produces and every later stage
//! (normalize, dedupe, categorize) refines. Staged transactions are not yet
//! ledger transactions — they have no ids, no account, no category.

use chrono::NaiveDate;
use magpie_core::money::Money;

/// One statement line, parsed but not yet in the ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedTransaction {
    /// Civil date as printed on the statement.
    pub date: NaiveDate,
    /// Payee exactly as the statement printed it.
    pub payee_raw: String,
    /// Cleaned payee (the normalize stage fills this; parsers set it equal
    /// to `payee_raw`).
    pub payee: String,
    /// Free-form memo, empty if the format has none.
    pub memo: String,
    /// Signed amount in minor units, ledger convention: negative = outflow.
    pub amount: Money,
    /// Bank-assigned unique id when the format provides one (OFX FITID);
    /// dedupe falls back to a content hash without it.
    pub external_id: Option<String>,
}

/// Why a statement failed to parse. Line numbers are 1-based and count
/// physical statement lines, header included.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ImportError {
    /// The statement has no header row / no data at all.
    #[error("statement is empty")]
    Empty,
    /// A column named by the mapping is missing from the header.
    #[error("column {0:?} not found in header")]
    MissingColumn(String),
    /// A row has fewer fields than the header.
    #[error("line {line}: expected {expected} fields, got {got}")]
    ShortRow {
        /// 1-based physical line.
        line: usize,
        /// Header width.
        expected: usize,
        /// Fields present.
        got: usize,
    },
    /// A date cell did not match the mapping's date format.
    #[error("line {line}: cannot parse date {value:?}")]
    Date {
        /// 1-based physical line.
        line: usize,
        /// The offending cell.
        value: String,
    },
    /// An amount cell was not a recognizable money value.
    #[error("line {line}: cannot parse amount {value:?}")]
    Amount {
        /// 1-based physical line.
        line: usize,
        /// The offending cell.
        value: String,
    },
    /// A quoted field was never closed.
    #[error("line {line}: unterminated quoted field")]
    UnterminatedQuote {
        /// 1-based physical line where the field started.
        line: usize,
    },
    /// Structurally invalid for the format (message is format-specific).
    #[error("line {line}: {message}")]
    Malformed {
        /// 1-based physical line.
        line: usize,
        /// What was wrong.
        message: String,
    },
}
