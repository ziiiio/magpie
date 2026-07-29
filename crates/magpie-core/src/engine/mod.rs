//! THE budget math (CLAUDE.md hard rule 3: implemented here and nowhere
//! else). Formulas are normative in ARCHITECTURE.md § 5; the golden scenarios
//! in `tests/golden/` encode them.

pub mod activity;
pub mod carryover;
pub mod rta;

pub use activity::{activity, unfunded_credit_overspending};
pub use carryover::{available, carryover};
pub use rta::rta;
