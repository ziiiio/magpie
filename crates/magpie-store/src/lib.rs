//! Persistence: append-only event log + materialized read models, over SQLite
//! (clients) and Postgres (server). Two parallel forward-only migration sets
//! live in `migrations/sqlite` and `migrations/postgres` — change both or
//! neither (CLAUDE.md).

pub mod error;
pub mod event_log;

pub use error::StoreError;
pub use event_log::{EventLog, PostgresEventLog, SqliteEventLog};
