//! QIF statement parser. QIF is line-oriented: a `!Type:` header, then
//! records of one-letter-prefixed fields ended by `^` — `D` date, `T`/`U`
//! amount (signed, negative = outflow already), `P` payee, `M` memo.
//!
//! QIF carries no unique transaction id (`external_id` stays `None`; dedupe
//! hashes content) and no self-describing date order, so the parser is
//! configured with a [`DateFormat`] like the CSV mapping. The `'` year
//! shorthand (`D07/30'26`) is read as 20xx.

use chrono::NaiveDate;

use crate::staging::{ImportError, StagedTransaction};

use super::csv_generic::{parse_money, DateFormat};
use super::StatementParser;

/// The QIF [`StatementParser`].
#[derive(Debug, Clone)]
pub struct QifParser {
    /// Field order of `D` lines (QIF files don't say).
    pub date_format: DateFormat,
}

impl StatementParser for QifParser {
    fn parse(&self, input: &str) -> Result<Vec<StagedTransaction>, ImportError> {
        let mut staged = Vec::new();
        let mut record = Record::default();
        let mut saw_any_field = false;
        for (index, raw) in input.lines().enumerate() {
            let line = index + 1;
            let trimmed = raw.trim_end();
            if trimmed.is_empty() || trimmed.starts_with('!') {
                continue; // header / section markers
            }
            let (prefix, value) = trimmed.split_at(1);
            match prefix {
                "^" => {
                    if saw_any_field {
                        staged.push(record.finish()?);
                        record = Record::default();
                        saw_any_field = false;
                    }
                }
                "D" => {
                    record.date = Some((line, value.trim().to_owned()));
                    saw_any_field = true;
                }
                "T" | "U" => {
                    record.amount = Some((line, value.trim().to_owned()));
                    saw_any_field = true;
                }
                "P" => {
                    record.payee = value.trim().to_owned();
                    saw_any_field = true;
                }
                "M" => {
                    record.memo = value.trim().to_owned();
                    saw_any_field = true;
                }
                _ => saw_any_field = true, // N, C, L, A… tolerated, unused
            }
        }
        if saw_any_field {
            staged.push(record.finish()?); // file without trailing ^
        }
        if staged.is_empty() {
            return Err(ImportError::Empty);
        }
        // Resolve dates only now so the configured format applies uniformly.
        staged
            .into_iter()
            .map(|(pending, txn)| {
                let (line, raw) = pending;
                let date = parse_qif_date(&raw, self.date_format)
                    .ok_or(ImportError::Date { line, value: raw })?;
                Ok(StagedTransaction { date, ..txn })
            })
            .collect()
    }
}

/// A record under construction; `finish` defers date parsing to the caller
/// (which knows the configured format) by returning the raw date.
#[derive(Debug, Default)]
struct Record {
    date: Option<(usize, String)>,
    amount: Option<(usize, String)>,
    payee: String,
    memo: String,
}

type PendingDate = (usize, String);

impl Record {
    fn finish(self) -> Result<(PendingDate, StagedTransaction), ImportError> {
        let date = self.date.ok_or(ImportError::Malformed {
            line: self.amount.as_ref().map_or(0, |(line, _)| *line),
            message: "QIF record without D (date) line".to_owned(),
        })?;
        let (amount_line, amount_raw) = self.amount.ok_or(ImportError::Malformed {
            line: date.0,
            message: "QIF record without T/U (amount) line".to_owned(),
        })?;
        let amount = parse_money(&amount_raw).ok_or(ImportError::Amount {
            line: amount_line,
            value: amount_raw,
        })?;
        Ok((
            date,
            StagedTransaction {
                date: NaiveDate::MIN, // placeholder; caller fills it
                payee: self.payee.clone(),
                payee_raw: self.payee,
                memo: self.memo,
                amount,
                external_id: None,
            },
        ))
    }
}

/// QIF dates: the CSV rules plus `'` as a separator and 2-digit years
/// meaning 20xx (`07/30'26`, `30/7/26`).
fn parse_qif_date(cell: &str, format: DateFormat) -> Option<NaiveDate> {
    let parts: Vec<&str> = cell.split(['-', '/', '.', '\'']).map(str::trim).collect();
    if parts.len() != 3 {
        return None;
    }
    let (year, month, day) = match format {
        DateFormat::YearMonthDay => (parts[0], parts[1], parts[2]),
        DateFormat::DayMonthYear => (parts[2], parts[1], parts[0]),
        DateFormat::MonthDayYear => (parts[2], parts[0], parts[1]),
    };
    let number = |s: &str| -> Option<u32> {
        (!s.is_empty() && s.chars().all(|c| c.is_ascii_digit())).then(|| s.parse().ok())?
    };
    let year = match year.len() {
        2 => 2000 + i32::try_from(number(year)?).ok()?,
        4 => i32::try_from(number(year)?).ok()?,
        _ => return None,
    };
    NaiveDate::from_ymd_opt(year, number(month)?, number(day)?)
}

#[cfg(test)]
mod tests {
    use magpie_core::money::Money;

    use super::*;

    #[test]
    fn test_records_and_year_shorthand() {
        let qif = "\
!Type:Bank
D07/02'26
T-4.50
PKOPI CORNER
^
D07/15/2026
T5,200.00
PACME SALARY
MJUL PAYROLL
^
";
        let staged = QifParser {
            date_format: DateFormat::MonthDayYear,
        }
        .parse(qif)
        .unwrap();
        assert_eq!(staged.len(), 2);
        assert_eq!(staged[0].date, NaiveDate::from_ymd_opt(2026, 7, 2).unwrap());
        assert_eq!(staged[0].amount, Money(-450));
        assert_eq!(
            staged[1].date,
            NaiveDate::from_ymd_opt(2026, 7, 15).unwrap()
        );
        assert_eq!(staged[1].amount, Money(520_000));
        assert_eq!(staged[1].payee_raw, "ACME SALARY");
        assert!(staged.iter().all(|t| t.external_id.is_none()));
    }

    #[test]
    fn test_missing_amount() {
        let qif = "!Type:Bank\nD07/02'26\nPX\n^\n";
        assert!(matches!(
            QifParser {
                date_format: DateFormat::MonthDayYear
            }
            .parse(qif),
            Err(ImportError::Malformed { line: 2, .. })
        ));
    }
}
