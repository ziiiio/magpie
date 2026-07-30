//! `report` subcommands: presentation over `magpie_core::engine::queries`.

use clap::Subcommand;
use magpie_core::engine;
use magpie_core::month::Month;

use crate::db::Client;
use crate::format::cents;
use crate::CliError;

/// `magpie report ...`
#[derive(Debug, Subcommand)]
pub enum ReportCmd {
    /// Render one month's summary table.
    Month {
        /// Month to render (YYYY-MM).
        month: String,
    },
    /// Net worth (assets / liabilities / net) per month, all accounts
    /// including tracking.
    NetWorth {
        /// First month (YYYY-MM; default: first month with data).
        #[arg(long)]
        from: Option<String>,
        /// Last month (YYYY-MM; default: last month with data).
        #[arg(long)]
        to: Option<String>,
    },
    /// Age of Money: how old the cash you spend is (FIFO, in days).
    Age,
    /// Spending by category over a month range (most spent first).
    Spending {
        /// First month (YYYY-MM; default: first month with data).
        #[arg(long)]
        from: Option<String>,
        /// Last month (YYYY-MM; default: last month with data).
        #[arg(long)]
        to: Option<String>,
    },
}

fn parse_month(input: &str) -> Result<Month, CliError> {
    input
        .parse()
        .map_err(|e: magpie_core::CoreError| CliError(e.to_string()))
}

/// Resolve --from/--to against the budget's populated month range.
fn resolve_range(
    state: &magpie_core::state::BudgetState,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<(Month, Month), CliError> {
    let data_range = engine::month_range(state);
    let from = match from {
        Some(text) => parse_month(text)?,
        None => {
            data_range
                .ok_or_else(|| CliError("no data to report on".into()))?
                .0
        }
    };
    let to = match to {
        Some(text) => parse_month(text)?,
        None => {
            data_range
                .ok_or_else(|| CliError("no data to report on".into()))?
                .1
        }
    };
    if to < from {
        return Err(CliError(format!("--to {to} is before --from {from}")));
    }
    Ok((from, to))
}

pub async fn run(cmd: ReportCmd, db_path: &std::path::Path) -> Result<(), CliError> {
    match cmd {
        ReportCmd::Month { month } => {
            let month: Month = month
                .parse()
                .map_err(|e: magpie_core::CoreError| CliError(e.to_string()))?;
            let client = Client::open(db_path).await?;
            let summary =
                engine::month_summary(&client.state, month).map_err(|e| CliError(e.to_string()))?;

            match &client.state.settings {
                Some(settings) => println!(
                    "Budget: {} ({}) — {}",
                    settings.name, settings.currency, month
                ),
                None => println!("Budget — {month}"),
            }
            println!("Ready to Assign: {}", cents(summary.rta));
            println!();
            println!(
                "{:<34}{:>12}{:>12}{:>12}",
                "CATEGORY", "ASSIGNED", "ACTIVITY", "AVAILABLE"
            );
            let mut current_group = None;
            for row in &summary.rows {
                if current_group != Some(row.group_id) {
                    current_group = Some(row.group_id);
                    let name = client
                        .state
                        .category_groups
                        .get(&row.group_id)
                        .map_or("(unknown group)", |g| g.name.as_str());
                    println!("{name}");
                }
                println!(
                    "  {:<32}{:>12}{:>12}{:>12}",
                    row.name,
                    cents(row.assigned),
                    cents(row.activity),
                    cents(row.available)
                );
            }
            Ok(())
        }
        ReportCmd::NetWorth { from, to } => {
            let client = Client::open(db_path).await?;
            let (from, to) = resolve_range(&client.state, from.as_deref(), to.as_deref())?;
            let rows =
                engine::net_worth(&client.state, from, to).map_err(|e| CliError(e.to_string()))?;
            println!(
                "{:<10}{:>14}{:>14}{:>14}",
                "MONTH", "ASSETS", "LIABILITIES", "NET"
            );
            for row in rows {
                println!(
                    "{:<10}{:>14}{:>14}{:>14}",
                    row.month.to_string(),
                    cents(row.assets),
                    cents(row.liabilities),
                    cents(row.net)
                );
            }
            Ok(())
        }
        ReportCmd::Age => {
            let client = Client::open(db_path).await?;
            match engine::age_of_money(&client.state).map_err(|e| CliError(e.to_string()))? {
                Some(days) => println!("Age of Money: {days} days"),
                None => println!("Age of Money: n/a (no cash spending yet)"),
            }
            Ok(())
        }
        ReportCmd::Spending { from, to } => {
            let client = Client::open(db_path).await?;
            let (from, to) = resolve_range(&client.state, from.as_deref(), to.as_deref())?;
            let report =
                engine::spending(&client.state, from, to).map_err(|e| CliError(e.to_string()))?;
            println!("Spending {from}..{to}");
            println!("{:<34}{:>12}", "CATEGORY", "SPENT");
            for row in &report.rows {
                println!("{:<34}{:>12}", row.name, cents(row.spent));
            }
            println!("{:<34}{:>12}", "TOTAL", cents(report.total));
            Ok(())
        }
    }
}
