//! Persistence: append-only event log + materialized read models, over SQLite
//! (clients) and Postgres (server). Two parallel forward-only migration sets
//! live in `migrations/sqlite` and `migrations/postgres` — change both or
//! neither (CLAUDE.md).
