//! One module per statement format, each implementing [`StatementParser`].
//! New bank formats: add a parser module + fixture here; nothing else should
//! need to change (CODEBASE_GUIDE).

pub mod csv_generic;
pub mod ofx;
pub mod qif;

use crate::staging::{ImportError, StagedTransaction};

use csv_generic::{CsvMapping, CsvParser, DateFormat};
use ofx::OfxParser;
use qif::QifParser;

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

/// The registry: every format magpie can parse, with its configuration.
#[derive(Debug, Clone)]
pub enum StatementFormat {
    /// Generic CSV, layout described by the mapping.
    Csv(CsvMapping),
    /// OFX 1.x/2.x.
    Ofx,
    /// QIF with the given date field order.
    Qif(DateFormat),
}

/// Construct the parser for a format.
#[must_use]
pub fn parser_for(format: StatementFormat) -> Box<dyn StatementParser + Send + Sync> {
    match format {
        StatementFormat::Csv(mapping) => Box::new(CsvParser { mapping }),
        StatementFormat::Ofx => Box::new(OfxParser),
        StatementFormat::Qif(date_format) => Box::new(QifParser { date_format }),
    }
}
