//! Request/response types for `/v1` (shared by client and server;
//! ARCHITECTURE § 7, wire detail in docs/sync-protocol.md).

use magpie_core::event::Event;
use magpie_core::ids::EventId;
use serde::{Deserialize, Serialize};

/// `POST /v1/budgets/{id}/events` body: the client's pending events, in
/// lamport order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushRequest {
    /// Events to ingest. `seq` is ignored server-side (assigned on ingest).
    pub events: Vec<Event>,
}

/// One server assignment: the event now has this seq.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignedSeq {
    /// The event (idempotency key).
    pub event_id: EventId,
    /// The per-budget monotonic sequence number.
    pub seq: u64,
}

/// `POST` response: an assignment per pushed event (idempotent: replays get
/// the original assignments back).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushResponse {
    /// Assignments in the same order as the request's events.
    pub assigned: Vec<AssignedSeq>,
}

/// `GET /v1/budgets/{id}/events?since_seq=N` response: synced events with
/// `seq > N`, ascending.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullResponse {
    /// The events.
    pub events: Vec<Event>,
}
