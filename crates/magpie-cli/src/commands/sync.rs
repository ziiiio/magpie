//! `sync` command: one push/pull round against a magpie-server, plus
//! `budget join` support lives in budget.rs. Orchestrates the transport-free
//! state machine from magpie-sync over reqwest.

use clap::Args;
use magpie_core::ids::EventId;
use magpie_store::EventLog;
use magpie_sync::{PullResponse, PushRequest, PushResponse, Reconciler, SnapshotResponse};

use crate::db::Client;
use crate::CliError;

/// `magpie sync ...`
#[derive(Debug, Args)]
pub struct SyncArgs {
    /// Server base URL, e.g. http://127.0.0.1:8080.
    #[arg(long)]
    pub server: String,
    /// Bearer token.
    #[arg(long)]
    pub token: String,
}

const CURSOR_KEY: &str = "sync_cursor";

/// Crash injection for the phase-4 exit-criteria test (kill -9 mid-sync at
/// any point → restart converges). Inert unless `MAGPIE_SYNC_CRASH_AT` names
/// this point; then the process dies exactly as a kill would — no cleanup.
fn crash_point(name: &str) {
    if std::env::var("MAGPIE_SYNC_CRASH_AT").is_ok_and(|at| at == name) {
        eprintln!("crash injection: dying at {name}");
        std::process::exit(9);
    }
}

pub async fn run(args: SyncArgs, db_path: &std::path::Path) -> Result<(), CliError> {
    let mut client = Client::open(db_path).await?;
    let http = reqwest::Client::new();
    let server = args.server.trim_end_matches('/');
    let base = format!("{}/v1/budgets/{}/events", server, client.budget);

    // 0. Fresh device (empty log, no cursor): bootstrap from the snapshot
    // endpoint — snapshot + tail instead of replaying the full history.
    let empty = client
        .log()
        .read_all(client.budget)
        .await
        .map_err(|e| CliError(e.to_string()))?
        .is_empty();
    if empty && client.meta(CURSOR_KEY).await?.is_none() {
        let url = format!("{}/v1/budgets/{}/snapshot", server, client.budget);
        let response = http
            .get(&url)
            .bearer_auth(&args.token)
            .send()
            .await
            .map_err(|e| CliError(format!("bootstrap failed: {e}")))?;
        if !response.status().is_success() {
            return Err(CliError(format!(
                "bootstrap failed: HTTP {}",
                response.status()
            )));
        }
        let response: SnapshotResponse = response
            .json()
            .await
            .map_err(|e| CliError(format!("bootstrap response: {e}")))?;
        let mut cursor = 0u64;
        if let Some(snapshot) = &response.snapshot {
            client
                .install_snapshot(snapshot.seq, &snapshot.state)
                .await?;
            cursor = snapshot.seq;
            println!("Bootstrapped from snapshot at seq {}", snapshot.seq);
        }
        cursor = response
            .events
            .iter()
            .filter_map(|event| event.seq)
            .fold(cursor, u64::max);
        if !response.events.is_empty() {
            client
                .log()
                .append(&response.events)
                .await
                .map_err(|e| CliError(e.to_string()))?;
        }
        crash_point("bootstrap-after-append");
        client.set_meta(CURSOR_KEY, &cursor.to_string()).await?;
    }

    // 1. Push the pending queue (lamport order) and record assignments.
    let pending = client
        .log()
        .pending(client.budget)
        .await
        .map_err(|e| CliError(e.to_string()))?;
    let pushed = pending.len();
    if !pending.is_empty() {
        let response = http
            .post(&base)
            .bearer_auth(&args.token)
            .json(&PushRequest { events: pending })
            .send()
            .await
            .map_err(|e| CliError(format!("push failed: {e}")))?;
        if !response.status().is_success() {
            return Err(CliError(format!("push failed: HTTP {}", response.status())));
        }
        let response: PushResponse = response
            .json()
            .await
            .map_err(|e| CliError(format!("push response: {e}")))?;
        crash_point("after-push");
        for (index, assignment) in response.assigned.into_iter().enumerate() {
            client
                .log()
                .assign_seq(assignment.event_id, assignment.seq)
                .await
                .map_err(|e| CliError(e.to_string()))?;
            if index == 0 {
                crash_point("mid-assign");
            }
        }
        crash_point("after-assign");
    }

    // 2. Pull since the persisted cursor and reconcile.
    let cursor: u64 = client
        .meta(CURSOR_KEY)
        .await?
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let known: Vec<EventId> = client
        .log()
        .read_all(client.budget)
        .await
        .map_err(|e| CliError(e.to_string()))?
        .into_iter()
        .map(|event| event.id)
        .collect();
    let mut reconciler = Reconciler::new(cursor, known);

    let response = http
        .get(format!("{base}?since_seq={}", reconciler.cursor()))
        .bearer_auth(&args.token)
        .send()
        .await
        .map_err(|e| CliError(format!("pull failed: {e}")))?;
    if !response.status().is_success() {
        return Err(CliError(format!("pull failed: HTTP {}", response.status())));
    }
    let response: PullResponse = response
        .json()
        .await
        .map_err(|e| CliError(format!("pull response: {e}")))?;
    let incoming = reconciler.incoming(response.events);
    let pulled = incoming.fresh.len();
    if !incoming.fresh.is_empty() {
        client
            .log()
            .append(&incoming.fresh)
            .await
            .map_err(|e| CliError(e.to_string()))?;
    }
    crash_point("after-append");
    client
        .set_meta(CURSOR_KEY, &incoming.cursor.to_string())
        .await?;
    crash_point("after-cursor");

    // 3. Refold leniently (LWW: seq order, deterministic skips) + rebuild
    // read models.
    let skipped = client.resync().await?;
    for skip in &skipped {
        eprintln!("sync: skipped event {skip}");
    }
    println!(
        "Synced: pushed {pushed}, pulled {pulled}, cursor {}",
        incoming.cursor
    );
    Ok(())
}
