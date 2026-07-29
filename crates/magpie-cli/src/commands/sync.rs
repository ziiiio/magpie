//! `sync` command: one push/pull round against a magpie-server, plus
//! `budget join` support lives in budget.rs. Orchestrates the transport-free
//! state machine from magpie-sync over reqwest.

use clap::Args;
use magpie_core::ids::EventId;
use magpie_store::EventLog;
use magpie_sync::{PullResponse, PushRequest, PushResponse, Reconciler};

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

pub async fn run(args: SyncArgs, db_path: &std::path::Path) -> Result<(), CliError> {
    let mut client = Client::open(db_path).await?;
    let http = reqwest::Client::new();
    let base = format!(
        "{}/v1/budgets/{}/events",
        args.server.trim_end_matches('/'),
        client.budget
    );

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
        for assignment in response.assigned {
            client
                .log()
                .assign_seq(assignment.event_id, assignment.seq)
                .await
                .map_err(|e| CliError(e.to_string()))?;
        }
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
    client
        .set_meta(CURSOR_KEY, &incoming.cursor.to_string())
        .await?;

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
