//! `CoreError` — the error type of `magpie-core`.
//!
//! Core never panics on invalid input; validation errors are values
//! (CODEBASE_GUIDE.md conventions). Variants are added as the domain grows.

use thiserror::Error;

/// Errors produced by the pure domain core.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum CoreError {
    /// A money computation overflowed `i64` minor units.
    #[error("money arithmetic overflowed i64 minor units")]
    MoneyOverflow,

    /// A month number outside `1..=12` was supplied.
    #[error("invalid month {year:04}-{month:02}: month must be 1..=12")]
    InvalidMonth {
        /// The year component as supplied.
        year: u16,
        /// The rejected month component.
        month: u8,
    },

    /// A string did not parse as `YYYY-MM`.
    #[error("cannot parse {0:?} as a month (expected YYYY-MM)")]
    UnparsableMonth(String),
}
