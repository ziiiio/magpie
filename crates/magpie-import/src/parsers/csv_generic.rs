//! Generic CSV statement parser, driven by a column mapping.
//!
//! Banks disagree on everything: date order, whether outflows are negative
//! numbers, a signed column or a debit/credit pair, thousands separators,
//! currency symbols, parenthesized negatives. [`CsvMapping`] names the
//! columns and conventions; the parser does the rest and always emits the
//! ledger sign convention (negative = outflow).
//!
//! The reader is a minimal RFC-4180 subset (quoted fields, `""` escapes,
//! CRLF), hand-rolled to keep the crate dependency-free — the same reasoning
//! that keeps money parsing "string surgery, not float math" in the CLI.

use chrono::NaiveDate;
use magpie_core::money::Money;

use crate::staging::{ImportError, StagedTransaction};

use super::StatementParser;

/// Field order of a statement's date column. Any of `-`, `/`, `.` works as
/// the separator; years must be 4-digit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateFormat {
    /// 2026-07-30 (ISO).
    YearMonthDay,
    /// 30/07/2026 (most non-US banks).
    DayMonthYear,
    /// 07/30/2026 (US banks).
    MonthDayYear,
}

/// Where amounts live and how their sign works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AmountMapping {
    /// One signed column. `negate` when the bank prints outflows positive
    /// (common on credit-card statements).
    Single {
        /// Column name.
        column: String,
        /// Flip every sign after parsing.
        negate: bool,
    },
    /// Unsigned debit/credit pair; exactly one side should be non-empty per
    /// row. Debits become negative (outflow), credits positive.
    DebitCredit {
        /// Outflow column name.
        debit: String,
        /// Inflow column name.
        credit: String,
    },
}

/// Column mapping for one bank's CSV layout. Header matching is
/// case-insensitive and trims whitespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvMapping {
    /// Date column name.
    pub date: String,
    /// How to read the date column.
    pub date_format: DateFormat,
    /// Payee/description column name.
    pub payee: String,
    /// Optional memo column name.
    pub memo: Option<String>,
    /// Amount column(s) and sign convention.
    pub amount: AmountMapping,
    /// Field delimiter (`,` for almost everyone, `;` for some EU banks).
    pub delimiter: char,
}

impl CsvMapping {
    /// A conventional layout: `Date,Payee,Amount` with ISO dates, signed
    /// amounts, comma delimiter. Start here and override fields.
    #[must_use]
    pub fn standard() -> Self {
        Self {
            date: "Date".to_owned(),
            date_format: DateFormat::YearMonthDay,
            payee: "Payee".to_owned(),
            memo: None,
            amount: AmountMapping::Single {
                column: "Amount".to_owned(),
                negate: false,
            },
            delimiter: ',',
        }
    }
}

/// The generic CSV [`StatementParser`].
#[derive(Debug, Clone)]
pub struct CsvParser {
    /// The layout to parse with.
    pub mapping: CsvMapping,
}

impl StatementParser for CsvParser {
    fn parse(&self, input: &str) -> Result<Vec<StagedTransaction>, ImportError> {
        let records = read_records(input, self.mapping.delimiter)?;
        let mut records = records.into_iter();
        let (_, header) = records.next().ok_or(ImportError::Empty)?;

        let column = |name: &str| -> Result<usize, ImportError> {
            header
                .iter()
                .position(|cell| cell.trim().eq_ignore_ascii_case(name.trim()))
                .ok_or_else(|| ImportError::MissingColumn(name.to_owned()))
        };
        let date_at = column(&self.mapping.date)?;
        let payee_at = column(&self.mapping.payee)?;
        let memo_at = self.mapping.memo.as_deref().map(column).transpose()?;
        let amount_at = match &self.mapping.amount {
            AmountMapping::Single { column: name, .. } => AmountColumns::Single(column(name)?),
            AmountMapping::DebitCredit { debit, credit } => {
                AmountColumns::DebitCredit(column(debit)?, column(credit)?)
            }
        };

        let mut staged = Vec::new();
        for (line, record) in records {
            if record.iter().all(|cell| cell.trim().is_empty()) {
                continue; // trailing blank lines
            }
            if record.len() < header.len() {
                return Err(ImportError::ShortRow {
                    line,
                    expected: header.len(),
                    got: record.len(),
                });
            }
            let date =
                parse_date(record[date_at].trim(), self.mapping.date_format).ok_or_else(|| {
                    ImportError::Date {
                        line,
                        value: record[date_at].clone(),
                    }
                })?;
            let amount = match (&self.mapping.amount, amount_at) {
                (AmountMapping::Single { negate, .. }, AmountColumns::Single(at)) => {
                    let cell = record[at].trim();
                    let amount = parse_money(cell).ok_or_else(|| ImportError::Amount {
                        line,
                        value: cell.to_owned(),
                    })?;
                    if *negate {
                        Money(-amount.0)
                    } else {
                        amount
                    }
                }
                (AmountMapping::DebitCredit { .. }, AmountColumns::DebitCredit(dr, cr)) => {
                    let debit = record[dr].trim();
                    let credit = record[cr].trim();
                    match (debit.is_empty(), credit.is_empty()) {
                        (false, true) => {
                            let amount = parse_money(debit).ok_or_else(|| ImportError::Amount {
                                line,
                                value: debit.to_owned(),
                            })?;
                            Money(-amount.0.abs())
                        }
                        (true, false) => {
                            let amount =
                                parse_money(credit).ok_or_else(|| ImportError::Amount {
                                    line,
                                    value: credit.to_owned(),
                                })?;
                            Money(amount.0.abs())
                        }
                        (true, true) => Money(0),
                        (false, false) => {
                            return Err(ImportError::Malformed {
                                line,
                                message: "both debit and credit are set".to_owned(),
                            })
                        }
                    }
                }
                _ => unreachable!("amount_at is built from mapping.amount"),
            };
            let payee_raw = record[payee_at].trim().to_owned();
            staged.push(StagedTransaction {
                date,
                payee: payee_raw.clone(),
                payee_raw,
                memo: memo_at.map_or_else(String::new, |at| record[at].trim().to_owned()),
                amount,
                external_id: None,
            });
        }
        Ok(staged)
    }
}

