//! AC for ROADMAP task 4.1: concurrent pushes from two simulated devices
//! interleave with no seq gaps or duplicates; a replayed push is a no-op.
//! Runs against the dev Postgres, driving the router in-process.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use magpie_core::event::{Event, EventKind};
use magpie_core::ids::{BudgetId, CategoryId, DeviceId, EventId};
use magpie_core::money::Money;
use magpie_core::month::Month;
use magpie_server::{router, AppState};
use magpie_store::PostgresEventLog;
use magpie_sync::{PullResponse, PushRequest, PushResponse};
use tower::ServiceExt;
use uuid::Uuid;

const TOKEN: &str = "test-token-1";

fn dev_postgres_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://magpie:magpie@localhost:5433/magpie".to_owned())
}

async fn app() -> axum::Router {
    let log = PostgresEventLog::connect(&dev_postgres_url())
        .await
        .expect("dev postgres reachable (docker compose up -d db)");
    router(AppState {
        log,
        token: TOKEN.to_owned(),
    })
}

fn event(budget: BudgetId, device: DeviceId, lamport: u64) -> Event {
    Event {
        id: EventId(Uuid::new_v4()),
        budget_id: budget,
        device_id: device,
        lamport,
        seq: None,
        kind: EventKind::AllocationSet {
            category_id: CategoryId(Uuid::from_u128(0xCA7)),
            month: Month::new(2026, 7).unwrap(),
            assigned: Money(i64::try_from(lamport).unwrap()),
        },
    }
}

fn push_request(budget: BudgetId, events: &[Event], token: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(format!("/v1/budgets/{}/events", budget.0))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(
            serde_json::to_vec(&PushRequest {
                events: events.to_vec(),
            })
            .unwrap(),
        ))
        .unwrap()
}

async fn body_json<T: serde::de::DeserializeOwned>(response: axum::response::Response) -> T {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn test_bad_token_is_401() {
    let app = app().await;
    let budget = BudgetId(Uuid::new_v4());
    let device = DeviceId(Uuid::new_v4());
    let response = app
        .oneshot(push_request(budget, &[event(budget, device, 1)], "wrong"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_concurrent_pushes_no_gaps_no_dupes() {
    let app = app().await;
    let budget = BudgetId(Uuid::new_v4());
    let device_a = DeviceId(Uuid::new_v4());
    let device_b = DeviceId(Uuid::new_v4());

    // Two devices, four concurrent batches each, 25 events per batch.
    let mut handles = Vec::new();
    for batch in 0..4u64 {
        for device in [device_a, device_b] {
            let app = app.clone();
            let events: Vec<Event> = (0..25)
                .map(|i| event(budget, device, batch * 25 + i + 1))
                .collect();
            handles.push(tokio::spawn(async move {
                let response = app
                    .oneshot(push_request(budget, &events, TOKEN))
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                body_json::<PushResponse>(response).await
            }));
        }
    }
    let mut all_seqs = Vec::new();
    for handle in handles {
        let response = handle.await.unwrap();
        assert_eq!(response.assigned.len(), 25);
        all_seqs.extend(response.assigned.iter().map(|a| a.seq));
    }

    // 200 assignments: unique and contiguous 1..=200.
    all_seqs.sort_unstable();
    let expected: Vec<u64> = (1..=200).collect();
    assert_eq!(all_seqs, expected, "gaps or duplicates in seq assignment");

    // Pull sees them all, in order.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/v1/budgets/{}/events?since_seq=0", budget.0))
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let pulled: PullResponse = body_json(response).await;
    assert_eq!(pulled.events.len(), 200);
    let seqs: Vec<u64> = pulled.events.iter().map(|e| e.seq.unwrap()).collect();
    assert_eq!(seqs, expected);
}

#[tokio::test]
async fn test_replayed_push_is_noop() {
    let app = app().await;
    let budget = BudgetId(Uuid::new_v4());
    let device = DeviceId(Uuid::new_v4());
    let events: Vec<Event> = (1..=10).map(|i| event(budget, device, i)).collect();

    let first: PushResponse = body_json(
        app.clone()
            .oneshot(push_request(budget, &events, TOKEN))
            .await
            .unwrap(),
    )
    .await;

    // Replay the identical batch (e.g. the client crashed before recording
    // the assignments).
    let second: PushResponse = body_json(
        app.clone()
            .oneshot(push_request(budget, &events, TOKEN))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(first, second, "replay must return the original assignments");

    // And no extra rows: pull still sees exactly 10.
    let pulled: PullResponse = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/v1/budgets/{}/events?since_seq=0", budget.0))
                    .header("authorization", format!("Bearer {TOKEN}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(pulled.events.len(), 10);

    // Cross-budget events are rejected outright.
    let stray = event(BudgetId(Uuid::new_v4()), device, 99);
    let response = app
        .oneshot(push_request(budget, &[stray], TOKEN))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
