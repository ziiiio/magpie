//! Magpie's pure domain core: entities, events, budget engine, validation.
//!
//! This crate performs no I/O of any kind. Time and IDs enter as parameters
//! (see CLAUDE.md hard rule 2). All budget math (rollover, RTA, credit-card
//! moves, overspending) lives here and nowhere else (hard rule 3).

pub mod error;
pub mod ids;
pub mod money;
pub mod month;

pub use error::CoreError;
pub use ids::{
    AccountId, BudgetId, CategoryGroupId, CategoryId, DeviceId, EventId, EventIdGen, PayeeId,
    TransactionId,
};
pub use money::Money;
pub use month::Month;
