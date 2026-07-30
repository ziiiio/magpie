//! `budget`, `group`, and `category` subcommands: budget structure CRUD.

use clap::Subcommand;
use magpie_core::entities::{Category, CategoryGroup, CategoryKind};
use magpie_core::event::EventKind;
use magpie_core::ids::{BudgetId, CategoryGroupId, CategoryId};
use magpie_core::month::Month;
use magpie_store::EventLog;
use uuid::Uuid;

use super::find_group;
use crate::db::Client;
use crate::CliError;

/// `magpie budget ...`
#[derive(Debug, Subcommand)]
pub enum BudgetCmd {
    /// Initialize a new budget in the database file.
    Create {
        /// Display name.
        name: String,
        /// ISO 4217 currency code (e.g. SGD).
        #[arg(long)]
        currency: String,
        /// First month (YYYY-MM).
        #[arg(long)]
        first_month: String,
    },
    /// Show budget settings.
    Show,
    /// Initialize this file as a second device for an existing budget
    /// (get the id from `budget show` on the first device); the first
    /// `sync` pulls the history.
    Join {
        /// The budget id to join.
        budget_id: String,
    },
    /// Restore a `magpie export` JSON file into this (fresh) database file.
    Restore {
        /// The export file.
        file: std::path::PathBuf,
    },
}

/// `magpie group ...`
#[derive(Debug, Subcommand)]
pub enum GroupCmd {
    /// Add a category group.
    Add {
        /// Display name.
        name: String,
        /// UI sort key.
        #[arg(long, default_value_t = 0)]
        sort: i32,
    },
    /// List category groups.
    List,
}

/// `magpie category ...`
#[derive(Debug, Subcommand)]
pub enum CategoryCmd {
    /// Add a standard category to a group.
    Add {
        /// Display name.
        name: String,
        /// Owning group (by name).
        #[arg(long)]
        group: String,
    },
    /// List categories by group.
    List,
}

/// Name of the auto-created internal group holding the Inflow category.
pub const INTERNAL_GROUP: &str = "Internal";
/// Name of the auto-created Ready-to-Assign inflow category.
pub const INFLOW_CATEGORY: &str = "Inflow: Ready to Assign";

pub async fn run_budget(cmd: BudgetCmd, db_path: &std::path::Path) -> Result<(), CliError> {
    match cmd {
        BudgetCmd::Create {
            name,
            currency,
            first_month,
        } => {
            let first_month: Month = first_month
                .parse()
                .map_err(|e: magpie_core::CoreError| CliError(e.to_string()))?;
            let mut client = Client::create(db_path).await?;
            let internal_group = CategoryGroup {
                id: CategoryGroupId(Uuid::now_v7()),
                name: INTERNAL_GROUP.to_owned(),
                sort_order: i32::MAX,
            };
            let inflow = Category {
                id: CategoryId(Uuid::now_v7()),
                group_id: internal_group.id,
                name: INFLOW_CATEGORY.to_owned(),
                hidden: false,
                kind: CategoryKind::Inflow,
            };
            client
                .emit(vec![
                    EventKind::BudgetSettingsUpdated {
                        name: name.clone(),
                        currency: currency.clone(),
                        first_month,
                    },
                    EventKind::CategoryGroupCreated {
                        group: internal_group,
                    },
                    EventKind::CategoryCreated { category: inflow },
                ])
                .await?;
            println!("Created budget {name} ({currency}), starting {first_month}");
            Ok(())
        }
        BudgetCmd::Show => {
            let client = Client::open(db_path).await?;
            match &client.state.settings {
                Some(settings) => {
                    println!(
                        "{} ({}), first month {}",
                        settings.name, settings.currency, settings.first_month
                    );
                }
                None => println!("(no budget settings)"),
            }
            println!("id {}", client.budget);
            Ok(())
        }
        BudgetCmd::Restore { file } => {
            let text = std::fs::read_to_string(&file)
                .map_err(|e| CliError(format!("cannot read {}: {e}", file.display())))?;
            let export: super::export::ExportFile = serde_json::from_str(&text)
                .map_err(|e| CliError(format!("{} is not a magpie export: {e}", file.display())))?;
            if export.magpie_export != super::export::EXPORT_FORMAT {
                return Err(CliError(format!(
                    "unsupported export format {} (this build reads {})",
                    export.magpie_export,
                    super::export::EXPORT_FORMAT
                )));
            }
            let mut client = Client::join(db_path, export.budget_id).await?;
            let mut cursor = 0u64;
            if let Some(snapshot) = &export.snapshot {
                client
                    .install_snapshot(snapshot.seq, &snapshot.state)
                    .await?;
                cursor = snapshot.seq;
            }
            cursor = export
                .events
                .iter()
                .filter_map(|event| event.seq)
                .fold(cursor, u64::max);
            let count = export.events.len();
            if !export.events.is_empty() {
                client
                    .log()
                    .append(&export.events)
                    .await
                    .map_err(|e| CliError(e.to_string()))?;
            }
            client.set_meta("sync_cursor", &cursor.to_string()).await?;
            let skipped = client.resync().await?;
            for skip in &skipped {
                eprintln!("restore: skipped event {skip}");
            }
            println!(
                "Restored budget {} ({count} events) into {}",
                export.budget_id,
                db_path.display()
            );
            Ok(())
        }
        BudgetCmd::Join { budget_id } => {
            let budget = BudgetId(
                budget_id
                    .parse()
                    .map_err(|_| CliError(format!("cannot parse budget id {budget_id:?}")))?,
            );
            Client::join(db_path, budget).await?;
            println!("Joined budget {budget}; run `magpie sync` to pull it");
            Ok(())
        }
    }
}

