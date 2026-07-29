//! The transport-free half of the client sync state machine: cursor
//! tracking and incoming-event reconciliation. Storage and HTTP live in the
//! caller (the CLI); this stays pure so it is trivially testable and shared
//! with future clients.
//!
//! One sync round is: push pending (record assignments) → pull since cursor
//! → reconcile (dedupe against known ids, advance cursor) → lenient rebuild.

use std::collections::BTreeSet;

use magpie_core::event::Event;
use magpie_core::ids::EventId;

/// Reconciles pulled events against what the local log already has.
#[derive(Debug)]
pub struct Reconciler {
    cursor: u64,
    known: BTreeSet<EventId>,
}

/// The outcome of feeding one pull batch through the reconciler.
#[derive(Debug)]
pub struct Incoming {
    /// Events the local log has never seen — append these (with their seq).
    pub fresh: Vec<Event>,
    /// The new cursor to persist (highest seq seen).
    pub cursor: u64,
}

impl Reconciler {
    /// Start from the persisted cursor and the ids already in the local log.
    #[must_use]
    pub fn new(cursor: u64, known: impl IntoIterator<Item = EventId>) -> Self {
        Self {
            cursor,
            known: known.into_iter().collect(),
        }
    }

    /// The cursor to pull from.
    #[must_use]
    pub fn cursor(&self) -> u64 {
        self.cursor
    }

    /// Fold a pulled batch: drop events we already have (our own pushes come
    /// back on the wire), keep the rest, advance the cursor to the highest
    /// seq seen (pull batches are seq-ascending and gapless per server).
    pub fn incoming(&mut self, events: Vec<Event>) -> Incoming {
        let mut fresh = Vec::new();
        for event in events {
            if let Some(seq) = event.seq {
                self.cursor = self.cursor.max(seq);
            }
            if self.known.insert(event.id) {
                fresh.push(event);
            }
        }
        Incoming {
            fresh,
            cursor: self.cursor,
        }
    }
}

#[cfg(test)]
mod tests {
    use magpie_core::event::EventKind;
    use magpie_core::ids::{BudgetId, DeviceId};
    use magpie_core::money::Money;
    use magpie_core::month::Month;
    use uuid::Uuid;

    use super::*;

    fn event(id: u128, seq: u64) -> Event {
        Event {
            id: EventId(Uuid::from_u128(id)),
            budget_id: BudgetId(Uuid::from_u128(0xB)),
            device_id: DeviceId(Uuid::from_u128(0xD)),
            lamport: seq,
            seq: Some(seq),
            kind: EventKind::AllocationSet {
                category_id: magpie_core::ids::CategoryId(Uuid::from_u128(0xC)),
                month: Month::new(2026, 7).unwrap(),
                assigned: Money(0),
            },
        }
    }

    #[test]
    fn test_reconciler_dedupes_and_advances_cursor() {
        let mut reconciler = Reconciler::new(3, [EventId(Uuid::from_u128(1))]);
        let incoming = reconciler.incoming(vec![event(1, 4), event(2, 5), event(3, 6)]);
        assert_eq!(incoming.cursor, 6);
        assert_eq!(
            incoming
                .fresh
                .iter()
                .map(|e| e.id.0.as_u128())
                .collect::<Vec<_>>(),
            vec![2, 3],
            "already-known event 1 is dropped"
        );
        // A second overlapping batch stays deduped.
        let incoming = reconciler.incoming(vec![event(3, 6), event(4, 7)]);
        assert_eq!(incoming.cursor, 7);
        assert_eq!(incoming.fresh.len(), 1);
    }

    #[test]
    fn test_reconciler_empty_batch_keeps_cursor() {
        let mut reconciler = Reconciler::new(9, []);
        let incoming = reconciler.incoming(vec![]);
        assert_eq!(incoming.cursor, 9);
        assert!(incoming.fresh.is_empty());
    }
}
