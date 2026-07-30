//! One module per statement format, each implementing [`StatementParser`].
//! New bank formats: add a parser module + fixture here; nothing else should
//! need to change (CODEBASE_GUIDE).

pub mod csv_generic;

use crate::staging::{ImportError, StagedTransaction};

/// A statement format adapter: raw statement text in, staged transactions
/// out (raw payees, ledger sign convention — negative = outflow).
pub trait StatementParser {
    /// Parse the full statement. Order of the returned transactions follows
    /// the statement.
    ///
    /// # Errors
    /// [`ImportError`] naming the first offending line.
    fn parse(&self, input: &str) -> Result<Vec<StagedTransaction>, ImportError>;
}
