//! UUIDv7 id newtypes for every entity, plus the injection point for id
//! generation.
//!
//! Core never generates ids itself (no clock, no rand — CLAUDE.md hard
//! rule 2); writing clients generate UUIDv7 values and pass them in, and the
//! engine obtains fresh event ids only through an injected [`EventIdGen`].

use core::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! id_newtype {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// The wrapped UUID.
            #[must_use]
            pub const fn as_uuid(self) -> Uuid {
                self.0
            }
        }

        impl From<Uuid> for $name {
            fn from(uuid: Uuid) -> Self {
                Self(uuid)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }
    };
}

id_newtype!(
    /// Identifies a budget (one event log per budget).
    BudgetId
);
id_newtype!(
    /// Identifies an account.
    AccountId
);
id_newtype!(
    /// Identifies a payee.
    PayeeId
);
id_newtype!(
    /// Identifies a category group.
    CategoryGroupId
);
id_newtype!(
    /// Identifies a category.
    CategoryId
);
id_newtype!(
    /// Identifies a transaction (or a split leg).
    TransactionId
);
id_newtype!(
    /// Identifies an event in the append-only log.
    EventId
);
id_newtype!(
    /// Identifies a device (writing client).
    DeviceId
);

/// Injected generator of fresh event ids (UUIDv7 on real clients).
///
/// This is the only sanctioned entry point for randomness/time-derived ids in
/// core. Tests inject deterministic implementations.
pub trait EventIdGen {
    /// Produce a fresh, unique [`EventId`].
    fn next_event_id(&mut self) -> EventId;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_id_serde_is_transparent_uuid_string() {
        let uuid = Uuid::parse_str("0197f7a2-1b3c-7def-8123-456789abcdef").unwrap();
        let id = AccountId::from(uuid);
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{uuid}\""));
        let back: AccountId = serde_json::from_str(&json).unwrap();
        assert_eq!(back, id);
    }

    #[test]
    fn test_ids_of_different_entities_are_distinct_types() {
        // Compile-time property; this test documents intent.
        fn takes_account(_: AccountId) {}
        let uuid = Uuid::nil();
        takes_account(AccountId::from(uuid));
        // takes_account(CategoryId::from(uuid)); // <- must not compile
    }

    #[test]
    fn test_event_id_gen_is_injectable() {
        struct SeqGen(u128);
        impl EventIdGen for SeqGen {
            fn next_event_id(&mut self) -> EventId {
                self.0 += 1;
                EventId(Uuid::from_u128(self.0))
            }
        }
        let mut gen = SeqGen(0);
        let a = gen.next_event_id();
        let b = gen.next_event_id();
        assert_ne!(a, b);
    }
}
