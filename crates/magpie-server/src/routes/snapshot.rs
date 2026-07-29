//! `GET /v1/budgets/{id}/snapshot` — bootstrap: latest snapshot + tail.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use magpie_core::ids::BudgetId;
use magpie_store::EventLog;
use magpie_sync::{SnapshotBody, SnapshotResponse};
use uuid::Uuid;

use crate::{snapshot, AppState};

use super::authorize;

/// Serve the latest snapshot (compacting first when due) plus every event
/// past it; small budgets get no snapshot and the full event list.
pub async fn bootstrap(
    State(state): State<AppState>,
    Path(budget): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Json<SnapshotResponse>, StatusCode> {
    authorize(&headers, &state.token)?;
    let budget = BudgetId(budget);
    let internal = |err: magpie_store::StoreError| {
        eprintln!("snapshot bootstrap failed: {err}");
        StatusCode::INTERNAL_SERVER_ERROR
    };
    let snapshot = snapshot::ensure_current(&state.log, budget)
        .await
        .map_err(internal)?;
    let since = snapshot.as_ref().map_or(0, |s| s.seq);
    let events = state
        .log
        .read_since(budget, since)
        .await
        .map_err(internal)?;
    Ok(Json(SnapshotResponse {
        snapshot: snapshot.map(|s| SnapshotBody {
            seq: s.seq,
            state: s.state,
        }),
        events,
    }))
}
