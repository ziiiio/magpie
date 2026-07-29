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
use commands::budget::{BudgetCmd, CategoryCmd, GroupCmd};
use commands::report::ReportCmd;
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
    /// Reports.
    #[command(subcommand)]
    Report(ReportCmd),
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
        Cmd::Report(cmd) => commands::report::run(cmd, &cli.db).await,
    };
    if let Err(CliError(message)) = result {
        eprintln!("magpie: {message}");
        std::process::exit(2);
    }
}
