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
    }
}
