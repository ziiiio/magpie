//! Request/response types for `/v1` (shared by client and server;
//! ARCHITECTURE § 7, wire detail in docs/sync-protocol.md).

use magpie_core::event::Event;
use magpie_core::ids::EventId;
use magpie_core::state::BudgetState;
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

/// The snapshot half of a bootstrap: the folded state as of `seq`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotBody {
    /// The last server seq folded into `state`.
    pub seq: u64,
    /// The full budget state at that point (LWW losers already skipped,
    /// same fold every client performs).
    pub state: BudgetState,
}

/// `GET /v1/budgets/{id}/snapshot` response: latest snapshot (if the budget
/// is big enough to have one) plus every event past it. A fresh device
/// stores the snapshot and appends the tail instead of replaying the full
/// log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotResponse {
    /// The snapshot, absent for small budgets (bootstrap = plain full pull).
    pub snapshot: Option<SnapshotBody>,
    /// Synced events with `seq >` the snapshot's (or all events when no
    /// snapshot exists), ascending.
    pub events: Vec<Event>,
}
