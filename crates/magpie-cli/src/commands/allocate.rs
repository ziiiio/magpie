//! Allocation UX: `assign`, `move`, `rta`, and month-range navigation.
//!
//! `AllocationSet` is absolute, not a delta (CLAUDE.md "things agents get
//! wrong"): `assign` SETS a category's month assignment; `move` emits two
//! absolute sets in one atomic batch and can never change Ready to Assign.

use clap::Subcommand;
use magpie_core::engine;
use magpie_core::event::EventKind;
use magpie_core::money::Money;
use magpie_core::month::Month;
use magpie_core::state::AllocationKey;

use super::find_category;
use crate::db::Client;
use crate::format::{cents, parse_amount};
use crate::CliError;

/// `magpie assign ...` — set a category's assigned amount for a month.
#[derive(Debug, clap::Args)]
pub struct AssignArgs {
    /// Category name.
    pub category: String,
    /// New ABSOLUTE assigned amount (e.g. 500.00).
    pub amount: String,
    /// Month (YYYY-MM).
    #[arg(long)]
    pub month: String,
}

/// `magpie move ...` — move assigned money between categories.
#[derive(Debug, clap::Args)]
pub struct MoveArgs {
    /// Source category.
    pub from: String,
    /// Destination category.
    pub to: String,
    /// Amount to move (positive, e.g. 200.00).
    pub amount: String,
    /// Month (YYYY-MM).
    #[arg(long)]
    pub month: String,
}

/// `magpie rta ...` — Ready to Assign queries.
#[derive(Debug, Subcommand)]
pub enum RtaCmd {
    /// RTA for one month.
    Show {
        /// Month (YYYY-MM).
        month: String,
    },
    /// RTA for every month in the budget's data range (month navigation).
    Months,
}

fn parse_month(input: &str) -> Result<Month, CliError> {
    input
        .parse()
        .map_err(|e: magpie_core::CoreError| CliError(e.to_string()))
}

fn assigned_now(client: &Client, category: magpie_core::ids::CategoryId, month: Month) -> Money {
    client
        .state
        .allocations
        .get(&AllocationKey {
            category_id: category,
            month,
        })
        .copied()
        .unwrap_or(Money::ZERO)
}

pub async fn run_assign(args: AssignArgs, db_path: &std::path::Path) -> Result<(), CliError> {
    let mut client = Client::open(db_path).await?;
    let month = parse_month(&args.month)?;
    let amount = parse_amount(&args.amount).map_err(CliError)?;
    let category = find_category(&client.state, &args.category)?.id;
    let before = assigned_now(&client, category, month);
    client
        .emit(vec![EventKind::AllocationSet {
            category_id: category,
            month,
            assigned: amount,
        }])
        .await?;
    let rta = engine::rta(&client.state, month).map_err(|e| CliError(e.to_string()))?;
    println!(
        "Assigned {} to {} for {month} (was {}); Ready to Assign: {}",
        cents(amount),
        args.category,
        cents(before),
        cents(rta)
    );
    Ok(())
}

pub async fn run_move(args: MoveArgs, db_path: &std::path::Path) -> Result<(), CliError> {
    let mut client = Client::open(db_path).await?;
    let month = parse_month(&args.month)?;
    let amount = parse_amount(&args.amount).map_err(CliError)?;
    if amount <= Money::ZERO {
        return Err(CliError("move amount must be positive".into()));
    }
    let from = find_category(&client.state, &args.from)?.id;
    let to = find_category(&client.state, &args.to)?.id;
    if from == to {
        return Err(CliError("cannot move within the same category".into()));
    }
    let from_now = assigned_now(&client, from, month);
    let to_now = assigned_now(&client, to, month);
    let from_new = from_now
        .checked_sub(amount)
        .map_err(|e| CliError(e.to_string()))?;
    if from_new.is_negative() {
        return Err(CliError(format!(
            "cannot move {} out of {}: only {} assigned in {month}",
            cents(amount),
            args.from,
            cents(from_now)
        )));
    }
    let to_new = to_now
        .checked_add(amount)
        .map_err(|e| CliError(e.to_string()))?;
    // Two ABSOLUTE sets, one atomic batch (ARCHITECTURE § 4).
    client
        .emit(vec![
            EventKind::AllocationSet {
                category_id: from,
                month,
                assigned: from_new,
            },
            EventKind::AllocationSet {
                category_id: to,
                month,
                assigned: to_new,
            },
        ])
        .await?;
    println!(
        "Moved {} from {} to {} in {month}",
        cents(amount),
        args.from,
        args.to
    );
    Ok(())
}

pub async fn run_rta(cmd: RtaCmd, db_path: &std::path::Path) -> Result<(), CliError> {
    let client = Client::open(db_path).await?;
    match cmd {
        RtaCmd::Show { month } => {
            let month = parse_month(&month)?;
            let rta = engine::rta(&client.state, month).map_err(|e| CliError(e.to_string()))?;
            println!("{}", cents(rta));
            Ok(())
        }
        RtaCmd::Months => {
            let Some((first, last)) = engine::month_range(&client.state) else {
                println!("(no data)");
                return Ok(());
            };
            for month in first.range_inclusive(last) {
                let rta = engine::rta(&client.state, month).map_err(|e| CliError(e.to_string()))?;
                println!("{month}  {}", cents(rta));
            }
            Ok(())
        }
    }
}
