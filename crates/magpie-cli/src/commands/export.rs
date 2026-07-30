//! `export` command + the export file format: the FULL event log, verbatim
//! (ids, device ids, lamports, seqs, kinds), as JSON. Restoring
//! (`budget restore`) appends the same events into a fresh file, so a
//! rebuild there is byte-identical to a rebuild here — the log IS the
//! budget (ROADMAP 6.3).

use std::path::PathBuf;

use clap::Args;
use magpie_core::event::Event;
use magpie_core::ids::BudgetId;
use magpie_core::state::BudgetState;
use magpie_store::EventLog;
use serde::{Deserialize, Serialize};

use crate::db::Client;
use crate::CliError;

/// Format version stamped into every export.
pub const EXPORT_FORMAT: u32 = 1;

/// A snapshot carried inside an export (present when the exporting device
/// was itself bootstrapped from one and never held the pre-snapshot events).
#[derive(Debug, Serialize, Deserialize)]
pub struct ExportSnapshot {
    /// The last seq folded into `state`.
    pub seq: u64,
    /// The state at that point.
    pub state: BudgetState,
}

/// The export file.
#[derive(Debug, Serialize, Deserialize)]
pub struct ExportFile {
    /// Format version ([`EXPORT_FORMAT`]).
    pub magpie_export: u32,
    /// The budget the events belong to.
    pub budget_id: BudgetId,
    /// The exporting device's snapshot base, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<ExportSnapshot>,
    /// Every locally-held event in replay order — synced (with seq) and
    /// pending alike.
    pub events: Vec<Event>,
}

/// `magpie export ...`
#[derive(Debug, Args)]
pub struct ExportArgs {
    /// Output file (JSON).
    #[arg(long)]
    pub out: PathBuf,
}

pub async fn run(args: ExportArgs, db_path: &std::path::Path) -> Result<(), CliError> {
    let client = Client::open(db_path).await?;
    let events = client
        .log()
        .read_all(client.budget)
        .await
        .map_err(|e| CliError(e.to_string()))?;
    let count = events.len();
    let snapshot = client
        .latest_snapshot()
        .await?
        .map(|snapshot| ExportSnapshot {
            seq: snapshot.seq,
            state: snapshot.state,
        });
    let file = ExportFile {
        magpie_export: EXPORT_FORMAT,
        budget_id: client.budget,
        snapshot,
        events,
    };
    let json = serde_json::to_string_pretty(&file)
        .map_err(|e| CliError(format!("cannot encode export: {e}")))?;
    std::fs::write(&args.out, json)
        .map_err(|e| CliError(format!("cannot write {}: {e}", args.out.display())))?;
    println!("Exported {count} events to {}", args.out.display());
    Ok(())
}
