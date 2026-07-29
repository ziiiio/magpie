//! HTTP routes for `/v1` (ARCHITECTURE § 7; wire detail in
//! docs/sync-protocol.md).

pub mod events;
pub mod snapshot;

use axum::http::{HeaderMap, StatusCode};

/// Bearer-token check (opaque single token v1, ADR 0005).
pub fn authorize(headers: &HeaderMap, expected: &str) -> Result<(), StatusCode> {
    let presented = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    match presented {
        Some(token) if token == expected => Ok(()),
        _ => Err(StatusCode::UNAUTHORIZED),
    }
}
