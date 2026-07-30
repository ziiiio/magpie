//! THE budget math (CLAUDE.md hard rule 3: implemented here and nowhere
//! else). Formulas are normative in ARCHITECTURE.md § 5; the golden scenarios
//! in `tests/golden/` encode them.

pub mod activity;
pub mod age;
pub mod carryover;
pub mod queries;
pub mod reports;
pub mod rta;

pub use activity::{activity, unfunded_credit_overspending};
pub use age::age_of_money;
pub use carryover::{available, carryover};
pub use queries::{account_balance, month_range, month_summary, AccountBalance, MonthSummary};
pub use reports::{net_worth, spending, NetWorthRow, SpendingReport, SpendingRow};
pub use rta::rta;
