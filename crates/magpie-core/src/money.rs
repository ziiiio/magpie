//! `Money` — amounts in integer minor units (cents). Floats are forbidden
//! anywhere money is represented (CLAUDE.md hard rule 1).

use core::fmt;
use core::iter::Sum;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// An amount of money in minor units (e.g. cents) of the budget's currency.
///
/// Signed: negative = outflow. All arithmetic is checked — overflow is a
/// [`CoreError::MoneyOverflow`] value, never a panic or a wrap.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Money(pub i64);

impl Money {
    /// Zero amount.
    pub const ZERO: Money = Money(0);

    /// The raw minor-unit value.
    #[must_use]
    pub const fn minor_units(self) -> i64 {
        self.0
    }

    /// Checked addition.
    ///
    /// # Errors
    /// [`CoreError::MoneyOverflow`] if the result does not fit in `i64`.
    pub fn checked_add(self, rhs: Money) -> Result<Money, CoreError> {
        self.0
            .checked_add(rhs.0)
            .map(Money)
            .ok_or(CoreError::MoneyOverflow)
    }

    /// Checked subtraction.
    ///
    /// # Errors
    /// [`CoreError::MoneyOverflow`] if the result does not fit in `i64`.
    pub fn checked_sub(self, rhs: Money) -> Result<Money, CoreError> {
        self.0
            .checked_sub(rhs.0)
            .map(Money)
            .ok_or(CoreError::MoneyOverflow)
    }

    /// Checked multiplication by an integer factor (e.g. split scaling).
    ///
    /// # Errors
    /// [`CoreError::MoneyOverflow`] if the result does not fit in `i64`.
    pub fn checked_mul(self, factor: i64) -> Result<Money, CoreError> {
        self.0
            .checked_mul(factor)
            .map(Money)
            .ok_or(CoreError::MoneyOverflow)
    }

    /// Checked negation (`i64::MIN` cannot be negated).
    ///
    /// # Errors
    /// [`CoreError::MoneyOverflow`] if the value is `i64::MIN`.
    pub fn checked_neg(self) -> Result<Money, CoreError> {
        self.0
            .checked_neg()
            .map(Money)
            .ok_or(CoreError::MoneyOverflow)
    }

    /// Checked sum of an iterator of amounts.
    ///
    /// # Errors
    /// [`CoreError::MoneyOverflow`] if any partial sum overflows.
    pub fn checked_sum<I: IntoIterator<Item = Money>>(iter: I) -> Result<Money, CoreError> {
        iter.into_iter()
            .try_fold(Money::ZERO, |acc, m| acc.checked_add(m))
    }

    /// `true` if the amount is strictly negative (an outflow / overspend).
    #[must_use]
    pub const fn is_negative(self) -> bool {
        self.0 < 0
    }

    /// `max(self, ZERO)` — used by carryover (negative availables reset).
    #[must_use]
    pub const fn clamp_non_negative(self) -> Money {
        if self.0 < 0 {
            Money::ZERO
        } else {
            self
        }
    }
}

/// Formatting hook: renders as a plain minor-unit integer (e.g. `-1250`).
/// Currency-aware display (decimal point, symbol) is a client concern.
impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Panicking `Sum` is intentionally NOT implemented; use [`Money::checked_sum`].
impl Sum<Money> for Result<Money, CoreError> {
    fn sum<I: Iterator<Item = Money>>(iter: I) -> Self {
        Money::checked_sum(iter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_checked_add_basic() {
        assert_eq!(Money(150).checked_add(Money(-50)), Ok(Money(100)));
    }

    #[test]
    fn test_checked_add_overflow_is_error() {
        assert_eq!(
            Money(i64::MAX).checked_add(Money(1)),
            Err(CoreError::MoneyOverflow)
        );
        assert_eq!(
            Money(i64::MIN).checked_add(Money(-1)),
            Err(CoreError::MoneyOverflow)
        );
    }

    #[test]
    fn test_checked_sub_overflow_is_error() {
        assert_eq!(
            Money(i64::MIN).checked_sub(Money(1)),
            Err(CoreError::MoneyOverflow)
        );
    }

    #[test]
    fn test_checked_mul() {
        assert_eq!(Money(300).checked_mul(4), Ok(Money(1200)));
        assert_eq!(
            Money(i64::MAX).checked_mul(2),
            Err(CoreError::MoneyOverflow)
        );
    }

    #[test]
    fn test_checked_neg_min_is_error() {
        assert_eq!(Money(5).checked_neg(), Ok(Money(-5)));
        assert_eq!(Money(i64::MIN).checked_neg(), Err(CoreError::MoneyOverflow));
    }

    #[test]
    fn test_checked_sum() {
        let ok = Money::checked_sum([Money(1), Money(2), Money(-4)]);
        assert_eq!(ok, Ok(Money(-1)));
        let overflow = Money::checked_sum([Money(i64::MAX), Money(1)]);
        assert_eq!(overflow, Err(CoreError::MoneyOverflow));
    }

    #[test]
    fn test_clamp_non_negative() {
        assert_eq!(Money(-1).clamp_non_negative(), Money::ZERO);
        assert_eq!(Money(7).clamp_non_negative(), Money(7));
    }

    #[test]
    fn test_serde_is_transparent() {
        let json = serde_json::to_string(&Money(-1250)).unwrap();
        assert_eq!(json, "-1250");
        let back: Money = serde_json::from_str(&json).unwrap();
        assert_eq!(back, Money(-1250));
    }
}
