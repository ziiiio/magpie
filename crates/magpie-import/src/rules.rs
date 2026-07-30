//! Categorize stage (ARCHITECTURE § 8 stage 4): rule-based payee → category
//! mapping learned from ledger history. No ML in v1.
//!
//! Learning is frequency-with-recency: for each payee (case-insensitive),
//! the category used most often wins; on a tie, the one used most recently.
//! Callers feed history in chronological order.

use std::collections::BTreeMap;

use magpie_core::ids::CategoryId;

/// Learned payee → category rules.
#[derive(Debug, Clone, Default)]
pub struct RuleBook {
    /// lowercased payee → category → (uses, last-seen order).
    tallies: BTreeMap<String, BTreeMap<CategoryId, (u32, u64)>>,
    seen: u64,
}

impl RuleBook {
    /// Learn from one historical categorization (call in chronological
    /// order).
    pub fn observe(&mut self, payee: &str, category: CategoryId) {
        let key = payee.trim().to_lowercase();
        if key.is_empty() {
            return;
        }
        self.seen += 1;
        let entry = self
            .tallies
            .entry(key)
            .or_default()
            .entry(category)
            .or_insert((0, 0));
        entry.0 += 1;
        entry.1 = self.seen;
    }

    /// Build a book from `(payee, category)` history in chronological order.
    #[must_use]
    pub fn learn<'a>(history: impl IntoIterator<Item = (&'a str, CategoryId)>) -> Self {
        let mut book = Self::default();
        for (payee, category) in history {
            book.observe(payee, category);
        }
        book
    }

    /// The category a payee should get, if the book has seen it before:
    /// most-used, ties to most-recent.
    #[must_use]
    pub fn categorize(&self, payee: &str) -> Option<CategoryId> {
        self.tallies
            .get(&payee.trim().to_lowercase())?
            .iter()
            .max_by_key(|(_, &(uses, last))| (uses, last))
            .map(|(&category, _)| category)
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn cat(id: u128) -> CategoryId {
        CategoryId(Uuid::from_u128(id))
    }

    #[test]
    fn test_repeat_payee_learned_case_insensitively() {
        let book = RuleBook::learn([("Kopi Corner", cat(1))]);
        assert_eq!(book.categorize("KOPI CORNER"), Some(cat(1)));
        assert_eq!(book.categorize("  kopi corner "), Some(cat(1)));
        assert_eq!(book.categorize("Unknown Shop"), None);
    }

    #[test]
    fn test_majority_wins_ties_to_recent() {
        let book = RuleBook::learn([
            ("Amazon", cat(1)), // Household
            ("Amazon", cat(2)), // Fun
            ("Amazon", cat(1)),
        ]);
        assert_eq!(book.categorize("amazon"), Some(cat(1)), "2-1 majority");

        let book = RuleBook::learn([("Amazon", cat(1)), ("Amazon", cat(2))]);
        assert_eq!(book.categorize("amazon"), Some(cat(2)), "tie → most recent");
    }
}