#[derive(Debug, Clone, Copy)]
enum AmountColumns {
    Single(usize),
    DebitCredit(usize, usize),
}

/// Split CSV text into records of fields, each tagged with the 1-based
/// physical line its first field starts on. RFC-4180 subset: `"` quoting,
/// `""` escapes, CR/CRLF/LF row endings, newlines allowed inside quotes.
fn read_records(input: &str, delimiter: char) -> Result<Vec<(usize, Vec<String>)>, ImportError> {
    let mut records = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut line = 1usize;
    let mut record_line = 1usize;
    let mut chars = input.chars().peekable();
    let mut any = false; // anything since last record end (fields or content)

    while let Some(c) = chars.next() {
        if in_quotes {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => in_quotes = false,
                '\n' => {
                    line += 1;
                    field.push(c);
                }
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' => {
                in_quotes = true;
                any = true;
            }
            c if c == delimiter => {
                record.push(std::mem::take(&mut field));
                any = true;
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                line += 1;
                if any || !field.is_empty() {
                    record.push(std::mem::take(&mut field));
                    records.push((record_line, std::mem::take(&mut record)));
                    any = false;
                }
                record_line = line;
            }
            '\n' => {
                line += 1;
                if any || !field.is_empty() {
                    record.push(std::mem::take(&mut field));
                    records.push((record_line, std::mem::take(&mut record)));
                    any = false;
                }
                record_line = line;
            }
            _ => {
                field.push(c);
                any = true;
            }
        }
    }
    if in_quotes {
        return Err(ImportError::UnterminatedQuote { line: record_line });
    }
    if any || !field.is_empty() {
        record.push(field);
        records.push((record_line, record));
    }
    Ok(records)
}

/// Parse one date cell per the mapping's field order. Separators `-`, `/`,
/// `.`; 4-digit years only.
pub(crate) fn parse_date(cell: &str, format: DateFormat) -> Option<NaiveDate> {
    let parts: Vec<&str> = cell.split(['-', '/', '.']).collect();
    if parts.len() != 3 {
        return None;
    }
    let number = |s: &str| -> Option<u32> {
        (!s.is_empty() && s.chars().all(|c| c.is_ascii_digit())).then(|| s.parse().ok())?
    };
    let (year, month, day) = match format {
        DateFormat::YearMonthDay => (parts[0], parts[1], parts[2]),
        DateFormat::DayMonthYear => (parts[2], parts[1], parts[0]),
        DateFormat::MonthDayYear => (parts[2], parts[0], parts[1]),
    };
    if year.len() != 4 {
        return None;
    }
    NaiveDate::from_ymd_opt(
        i32::try_from(number(year)?).ok()?,
        number(month)?,
        number(day)?,
    )
}

