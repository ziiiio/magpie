//! Magpie's pure domain core: entities, events, budget engine, validation.
//!
//! This crate performs no I/O of any kind. Time and IDs enter as parameters
//! (see CLAUDE.md hard rule 2). All budget math (rollover, RTA, credit-card
//! moves, overspending) lives here and nowhere else (hard rule 3).

pub mod engine;
pub mod entities;
pub mod error;
pub mod event;
pub mod ids;
pub mod money;
pub mod month;
pub mod state;
#[doc(hidden)]
pub mod test_support;
mod validate;

pub use entities::{
    Account, AccountKind, Budget, Category, CategoryGroup, CategoryKind, ClearedStatus,
    MonthAllocation, Payee, Transaction,
};
pub use error::{CoreError, EntityKind};
pub use event::{Event, EventKind};
pub use ids::{
    AccountId, BudgetId, CategoryGroupId, CategoryId, DeviceId, EventId, EventIdGen, PayeeId,
    TransactionId,
};
pub use money::Money;
pub use month::Month;
pub use state::{BudgetState, Change, Changes};
