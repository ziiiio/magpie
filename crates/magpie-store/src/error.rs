//! `StoreError`: persistence-layer failures.

use thiserror::Error;

/// Errors from the persistence layer.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum StoreError {
    /// Underlying database failure.
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    /// Applying migrations failed.
    #[error("migration error: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),

    /// A stored `kind_json` no longer deserializes (schema drift is a
    /// frozen-schema violation, CLAUDE.md hard rule 4).
    #[error("corrupt event {event_id}: {source}")]
    CorruptEvent {
        /// The offending row's event id.
        event_id: uuid::Uuid,
        /// The JSON error.
        #[source]
        source: serde_json::Error,
    },

    /// A numeric column left the representable range (e.g. lamport/seq beyond
    /// i64 — the wire uses u64, the databases store i64).
    #[error("numeric value out of range for column {column}")]
    NumericRange {
        /// The column that overflowed.
        column: &'static str,
    },

    /// A stored UUID column failed to parse (SQLite stores them as TEXT).
    #[error("corrupt uuid in column {column}")]
    CorruptUuid {
        /// The column that failed to parse.
        column: &'static str,
    },

    /// The engine failed while computing derived read-model rows.
    #[error("projection error: {0}")]
    Projection(#[from] magpie_core::CoreError),
}
