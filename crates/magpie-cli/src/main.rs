//! Magpie reference client / admin tooling — the v1 UI.
//!
//! One budget per SQLite file (`--db`). Every command replays state, applies
//! events through core validation, appends to the local event log (pending),
//! and projects read models — the exact pipeline sync reuses.

mod commands;
mod db;
mod format;

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use commands::account::AccountCmd;
use commands::allocate::{AssignArgs, MoveArgs, RtaCmd};
use commands::budget::{BudgetCmd, CategoryCmd, GroupCmd};
use commands::export::ExportArgs;
use commands::import::ImportArgs;
use commands::report::ReportCmd;
use commands::sync::SyncArgs;
use commands::txn::TxnCmd;

/// One rendered CLI error (message only; exit code 2).
#[derive(Debug)]
pub struct CliError(pub String);

#[derive(Debug, Parser)]
#[command(name = "magpie", about = "Local-first envelope budgeting")]
struct Cli {
    /// Path to the budget database file.
    #[arg(long, global = true, default_value = "magpie.db")]
    db: PathBuf,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Budget lifecycle and settings.
    #[command(subcommand)]
    Budget(BudgetCmd),
    /// Accounts.
    #[command(subcommand)]
    Account(AccountCmd),
    /// Category groups.
    #[command(subcommand)]
    Group(GroupCmd),
    /// Categories.
    #[command(subcommand)]
    Category(CategoryCmd),
    /// Transactions (add/edit/delete, splits, transfers, reconcile).
    #[command(subcommand)]
    Txn(TxnCmd),
    /// Set a category's assigned amount for a month (absolute).
    Assign(AssignArgs),
    /// Move assigned money between categories (never changes RTA).
    Move(MoveArgs),
    /// Ready to Assign.
    #[command(subcommand)]
    Rta(RtaCmd),
    /// Reports.
    #[command(subcommand)]
    Report(ReportCmd),
    /// One sync round against a magpie-server: push pending, pull new,
    /// rebuild.
    Sync(SyncArgs),
    /// Import a CSV statement into an account (parse, normalize, dedupe).
    Import(ImportArgs),
    /// Export the full event log (plus snapshot base, if any) as JSON.
    Export(ExportArgs),
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let cli = Cli::parse();
    let result = match cli.cmd {
        Cmd::Budget(cmd) => commands::budget::run_budget(cmd, &cli.db).await,
        Cmd::Account(cmd) => commands::account::run(cmd, &cli.db).await,
        Cmd::Group(cmd) => commands::budget::run_group(cmd, &cli.db).await,
        Cmd::Category(cmd) => commands::budget::run_category(cmd, &cli.db).await,
        Cmd::Txn(cmd) => commands::txn::run(cmd, &cli.db).await,
        Cmd::Assign(args) => commands::allocate::run_assign(args, &cli.db).await,
        Cmd::Move(args) => commands::allocate::run_move(args, &cli.db).await,
        Cmd::Rta(cmd) => commands::allocate::run_rta(cmd, &cli.db).await,
        Cmd::Report(cmd) => commands::report::run(cmd, &cli.db).await,
        Cmd::Sync(args) => commands::sync::run(args, &cli.db).await,
        Cmd::Import(args) => commands::import::run(args, &cli.db).await,
        Cmd::Export(args) => commands::export::run(args, &cli.db).await,
    };
    if let Err(CliError(message)) = result {
        eprintln!("magpie: {message}");
        std::process::exit(2);
    }
}
