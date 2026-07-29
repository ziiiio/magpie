//! `account` subcommands.

use clap::{Subcommand, ValueEnum};
use magpie_core::entities::{Account, AccountKind, Category, CategoryGroup, CategoryKind};
use magpie_core::event::EventKind;
use magpie_core::ids::{AccountId, CategoryGroupId, CategoryId};
use uuid::Uuid;

use super::find_account;
use crate::db::Client;
use crate::format::cents;
use crate::CliError;

/// Group auto-created to hold credit-card payment categories.
pub const CC_GROUP: &str = "Credit Card Payments";

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum KindArg {
    Checking,
    Savings,
    Cash,
    CreditCard,
    Tracking,
}

impl From<KindArg> for AccountKind {
    fn from(kind: KindArg) -> AccountKind {
        match kind {
            KindArg::Checking => AccountKind::Checking,
            KindArg::Savings => AccountKind::Savings,
            KindArg::Cash => AccountKind::Cash,
            KindArg::CreditCard => AccountKind::CreditCard,
            KindArg::Tracking => AccountKind::Tracking,
        }
    }
}

/// `magpie account ...`
#[derive(Debug, Subcommand)]
pub enum AccountCmd {
    /// Add an account. Credit cards get their payment category (and the
    /// "Credit Card Payments" group, first time) automatically — lockstep
    /// pairing per ARCHITECTURE § 5.
    Add {
        /// Display name.
        name: String,
        /// Account kind.
        #[arg(long, value_enum)]
        kind: KindArg,
    },
    /// List accounts with working balances.
    List,
    /// Close an account (history kept).
    Close {
        /// Account name.
        name: String,
    },
}

pub async fn run(cmd: AccountCmd, db_path: &std::path::Path) -> Result<(), CliError> {
    match cmd {
        AccountCmd::Add { name, kind } => {
            let mut client = Client::open(db_path).await?;
            let kind = AccountKind::from(kind);
            let account = Account {
                id: AccountId(Uuid::now_v7()),
                name: name.clone(),
                kind,
                on_budget: kind != AccountKind::Tracking,
                closed: false,
            };
            let mut kinds = vec![EventKind::AccountCreated {
                account: account.clone(),
            }];
            if kind == AccountKind::CreditCard {
                let group_id = match client
                    .state
                    .category_groups
                    .values()
                    .find(|g| g.name == CC_GROUP)
                {
                    Some(group) => group.id,
                    None => {
                        let group = CategoryGroup {
                            id: CategoryGroupId(Uuid::now_v7()),
                            name: CC_GROUP.to_owned(),
                            sort_order: i32::MAX - 1,
                        };
                        let id = group.id;
                        kinds.push(EventKind::CategoryGroupCreated { group });
                        id
                    }
                };
                kinds.push(EventKind::CategoryCreated {
                    category: Category {
                        id: CategoryId(Uuid::now_v7()),
                        group_id,
                        name: format!("{name} Payment"),
                        hidden: false,
                        kind: CategoryKind::CreditCardPayment {
                            account_id: account.id,
                        },
                    },
                });
            }
            client.emit(kinds).await?;
            println!("Added account {name}");
            Ok(())
        }
        AccountCmd::List => {
            let client = Client::open(db_path).await?;
            let mut accounts: Vec<_> = client.state.accounts.values().collect();
            accounts.sort_by_key(|a| a.name.clone());
            for account in accounts {
                let balance = magpie_core::engine::account_balance(&client.state, account.id)
                    .and_then(|b| b.total())
                    .map_err(|e| CliError(e.to_string()))?;
                let flags = match (account.on_budget, account.closed) {
                    (_, true) => " [closed]",
                    (false, false) => " [off-budget]",
                    (true, false) => "",
                };
                println!("{:<30}{:>14}{flags}", account.name, cents(balance));
            }
            Ok(())
        }
        AccountCmd::Close { name } => {
            let mut client = Client::open(db_path).await?;
            let account_id = find_account(&client.state, &name)?.id;
            client
                .emit(vec![EventKind::AccountClosed { account_id }])
                .await?;
            println!("Closed account {name}");
            Ok(())
        }
    }
}
