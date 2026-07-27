//! Statement import pipeline: parse (CSV/OFX/QIF) -> normalize -> dedupe/match
//! -> categorize. Bank-specific adapters implement `StatementParser` and are
//! registered in `parsers/mod.rs`; see ARCHITECTURE.md § 8.
