//! Statement import pipeline: parse (CSV/OFX/QIF) -> normalize -> dedupe/match
//! -> categorize. Bank-specific adapters implement `StatementParser` and are
//! registered in `parsers/mod.rs`; see ARCHITECTURE.md § 8.
//!
//! Every stage is a pure function over [`StagedTransaction`]s — no I/O, no
//! clock. Amounts are `Money` minor units from the moment a statement cell is
//! parsed (this crate never touches floats), and the ledger sign convention
//! (negative = outflow) is enforced by the parser's column mapping.

pub mod dedupe;
pub mod normalize;
pub mod parsers;
pub mod rules;
pub mod staging;

pub use dedupe::{Disposition, MATCH_WINDOW_DAYS};
pub use parsers::csv_generic::{AmountMapping, CsvMapping, CsvParser, DateFormat};
pub use parsers::ofx::OfxParser;
pub use parsers::qif::QifParser;
pub use parsers::{parser_for, StatementFormat, StatementParser};
pub use rules::RuleBook;
pub use staging::{ImportError, StagedTransaction};
