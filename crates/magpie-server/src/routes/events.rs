//! `POST /v1/budgets/{id}/events` (push) and
//! `GET /v1/budgets/{id}/events?since_seq=N` (pull).

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use magpie_core::ids::BudgetId;
use magpie_store::EventLog;
use magpie_sync::{PullResponse, PushRequest, PushResponse};
use serde::Deserialize;
use uuid::Uuid;

use crate::{seq, AppState};

use super::authorize;

/// Push a batch of pending events; the server assigns `seq` idempotently.
pub async fn push(
    State(state): State<AppState>,
    Path(budget): Path<Uuid>,
    headers: HeaderMap,
    Json(request): Json<PushRequest>,
) -> Result<Json<PushResponse>, StatusCode> {
    authorize(&headers, &state.token)?;
    let budget = BudgetId(budget);
    if request.events.iter().any(|e| e.budget_id != budget) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let assigned = seq::ingest(state.log.pool(), budget, &request.events)
        .await
        .map_err(|err| {
            eprintln!("ingest failed: {err}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    Ok(Json(PushResponse { assigned }))
}

#[derive(Debug, Deserialize)]
pub struct PullParams {
    #[serde(default)]
    pub since_seq: u64,
}

/// Pull synced events with `seq > since_seq`, ascending.
pub async fn pull(
    State(state): State<AppState>,
    Path(budget): Path<Uuid>,
    headers: HeaderMap,
    Query(params): Query<PullParams>,
) -> Result<Json<PullResponse>, StatusCode> {
    authorize(&headers, &state.token)?;
    let events = state
        .log
        .read_since(BudgetId(budget), params.since_seq)
        .await
        .map_err(|err| {
            eprintln!("pull failed: {err}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    Ok(Json(PullResponse { events }))
}
