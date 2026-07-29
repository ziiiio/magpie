//! Persistence: append-only event log + materialized read models, over SQLite
//! (clients) and Postgres (server). Two parallel forward-only migration sets
//! live in `migrations/sqlite` and `migrations/postgres` — change both or
//! neither (CLAUDE.md).

pub mod error;
pub mod event_log;
pub mod read_models;
pub mod rebuild;
pub mod snapshot;

pub use error::StoreError;
pub use event_log::{EventLog, PostgresEventLog, SqliteEventLog};
pub use read_models::{PostgresReadModels, SqliteReadModels};
pub use snapshot::{bootstrap, PostgresSnapshots, Snapshot, SqliteSnapshots};
