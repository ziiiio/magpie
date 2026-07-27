//! Magpie's pure domain core: entities, events, budget engine, validation.
//!
//! This crate performs no I/O of any kind. Time and IDs enter as parameters
//! (see CLAUDE.md hard rule 2). All budget math (rollover, RTA, credit-card
//! moves, overspending) lives here and nowhere else (hard rule 3).
