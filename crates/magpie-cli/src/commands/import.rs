//! `import` command: parse a statement (CSV with column-mapping flags, OFX,
//! or QIF), normalize payees, dedupe/match against the account's ledger, and
//! categorize via payee rules learned from history — the full ARCHITECTURE
//! § 8 pipeline. New lines land as uncleared transactions carrying
//! `import_id`, matched lines get `import_id` stamped on, previously
//! imported lines are skipped.

use std::path::PathBuf;

use clap::{Args, ValueEnum};
use magpie_core::entities::{ClearedStatus, Transaction};
use magpie_core::event::EventKind;
use magpie_core::ids::TransactionId;
use magpie_import::{
    dedupe, normalize, parser_for, AmountMapping, CsvMapping, DateFormat, Disposition, RuleBook,
    StatementFormat,
};
use uuid::Uuid;

use super::{find_account, txn::payee_or_create};
use crate::db::Client;
use crate::CliError;

/// `--format` values.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum FormatArg {
    /// Generic CSV (column flags apply).
    Csv,
    /// OFX 1.x/2.x (column flags ignored; FITIDs drive dedupe).
    Ofx,
    /// QIF (column flags ignored; --date-format still applies).
    Qif,
}

/// `--date-format` values.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum DateFormatArg {
    /// 2026-07-30.
    Iso,
    /// 30/07/2026.
    Dmy,
    /// 07/30/2026.
    Mdy,
}

impl From<DateFormatArg> for DateFormat {
    fn from(arg: DateFormatArg) -> DateFormat {
        match arg {
            DateFormatArg::Iso => DateFormat::YearMonthDay,
            DateFormatArg::Dmy => DateFormat::DayMonthYear,
            DateFormatArg::Mdy => DateFormat::MonthDayYear,
        }
    }
}

/// `magpie import ...` — generic CSV, layout described by flags.
#[derive(Debug, Args)]
pub struct ImportArgs {
    /// Account to import into.
    #[arg(long)]
    pub account: String,
    /// Statement file.
    #[arg(long)]
    pub file: PathBuf,
    /// Statement format.
    #[arg(long, value_enum, default_value_t = FormatArg::Csv)]
    pub format: FormatArg,
    /// Date column name.
    #[arg(long, default_value = "Date")]
    pub date_col: String,
    /// Date field order.
    #[arg(long, value_enum, default_value_t = DateFormatArg::Iso)]
    pub date_format: DateFormatArg,
    /// Payee/description column name.
    #[arg(long, default_value = "Payee")]
    pub payee_col: String,
    /// Memo column name.
    #[arg(long)]
    pub memo_col: Option<String>,
    /// Signed amount column (default "Amount" when no debit/credit pair).
    #[arg(long, conflicts_with_all = ["debit_col", "credit_col"])]
    pub amount_col: Option<String>,
    /// Flip the sign of every amount (banks that print outflows positive).
    #[arg(long, conflicts_with_all = ["debit_col", "credit_col"])]
    pub negate: bool,
    /// Unsigned outflow column (with --credit-col).
    #[arg(long, requires = "credit_col")]
    pub debit_col: Option<String>,
    /// Unsigned inflow column (with --debit-col).
    #[arg(long, requires = "debit_col")]
    pub credit_col: Option<String>,
    /// Field delimiter.
    #[arg(long, default_value_t = ',')]
    pub delimiter: char,
}

pub async fn run(args: ImportArgs, db_path: &std::path::Path) -> Result<(), CliError> {
    let text = std::fs::read_to_string(&args.file)
        .map_err(|e| CliError(format!("cannot read {}: {e}", args.file.display())))?;
    let format = match args.format {
        FormatArg::Ofx => StatementFormat::Ofx,
        FormatArg::Qif => StatementFormat::Qif(args.date_format.into()),
        FormatArg::Csv => {
            let amount = match (args.debit_col, args.credit_col) {
                (Some(debit), Some(credit)) => AmountMapping::DebitCredit { debit, credit },
                _ => AmountMapping::Single {
                    column: args.amount_col.unwrap_or_else(|| "Amount".to_owned()),
                    negate: args.negate,
                },
            };
            StatementFormat::Csv(CsvMapping {
                date: args.date_col,
                date_format: args.date_format.into(),
                payee: args.payee_col,
                memo: args.memo_col,
                amount,
                delimiter: args.delimiter,
            })
        }
    };
    let mut staged = parser_for(format)
        .parse(&text)
        .map_err(|e| CliError(e.to_string()))?;
    normalize::normalize(&mut staged);

    let mut client = Client::open(db_path).await?;
    let account = find_account(&client.state, &args.account)?;
    let account_id = account.id;
    let on_budget = account.on_budget;

    // Categorize stage: payee → category rules learned from the whole
    // ledger's history, chronological. Only on-budget accounts take
    // categories.
    let mut history: Vec<&Transaction> = client
        .state
        .transactions
        .values()
        .filter(|record| !record.deleted)
        .map(|record| &record.transaction)
        .filter(|txn| txn.payee_id.is_some() && txn.category_id.is_some())
        .filter(|txn| txn.transfer_pair_id.is_none())
        .collect();
    history.sort_by_key(|txn| (txn.date, txn.id));
    let rules = RuleBook::learn(history.into_iter().filter_map(|txn| {
        let payee = client.state.live_payee(txn.payee_id?)?;
        Some((payee.name.as_str(), txn.category_id?))
    }));
    // Match candidates: the account's live parents and plain transactions.
    // Split legs live inside their parent's total.
    let ledger: Vec<Transaction> = client
        .state
        .transactions
        .values()
        .filter(|record| !record.deleted)
        .map(|record| &record.transaction)
        .filter(|txn| txn.account_id == account_id && txn.parent_id.is_none())
        .cloned()
        .collect();

    let plan = dedupe::plan(&staged, &ledger);
    let mut kinds = Vec::new();
    let (mut created, mut matched, mut skipped) = (0u32, 0u32, 0u32);
    for (line, disposition) in staged.iter().zip(plan) {
        match disposition {
            Disposition::AlreadyImported { .. } => skipped += 1,
            Disposition::MatchExisting {
                import_id,
                transaction_id,
            } => {
                let mut txn = ledger
                    .iter()
                    .find(|t| t.id == transaction_id)
                    .expect("plan only names ledger transactions")
                    .clone();
                txn.import_id = Some(import_id);
                kinds.push(EventKind::TransactionUpdated { transaction: txn });
                matched += 1;
            }
            Disposition::CreateNew { import_id } => {
                let payee_id = (!line.payee.is_empty())
                    .then(|| payee_or_create(&client, &line.payee, &mut kinds));
                let category_id = on_budget.then(|| rules.categorize(&line.payee)).flatten();
                kinds.push(EventKind::TransactionCreated {
                    transaction: Transaction {
                        id: TransactionId(Uuid::now_v7()),
                        account_id,
                        date: line.date,
                        payee_id,
                        category_id,
                        amount: line.amount,
                        memo: line.memo.clone(),
                        cleared: ClearedStatus::Uncleared,
                        parent_id: None,
                        transfer_pair_id: None,
                        import_id: Some(import_id),
                    },
                });
                created += 1;
            }
        }
    }
    if !kinds.is_empty() {
        client.emit(kinds).await?;
    }
    println!("Imported {created} new, matched {matched}, skipped {skipped} already-imported");
    Ok(())
}
