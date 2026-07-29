//! Money rendering and parsing at the CLI boundary. Amounts become integer
//! cents immediately (README: the core never sees floats — and neither does
//! this module: parsing is string surgery, not float math).

use magpie_core::money::Money;

/// Render minor units as `-120.50` (two-decimal currencies in v1).
pub fn cents(money: Money) -> String {
    let sign = if money.0 < 0 { "-" } else { "" };
    let abs = i128::from(money.0).unsigned_abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cents_rendering() {
        assert_eq!(cents(Money(0)), "0.00");
        assert_eq!(cents(Money(-12050)), "-120.50");
        assert_eq!(cents(Money(5)), "0.05");
        assert_eq!(cents(Money(i64::MIN)), "-92233720368547758.08");
    }
}