pub async fn run_group(cmd: GroupCmd, db_path: &std::path::Path) -> Result<(), CliError> {
    match cmd {
        GroupCmd::Add { name, sort } => {
            let mut client = Client::open(db_path).await?;
            let group = CategoryGroup {
                id: CategoryGroupId(Uuid::now_v7()),
                name: name.clone(),
                sort_order: sort,
            };
            client
                .emit(vec![EventKind::CategoryGroupCreated { group }])
                .await?;
            println!("Added group {name}");
            Ok(())
        }
        GroupCmd::List => {
            let client = Client::open(db_path).await?;
            let mut groups: Vec<_> = client.state.category_groups.values().collect();
            groups.sort_by_key(|g| (g.sort_order, g.name.clone()));
            for group in groups {
                println!("{} (sort {})", group.name, group.sort_order);
            }
            Ok(())
        }
    }
}

pub async fn run_category(cmd: CategoryCmd, db_path: &std::path::Path) -> Result<(), CliError> {
    match cmd {
        CategoryCmd::Add { name, group } => {
            let mut client = Client::open(db_path).await?;
            let group_id = find_group(&client.state, &group)?.id;
            let category = Category {
                id: CategoryId(Uuid::now_v7()),
                group_id,
                name: name.clone(),
                hidden: false,
                kind: CategoryKind::Standard,
            };
            client
                .emit(vec![EventKind::CategoryCreated { category }])
                .await?;
            println!("Added category {name} to {group}");
            Ok(())
        }
        CategoryCmd::List => {
            let client = Client::open(db_path).await?;
            let mut groups: Vec<_> = client.state.category_groups.values().collect();
            groups.sort_by_key(|g| (g.sort_order, g.name.clone()));
            for group in groups {
                println!("{}", group.name);
                let mut cats: Vec<_> = client
                    .state
                    .categories
                    .values()
                    .filter(|r| !r.deleted && r.category.group_id == group.id)
                    .map(|r| &r.category)
                    .collect();
                cats.sort_by_key(|c| c.name.clone());
                for cat in cats {
                    let marker = match cat.kind {
                        CategoryKind::Standard => "",
                        CategoryKind::Inflow => " [inflow]",
                        CategoryKind::CreditCardPayment { .. } => " [card payment]",
                    };
                    println!("  {}{marker}", cat.name);
                }
            }
            Ok(())
        }
    }
}
