//! OFX statement parser (1.x SGML and 2.x XML, the common subset).
//!
//! OFX 1.x omits closing tags on leaf elements, so a real XML parser would
//! reject most bank files anyway; this is a tolerant tag scanner instead. It
//! collects `<STMTTRN>` blocks and reads the leaf values every bank emits:
//! `DTPOSTED` (YYYYMMDD prefix, timezone suffixes ignored), `TRNAMT`
//! (signed decimal — OFX already uses negative=outflow), `FITID` (becomes
//! `external_id`, giving dedupe an exact key), `NAME`/`PAYEE` and `MEMO`.

use chrono::NaiveDate;

use crate::staging::{ImportError, StagedTransaction};

use super::csv_generic::parse_money;
use super::StatementParser;

/// The OFX [`StatementParser`]. Stateless.
#[derive(Debug, Clone, Default)]
pub struct OfxParser;

impl StatementParser for OfxParser {
    fn parse(&self, input: &str) -> Result<Vec<StagedTransaction>, ImportError> {
        let mut staged = Vec::new();
        let mut inside: Option<Txn> = None;
        for (index, raw) in input.lines().enumerate() {
            let line = index + 1;
            let trimmed = raw.trim();
            let Some((tag, value)) = split_tag(trimmed) else {
                continue;
            };
            match (tag.as_str(), &mut inside) {
                ("STMTTRN", None) => inside = Some(Txn::new(line)),
                ("STMTTRN", Some(_)) => {
                    return Err(ImportError::Malformed {
                        line,
                        message: "nested <STMTTRN>".to_owned(),
                    })
                }
                ("/STMTTRN", txn @ Some(_)) => {
                    let txn = txn.take().expect("matched Some");
                    staged.push(txn.finish()?);
                }
                ("/STMTTRN", None) => {
                    return Err(ImportError::Malformed {
                        line,
                        message: "</STMTTRN> without opener".to_owned(),
                    })
                }
                ("DTPOSTED", Some(txn)) => txn.date = Some((line, value.to_owned())),
                ("TRNAMT", Some(txn)) => txn.amount = Some((line, value.to_owned())),
                ("FITID", Some(txn)) => txn.fitid = Some(value.to_owned()),
                ("NAME" | "PAYEE", Some(txn)) => txn.payee = value.to_owned(),
                ("MEMO", Some(txn)) => txn.memo = value.to_owned(),
                _ => {}
            }
        }
        if inside.is_some() {
            return Err(ImportError::Malformed {
                line: input.lines().count(),
                message: "unclosed <STMTTRN>".to_owned(),
            });
        }
        if staged.is_empty() {
            return Err(ImportError::Empty);
        }
        Ok(staged)
    }
}

/// One `<STMTTRN>` under construction. Values keep the line they came from
/// so errors point at the right place.
#[derive(Debug)]
struct Txn {
    opened_at: usize,
    date: Option<(usize, String)>,
    amount: Option<(usize, String)>,
    fitid: Option<String>,
    payee: String,
    memo: String,
}

impl Txn {
    fn new(opened_at: usize) -> Self {
        Self {
            opened_at,
            date: None,
            amount: None,
            fitid: None,
            payee: String::new(),
            memo: String::new(),
        }
    }

    fn finish(self) -> Result<StagedTransaction, ImportError> {
        let (date_line, date_raw) = self.date.ok_or(ImportError::Malformed {
            line: self.opened_at,
            message: "<STMTTRN> without DTPOSTED".to_owned(),
        })?;
        let date = parse_dtposted(&date_raw).ok_or(ImportError::Date {
            line: date_line,
            value: date_raw,
        })?;
        let (amount_line, amount_raw) = self.amount.ok_or(ImportError::Malformed {
            line: self.opened_at,
            message: "<STMTTRN> without TRNAMT".to_owned(),
        })?;
        let amount = parse_money(&amount_raw).ok_or(ImportError::Amount {
            line: amount_line,
            value: amount_raw,
        })?;
        Ok(StagedTransaction {
            date,
            payee: self.payee.clone(),
            payee_raw: self.payee,
            memo: self.memo,
            amount,
            external_id: self.fitid,
        })
    }
}

/// `<TAG>value`, `<TAG>value</TAG>` (2.x), or bare `<TAG>` → (TAG, value).
fn split_tag(line: &str) -> Option<(String, &str)> {
    let rest = line.strip_prefix('<')?;
    let end = rest.find('>')?;
    let tag = rest[..end].trim().to_ascii_uppercase();
    let mut value = &rest[end + 1..];
    if let Some(close) = value.rfind("</") {
        value = &value[..close]; // strip the 2.x closing tag
    }
    Some((tag, value.trim()))
}

/// YYYYMMDD prefix of a DTPOSTED value; time-of-day and `[-5:EST]` style
/// timezone suffixes are ignored.
fn parse_dtposted(value: &str) -> Option<NaiveDate> {
    let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
    if digits.len() < 8 {
        return None;
    }
    NaiveDate::from_ymd_opt(
        digits[0..4].parse().ok()?,
        digits[4..6].parse().ok()?,
        digits[6..8].parse().ok()?,
    )
}

#[cfg(test)]
mod tests {
    use magpie_core::money::Money;

    use super::*;

    #[test]
    fn test_sgml_and_xml_leaves() {
        let ofx = "\
<OFX>
<BANKTRANLIST>
<STMTTRN>
<TRNTYPE>DEBIT
<DTPOSTED>20260702093000[+8:SGT]
<TRNAMT>-4.50
<FITID>2026070201
<NAME>KOPI CORNER
</STMTTRN>
<STMTTRN>
<TRNTYPE>CREDIT</TRNTYPE>
<DTPOSTED>20260715</DTPOSTED>
<TRNAMT>5200.00</TRNAMT>
<FITID>2026071501</FITID>
<NAME>ACME SALARY</NAME>
<MEMO>JUL PAYROLL</MEMO>
</STMTTRN>
</BANKTRANLIST>
</OFX>";
        let staged = OfxParser.parse(ofx).unwrap();
        assert_eq!(staged.len(), 2);
        assert_eq!(staged[0].amount, Money(-450));
        assert_eq!(staged[0].date, NaiveDate::from_ymd_opt(2026, 7, 2).unwrap());
        assert_eq!(staged[0].external_id.as_deref(), Some("2026070201"));
        assert_eq!(staged[1].amount, Money(520_000));
        assert_eq!(staged[1].memo, "JUL PAYROLL");
    }

    #[test]
    fn test_missing_amount_is_an_error() {
        let ofx = "<STMTTRN>\n<DTPOSTED>20260702\n</STMTTRN>";
        assert!(matches!(
            OfxParser.parse(ofx),
            Err(ImportError::Malformed { line: 1, .. })
        ));
    }
}
