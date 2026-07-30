//! `txn` subcommands: add/edit/delete, splits, transfers, cleared flow, and
//! account reconciliation. Amounts are parsed to integer cents at this
//! boundary; the core never sees anything else.

use chrono::NaiveDate;
use clap::{Subcommand, ValueEnum};
use magpie_core::entities::{ClearedStatus, Payee, Transaction};
use magpie_core::event::EventKind;
use magpie_core::ids::{CategoryId, PayeeId, TransactionId};
use magpie_core::money::Money;
use uuid::Uuid;

use super::{find_account, find_category};
use crate::db::Client;
use crate::format::{cents, parse_amount};
use crate::CliError;

/// Payee name used for reconciliation adjustments (ARCHITECTURE § 5).
pub const RECONCILE_PAYEE: &str = "Reconciliation adjustment";

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ClearedArg {
    Uncleared,
    Cleared,
    Reconciled,
}

impl From<ClearedArg> for ClearedStatus {
    fn from(arg: ClearedArg) -> ClearedStatus {
        match arg {
            ClearedArg::Uncleared => ClearedStatus::Uncleared,
            ClearedArg::Cleared => ClearedStatus::Cleared,
            ClearedArg::Reconciled => ClearedStatus::Reconciled,
        }
    }
}

/// `magpie txn ...`
#[derive(Debug, Subcommand)]
pub enum TxnCmd {
    /// Add a transaction: a plain (optionally categorized) one, a transfer
    /// (--transfer-to), or a split (repeated --split "Category=amount").
    Add {
        /// Account name.
        #[arg(long)]
        account: String,
        /// Amount like -12.50 (negative = outflow). Required except for
        /// splits, where it must equal the legs' sum when given.
        #[arg(long, allow_hyphen_values = true)]
        amount: Option<String>,
        /// Civil date (YYYY-MM-DD).
        #[arg(long)]
        date: String,
        /// Payee name (created on first use).
        #[arg(long)]
        payee: Option<String>,
        /// Category name (on-budget spends; the on-budget leg of a mixed
        /// transfer).
        #[arg(long)]
        category: Option<String>,
        /// Transfer counterparty account.
        #[arg(long)]
        transfer_to: Option<String>,
        /// Split leg as "Category=amount"; repeat for each leg.
        #[arg(long)]
        split: Vec<String>,
        /// Memo.
        #[arg(long, default_value = "")]
        memo: String,
    },
    /// List transactions of an account (newest first).
    List {
        /// Account name.
        #[arg(long)]
        account: String,
    },
    /// Edit a transaction by id prefix (full new values via flags).
    Edit {
        /// Transaction id (unique prefix ok).
        id: String,
        #[arg(long, allow_hyphen_values = true)]
        amount: Option<String>,
        #[arg(long)]
        date: Option<String>,
        #[arg(long)]
        memo: Option<String>,
        /// New category name, or "none" to uncategorize.
        #[arg(long)]
        category: Option<String>,
        #[arg(long, value_enum)]
        cleared: Option<ClearedArg>,
    },
    /// Delete a transaction (transfer pairs and split families cascade).
    Delete {
        /// Transaction id (unique prefix ok).
        id: String,
    },
    /// Mark a transaction cleared.
    Clear {
        /// Transaction id (unique prefix ok).
        id: String,
    },
    /// Reconcile an account against a statement's cleared balance: emits an
    /// adjustment transaction when needed and locks cleared → reconciled.
    Reconcile {
        /// Account name.
        account: String,
        /// Statement balance like 1234.56.
        #[arg(long, allow_hyphen_values = true)]
        balance: String,
        /// Adjustment date (YYYY-MM-DD).
        #[arg(long)]
        date: String,
    },
}

fn parse_date(input: &str) -> Result<NaiveDate, CliError> {
    input
        .parse()
        .map_err(|_| CliError(format!("cannot parse date {input:?} (expected YYYY-MM-DD)")))
}

