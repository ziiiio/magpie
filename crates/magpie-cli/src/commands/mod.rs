//! Subcommand groups (clap-derive), one file per group per CODEBASE_GUIDE
//! (group/category CRUD lives with budget structure in `budget.rs`).

pub mod account;
pub mod allocate;
pub mod budget;
pub mod export;
pub mod import;
pub mod report;
pub mod sync;
pub mod txn;

use magpie_core::entities::{Account, Category, CategoryGroup};
use magpie_core::state::BudgetState;

use crate::CliError;

/// Case-insensitive lookup of a live account by name.
pub fn find_account<'a>(state: &'a BudgetState, name: &str) -> Result<&'a Account, CliError> {
    let needle = name.to_lowercase();
    state
        .accounts
        .values()
        .find(|a| a.name.to_lowercase() == needle)
        .ok_or_else(|| CliError(format!("no account named {name:?}")))
}

/// Case-insensitive lookup of a category group by name.
pub fn find_group<'a>(state: &'a BudgetState, name: &str) -> Result<&'a CategoryGroup, CliError> {
    let needle = name.to_lowercase();
    state
        .category_groups
        .values()
        .find(|g| g.name.to_lowercase() == needle)
        .ok_or_else(|| CliError(format!("no category group named {name:?}")))
}

/// Case-insensitive lookup of a live category by name.
pub fn find_category<'a>(state: &'a BudgetState, name: &str) -> Result<&'a Category, CliError> {
    let needle = name.to_lowercase();
    state
        .categories
        .values()
        .filter(|record| !record.deleted)
        .map(|record| &record.category)
        .find(|c| c.name.to_lowercase() == needle)
        .ok_or_else(|| CliError(format!("no category named {name:?}")))
}
