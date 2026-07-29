//! Sync protocol types (shared client/server) and the client-side sync state
//! machine (pending queue, push/pull, cursor tracking). No transport here —
//! transport lives in callers (CLI uses reqwest, server uses axum).

pub mod client;
pub mod protocol;

pub use client::{Incoming, Reconciler};
pub use protocol::{
    AssignedSeq, PullResponse, PushRequest, PushResponse, SnapshotBody, SnapshotResponse,
};