fn parse_money(input: &str) -> Result<Money, CliError> {
    parse_amount(input).map_err(CliError)
}

/// The short id shown in listings: the LAST 8 hex chars. UUIDv7 ids are
/// time-ordered, so their front is a timestamp shared by every id in a
/// batch — only the random tail disambiguates.
pub fn short_id(id: TransactionId) -> String {
    let full = id.0.simple().to_string();
    full[full.len() - 8..].to_owned()
}

/// Resolve a transaction by unique id suffix among live transactions.
fn resolve_txn(client: &Client, suffix: &str) -> Result<Transaction, CliError> {
    let needle = suffix.to_lowercase().replace('-', "");
    let matches: Vec<&Transaction> = client
        .state
        .transactions
        .values()
        .filter(|r| !r.deleted)
        .map(|r| &r.transaction)
        .filter(|t| t.id.0.simple().to_string().ends_with(&needle))
        .collect();
    match matches.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(CliError(format!(
            "no transaction with id suffix {suffix:?}"
        ))),
        _ => Err(CliError(format!(
            "id suffix {suffix:?} is ambiguous ({} matches)",
            matches.len()
        ))),
    }
}

/// Find a live payee by name or plan its creation.
pub(crate) fn payee_or_create(client: &Client, name: &str, kinds: &mut Vec<EventKind>) -> PayeeId {
    let needle = name.to_lowercase();
    if let Some(payee) = client
        .state
        .payees
        .values()
        .filter(|r| !r.deleted)
        .map(|r| &r.payee)
        .find(|p| p.name.to_lowercase() == needle)
    {
        return payee.id;
    }
    let payee = Payee {
        id: PayeeId(Uuid::now_v7()),
        name: name.to_owned(),
        transfer_account_id: None,
    };
    let id = payee.id;
    kinds.push(EventKind::PayeeCreated { payee });
    id
}

fn base_txn(account: magpie_core::ids::AccountId, date: NaiveDate, memo: &str) -> Transaction {
    Transaction {
        id: TransactionId(Uuid::now_v7()),
        account_id: account,
        date,
        payee_id: None,
        category_id: None,
        amount: Money::ZERO,
        memo: memo.to_owned(),
        cleared: ClearedStatus::Uncleared,
        parent_id: None,
        transfer_pair_id: None,
        import_id: None,
    }
}

