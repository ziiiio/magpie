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

/// Parse `-120.50`, `120`, or `.5` into minor units without touching floats.
pub fn parse_amount(input: &str) -> Result<Money, String> {
    let trimmed = input.trim();
    let (sign, rest) = match trimmed.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    let (whole, frac) = match rest.split_once('.') {
        Some((w, f)) => (w, f),
        None => (rest, ""),
    };
    if whole.is_empty() && frac.is_empty() {
        return Err(format!("cannot parse amount {input:?}"));
    }
    if frac.len() > 2 {
        return Err(format!("amount {input:?} has more than 2 decimal places"));
    }
    let whole: i64 = if whole.is_empty() {
        0
    } else {
        whole
            .parse()
            .map_err(|_| format!("cannot parse amount {input:?}"))?
    };
    let frac_cents: i64 = match frac.len() {
        0 => 0,
        1 => {
            10 * frac
                .parse::<i64>()
                .map_err(|_| format!("cannot parse amount {input:?}"))?
        }
        _ => frac
            .parse()
            .map_err(|_| format!("cannot parse amount {input:?}"))?,
    };
    whole
        .checked_mul(100)
        .and_then(|w| w.checked_add(frac_cents))
        .and_then(|total| total.checked_mul(sign))
        .map(Money)
        .ok_or_else(|| format!("amount {input:?} out of range"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_amount() {
        assert_eq!(parse_amount("120.50"), Ok(Money(12050)));
        assert_eq!(parse_amount("-120.5"), Ok(Money(-12050)));
        assert_eq!(parse_amount("120"), Ok(Money(12000)));
        assert_eq!(parse_amount(".05"), Ok(Money(5)));
        assert_eq!(parse_amount("+3"), Ok(Money(300)));
        assert!(parse_amount("12.345").is_err());
        assert!(parse_amount("abc").is_err());
        assert!(parse_amount("").is_err());
    }

    #[test]
    fn test_cents_rendering() {
        assert_eq!(cents(Money(0)), "0.00");
        assert_eq!(cents(Money(-12050)), "-120.50");
        assert_eq!(cents(Money(5)), "0.05");
        assert_eq!(cents(Money(i64::MIN)), "-92233720368547758.08");
    }
}
