//! Magpie sync + API server: auth, per-budget event ingest with monotonic
//! `seq` assignment, snapshots (ARCHITECTURE § 7).
//!
//! Library shape so integration tests drive the [`router`] in-process via
//! `tower::ServiceExt::oneshot`; `main.rs` is a thin binary wrapper. Nothing
//! else in the workspace depends on this crate (CODEBASE_GUIDE dependency
//! rules).

pub mod routes;
pub mod seq;
pub mod snapshot;

use axum::routing::{get, post};
use axum::Router;
use magpie_store::PostgresEventLog;

/// Shared state for all routes.
#[derive(Clone)]
pub struct AppState {
    /// The event log (owns the pool).
    pub log: PostgresEventLog,
    /// The opaque bearer token every request must present.
    pub token: String,
}

/// Build the `/v1` router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(
            "/v1/budgets/{id}/events",
            post(routes::events::push).get(routes::events::pull),
        )
        .route(
            "/v1/budgets/{id}/snapshot",
            get(routes::snapshot::bootstrap),
        )
        .with_state(state)
}