pub async fn run(cmd: TxnCmd, db_path: &std::path::Path) -> Result<(), CliError> {
    match cmd {
        TxnCmd::Add {
            account,
            amount,
            date,
            payee,
            category,
            transfer_to,
            split,
            memo,
        } => {
            let mut client = Client::open(db_path).await?;
            let date = parse_date(&date)?;
            let account_id = find_account(&client.state, &account)?.id;
            let mut kinds = Vec::new();
            let payee_id = payee
                .as_deref()
                .map(|name| payee_or_create(&client, name, &mut kinds));
            let category_id = category
                .as_deref()
                .map(|name| find_category(&client.state, name).map(|c| c.id))
                .transpose()?;

            if let Some(to) = transfer_to {
                if !split.is_empty() {
                    return Err(CliError("--split cannot combine with --transfer-to".into()));
                }
                let to_id = find_account(&client.state, &to)?.id;
                let amount = parse_money(
                    amount
                        .as_deref()
                        .ok_or_else(|| CliError("transfers need --amount".into()))?,
                )?;
                let mut leg_a = base_txn(account_id, date, &memo);
                leg_a.amount = amount;
                leg_a.payee_id = payee_id;
                leg_a.category_id = category_id;
                let mut leg_b = base_txn(to_id, date, &memo);
                leg_b.amount = amount.checked_neg().map_err(|e| CliError(e.to_string()))?;
                leg_a.transfer_pair_id = Some(leg_b.id);
                leg_b.transfer_pair_id = Some(leg_a.id);
                println!("Added transfer {}", short_id(leg_a.id));
                kinds.push(EventKind::TransactionCreated { transaction: leg_a });
                kinds.push(EventKind::TransactionCreated { transaction: leg_b });
            } else if !split.is_empty() {
                // Splits build bottom-up: legs first, then the parent.
                let parent_id = TransactionId(Uuid::now_v7());
                let mut total = Money::ZERO;
                for spec in &split {
                    let (cat_name, amt) = spec.split_once('=').ok_or_else(|| {
                        CliError(format!("--split expects \"Category=amount\", got {spec:?}"))
                    })?;
                    let leg_amount = parse_money(amt)?;
                    total = total
                        .checked_add(leg_amount)
                        .map_err(|e| CliError(e.to_string()))?;
                    let mut leg = base_txn(account_id, date, &memo);
                    leg.amount = leg_amount;
                    leg.category_id = Some(find_category(&client.state, cat_name.trim())?.id);
                    leg.payee_id = payee_id;
                    leg.parent_id = Some(parent_id);
                    kinds.push(EventKind::TransactionCreated { transaction: leg });
                }
                if let Some(declared) = amount.as_deref() {
                    let declared = parse_money(declared)?;
                    if declared != total {
                        return Err(CliError(format!(
                            "--amount {} does not match split total {}",
                            cents(declared),
                            cents(total)
                        )));
                    }
                }
                let mut parent = base_txn(account_id, date, &memo);
                parent.id = parent_id;
                parent.amount = total;
                parent.payee_id = payee_id;
                println!("Added split {}", short_id(parent_id));
                kinds.push(EventKind::TransactionCreated {
                    transaction: parent,
                });
            } else {
                let amount = parse_money(
                    amount
                        .as_deref()
                        .ok_or_else(|| CliError("transactions need --amount".into()))?,
                )?;
                let mut txn = base_txn(account_id, date, &memo);
                txn.amount = amount;
                txn.payee_id = payee_id;
                txn.category_id = category_id;
                println!("Added transaction {}", short_id(txn.id));
                kinds.push(EventKind::TransactionCreated { transaction: txn });
            }
            client.emit(kinds).await
        }
        TxnCmd::List { account } => {
            let client = Client::open(db_path).await?;
            let account_id = find_account(&client.state, &account)?.id;
            let mut txns: Vec<&Transaction> = client
                .state
                .transactions
                .values()
                .filter(|r| !r.deleted)
                .map(|r| &r.transaction)
                .filter(|t| t.account_id == account_id)
                .collect();
            txns.sort_by_key(|t| (std::cmp::Reverse(t.date), t.id));
            for t in txns {
                let payee = t
                    .payee_id
                    .and_then(|p| client.state.live_payee(p))
                    .map_or("", |p| p.name.as_str());
                let category = t
                    .category_id
                    .and_then(|c| client.state.live_category(c))
                    .map_or_else(
                        || {
                            if t.transfer_pair_id.is_some() {
                                "(transfer)".to_owned()
                            } else if client.state.live_legs(t.id).next().is_some() {
                                "(split)".to_owned()
                            } else {
                                String::new()
                            }
                        },
                        |c| c.name.clone(),
                    );
                let flag = match t.cleared {
                    ClearedStatus::Uncleared => " ",
                    ClearedStatus::Cleared => "c",
                    ClearedStatus::Reconciled => "R",
                };
                println!(
                    "{} {} {flag} {:<20} {:<20}{:>12}",
                    short_id(t.id),
                    t.date,
                    payee,
                    category,
                    cents(t.amount)
                );
            }
            Ok(())
        }
        TxnCmd::Edit {
            id,
            amount,
            date,
            memo,
            category,
            cleared,
        } => {
            let mut client = Client::open(db_path).await?;
            let mut txn = resolve_txn(&client, &id)?;
            if let Some(amount) = amount.as_deref() {
                txn.amount = parse_money(amount)?;
            }
            if let Some(date) = date.as_deref() {
                txn.date = parse_date(date)?;
            }
            if let Some(memo) = memo {
                txn.memo = memo;
            }
            if let Some(category) = category.as_deref() {
                txn.category_id = if category.eq_ignore_ascii_case("none") {
                    None
                } else {
                    Some(find_category(&client.state, category)?.id)
                };
            }
            if let Some(cleared) = cleared {
                txn.cleared = cleared.into();
            }
            client
                .emit(vec![EventKind::TransactionUpdated { transaction: txn }])
                .await?;
            println!("Updated {id}");
            Ok(())
        }
        TxnCmd::Delete { id } => {
            let mut client = Client::open(db_path).await?;
            let txn = resolve_txn(&client, &id)?;
            client
                .emit(vec![EventKind::TransactionDeleted {
                    transaction_id: txn.id,
                }])
                .await?;
            println!("Deleted {id}");
            Ok(())
        }
        TxnCmd::Clear { id } => {
            let mut client = Client::open(db_path).await?;
            let mut txn = resolve_txn(&client, &id)?;
            txn.cleared = ClearedStatus::Cleared;
            client
                .emit(vec![EventKind::TransactionUpdated { transaction: txn }])
                .await?;
            println!("Cleared {id}");
            Ok(())
        }
        TxnCmd::Reconcile {
            account,
            balance,
            date,
        } => {
            let mut client = Client::open(db_path).await?;
            let date = parse_date(&date)?;
            let target = parse_money(&balance)?;
            let account_id = find_account(&client.state, &account)?.id;
            let current = magpie_core::engine::account_balance(&client.state, account_id)
                .map_err(|e| CliError(e.to_string()))?
                .cleared;
            let mut kinds = Vec::new();
            let adjustment = target
                .checked_sub(current)
                .map_err(|e| CliError(e.to_string()))?;
            if adjustment != Money::ZERO {
                let payee_id = payee_or_create(&client, RECONCILE_PAYEE, &mut kinds);
                let inflow = client
                    .state
                    .categories
                    .values()
                    .filter(|r| !r.deleted)
                    .map(|r| &r.category)
                    .find(|c| matches!(c.kind, magpie_core::entities::CategoryKind::Inflow))
                    .map(|c| c.id);
                let on_budget = client.state.is_on_budget(account_id) == Some(true);
                let mut txn = base_txn(account_id, date, "Reconciliation adjustment");
                txn.amount = adjustment;
                txn.payee_id = Some(payee_id);
                // Adjustments route to Ready to Assign on budget accounts
                // (ARCHITECTURE § 5: category Inflow or a chosen category).
                txn.category_id = if on_budget { inflow } else { None };
                txn.cleared = ClearedStatus::Cleared;
                println!("Adjustment {} for {}", cents(adjustment), account);
                kinds.push(EventKind::TransactionCreated { transaction: txn });
            }
            // Lock every cleared transaction (incl. the adjustment).
            let mut probe = client.state.clone();
            for kind in &kinds {
                probe
                    .apply_kind(kind)
                    .map_err(|e| CliError(e.to_string()))?;
            }
            let to_lock: Vec<Transaction> = probe
                .transactions
                .values()
                .filter(|r| !r.deleted)
                .map(|r| &r.transaction)
                .filter(|t| t.account_id == account_id && t.cleared == ClearedStatus::Cleared)
                .cloned()
                .collect();
            let cat_id_of = |c: Option<CategoryId>| c; // keep full value semantics explicit
            for mut txn in to_lock {
                txn.cleared = ClearedStatus::Reconciled;
                txn.category_id = cat_id_of(txn.category_id);
                kinds.push(EventKind::TransactionUpdated { transaction: txn });
            }
            client.emit(kinds).await?;
            println!("Reconciled {account} at {}", cents(target));
            Ok(())
        }
    }
}
