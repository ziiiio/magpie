//! `Month` — a calendar month (`YYYY-MM`), the unit of budgeting.
//!
//! Construct months only through [`Month::new`] and navigate only via
//! [`Month::succ`] / [`Month::pred`] — never via string manipulation or
//! date-library arithmetic (CLAUDE.md "Things agents get wrong").

use core::fmt;
use core::str::FromStr;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::CoreError;

/// A calendar month, e.g. `2026-07`. Ordered chronologically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Month {
    year: u16,
    month: u8, // 1..=12, enforced by construction
}

impl Month {
    /// Create a month; `month` must be in `1..=12`.
    ///
    /// # Errors
    /// [`CoreError::InvalidMonth`] if `month` is outside `1..=12`.
    pub fn new(year: u16, month: u8) -> Result<Month, CoreError> {
        if (1..=12).contains(&month) {
            Ok(Month { year, month })
        } else {
            Err(CoreError::InvalidMonth { year, month })
        }
    }

    /// The year component.
    #[must_use]
    pub const fn year(self) -> u16 {
        self.year
    }

    /// The month component (`1..=12`).
    #[must_use]
    pub const fn month(self) -> u8 {
        self.month
    }

    /// The next month, crossing year boundaries (`2025-12` -> `2026-01`).
    #[must_use]
    pub const fn succ(self) -> Month {
        if self.month == 12 {
            Month {
                year: self.year + 1,
                month: 1,
            }
        } else {
            Month {
                year: self.year,
                month: self.month + 1,
            }
        }
    }

    /// The previous month, crossing year boundaries (`2026-01` -> `2025-12`).
    #[must_use]
    pub const fn pred(self) -> Month {
        if self.month == 1 {
            Month {
                year: self.year - 1,
                month: 12,
            }
        } else {
            Month {
                year: self.year,
                month: self.month - 1,
            }
        }
    }

    /// The month a civil date falls in.
    #[must_use]
    pub fn from_date(date: chrono::NaiveDate) -> Month {
        use chrono::Datelike;
        Month {
            // NaiveDate years fit u16 for all supported budget data; clamp
            // negatives defensively rather than panic (core never panics).
            year: u16::try_from(date.year()).unwrap_or(0),
            month: u8::try_from(date.month()).unwrap_or(1),
        }
    }

    /// Iterate months from `self` through `last` inclusive; empty if
    /// `last < self`.
    pub fn range_inclusive(self, last: Month) -> impl Iterator<Item = Month> {
        let mut next = Some(self);
        core::iter::from_fn(move || {
            let current = next.take()?;
            if current > last {
                return None;
            }
            next = Some(current.succ());
            Some(current)
        })
    }
}

/// Renders as `YYYY-MM` (zero-padded), the wire and storage format.
impl fmt::Display for Month {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

impl FromStr for Month {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Month, CoreError> {
        let invalid = || CoreError::UnparsableMonth(s.to_owned());
        let (y, m) = s.split_once('-').ok_or_else(invalid)?;
        if y.len() != 4 || m.len() != 2 {
            return Err(invalid());
        }
        let year: u16 = y.parse().map_err(|_| invalid())?;
        let month: u8 = m.parse().map_err(|_| invalid())?;
        Month::new(year, month)
    }
}

impl Serialize for Month {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Month {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Month, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(year: u16, month: u8) -> Month {
        Month::new(year, month).unwrap()
    }

    #[test]
    fn test_new_rejects_out_of_range() {
        assert_eq!(
            Month::new(2026, 0),
            Err(CoreError::InvalidMonth {
                year: 2026,
                month: 0
            })
        );
        assert_eq!(
            Month::new(2026, 13),
            Err(CoreError::InvalidMonth {
                year: 2026,
                month: 13
            })
        );
    }

    #[test]
    fn test_succ_within_year() {
        assert_eq!(m(2026, 7).succ(), m(2026, 8));
    }

    #[test]
    fn test_succ_crosses_year_boundary() {
        assert_eq!(m(2025, 12).succ(), m(2026, 1));
    }

    #[test]
    fn test_pred_within_year() {
        assert_eq!(m(2026, 8).pred(), m(2026, 7));
    }

    #[test]
    fn test_pred_crosses_year_boundary() {
        assert_eq!(m(2026, 1).pred(), m(2025, 12));
    }

    #[test]
    fn test_succ_pred_round_trip() {
        for month in 1..=12u8 {
            let start = m(2026, month);
            assert_eq!(start.succ().pred(), start);
            assert_eq!(start.pred().succ(), start);
        }
    }

    #[test]
    fn test_ordering_is_chronological() {
        assert!(m(2025, 12) < m(2026, 1));
        assert!(m(2026, 1) < m(2026, 2));
    }

    #[test]
    fn test_display_and_parse_round_trip() {
        let month = m(2026, 7);
        assert_eq!(month.to_string(), "2026-07");
        assert_eq!("2026-07".parse::<Month>().unwrap(), month);
    }

    #[test]
    fn test_parse_rejects_malformed() {
        for bad in [
            "2026", "2026-7", "26-07", "2026-00", "2026-13", "2026-ab", "",
        ] {
            assert!(bad.parse::<Month>().is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn test_serde_round_trip() {
        let month = m(2025, 12);
        let json = serde_json::to_string(&month).unwrap();
        assert_eq!(json, "\"2025-12\"");
        let back: Month = serde_json::from_str(&json).unwrap();
        assert_eq!(back, month);
    }

    #[test]
    fn test_range_inclusive() {
        let months: Vec<_> = m(2025, 11).range_inclusive(m(2026, 2)).collect();
        assert_eq!(
            months,
            vec![m(2025, 11), m(2025, 12), m(2026, 1), m(2026, 2)]
        );
        assert_eq!(m(2026, 2).range_inclusive(m(2026, 1)).count(), 0);
    }
}