/// Parse one amount cell into minor units without floats: strips currency
/// symbols, spaces, and thousands commas; accepts leading `-`/`+` or
/// accounting parentheses; at most 2 decimal places.
pub(crate) fn parse_money(cell: &str) -> Option<Money> {
    let cell = cell.trim();
    let (negative_parens, cell) = match cell.strip_prefix('(').zip(cell.strip_suffix(')')) {
        Some((no_open, _)) => (true, no_open.strip_suffix(')')?),
        None => (false, cell),
    };
    let cleaned: String = cell
        .chars()
        .filter(|c| !matches!(c, ',' | ' ' | '$' | '€' | '£' | '\u{a0}'))
        .collect();
    // Currency-code prefixes (S, SGD, USD — the symbol chars are already
    // filtered out above).
    let cleaned = cleaned.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let (sign, digits) = match cleaned.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, cleaned.strip_prefix('+').unwrap_or(cleaned)),
    };
    let (whole, frac) = match digits.split_once('.') {
        Some((w, f)) => (w, f),
        None => (digits, ""),
    };
    if whole.is_empty() && frac.is_empty() {
        return None;
    }
    if frac.len() > 2
        || !whole.chars().all(|c| c.is_ascii_digit())
        || !frac.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let whole: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let frac_cents: i64 = match frac.len() {
        0 => 0,
        1 => 10 * frac.parse::<i64>().ok()?,
        _ => frac.parse().ok()?,
    };
    let sign = if negative_parens { -sign } else { sign };
    whole
        .checked_mul(100)
        .and_then(|w| w.checked_add(frac_cents))
        .and_then(|total| total.checked_mul(sign))
        .map(Money)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_read_records_quotes_and_crlf() {
        let records = read_records("a,\"b,\"\"x\"\", c\",d\r\n1,\"two\nlines\",3\n", ',').unwrap();
        assert_eq!(
            records,
            vec![
                (1, vec!["a".into(), "b,\"x\", c".into(), "d".into()]),
                (2, vec!["1".into(), "two\nlines".into(), "3".into()]),
            ]
        );
    }

    #[test]
    fn test_read_records_unterminated_quote() {
        assert_eq!(
            read_records("a,\"broken\n", ','),
            Err(ImportError::UnterminatedQuote { line: 1 })
        );
    }

    #[test]
    fn test_parse_date_orders() {
        let expected = NaiveDate::from_ymd_opt(2026, 7, 30);
        assert_eq!(parse_date("2026-07-30", DateFormat::YearMonthDay), expected);
        assert_eq!(parse_date("30/07/2026", DateFormat::DayMonthYear), expected);
        assert_eq!(parse_date("07/30/2026", DateFormat::MonthDayYear), expected);
        assert_eq!(parse_date("30.07.2026", DateFormat::DayMonthYear), expected);
        assert_eq!(parse_date("30/07/26", DateFormat::DayMonthYear), None);
        assert_eq!(parse_date("2026-13-01", DateFormat::YearMonthDay), None);
    }

    #[test]
    fn test_parse_money_conventions() {
        assert_eq!(parse_money("1,234.56"), Some(Money(123_456)));
        assert_eq!(parse_money("-12.5"), Some(Money(-1250)));
        assert_eq!(parse_money("(45.00)"), Some(Money(-4500)));
        assert_eq!(parse_money("$99"), Some(Money(9900)));
        assert_eq!(parse_money("S$ 1,000.00"), Some(Money(100_000)));
        assert_eq!(parse_money("SGD 25.00"), Some(Money(2500)));
        assert_eq!(parse_money("12.345"), None);
        assert_eq!(parse_money("abc"), None);
        assert_eq!(parse_money(""), None);
    }

    #[test]
    fn test_single_column_negate() {
        let parser = CsvParser {
            mapping: CsvMapping {
                amount: AmountMapping::Single {
                    column: "Amount".to_owned(),
                    negate: true,
                },
                ..CsvMapping::standard()
            },
        };
        let staged = parser
            .parse("Date,Payee,Amount\n2026-07-01,Coffee,4.50\n2026-07-02,Refund,-10.00\n")
            .unwrap();
        assert_eq!(staged[0].amount, Money(-450), "positive print = outflow");
        assert_eq!(staged[1].amount, Money(1000), "negative print = inflow");
    }

    #[test]
    fn test_missing_column_and_bad_cells() {
        let parser = CsvParser {
            mapping: CsvMapping::standard(),
        };
        assert_eq!(
            parser.parse("Datum,Payee,Amount\n"),
            Err(ImportError::MissingColumn("Date".to_owned()))
        );
        assert_eq!(
            parser.parse("Date,Payee,Amount\nnot-a-date,X,1.00\n"),
            Err(ImportError::Date {
                line: 2,
                value: "not-a-date".to_owned()
            })
        );
        assert_eq!(
            parser.parse("Date,Payee,Amount\n2026-01-01,X,one\n"),
            Err(ImportError::Amount {
                line: 2,
                value: "one".to_owned()
            })
        );
    }
}
