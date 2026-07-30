//! AC for ROADMAP task 5.1: the fixture statement imports to staged
//! transactions with correct signs and dates (parse + normalize stages).

use chrono::NaiveDate;
use magpie_core::money::Money;
use magpie_import::{normalize, AmountMapping, CsvMapping, CsvParser, DateFormat, StatementParser};

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn test_fixture_statement_stages_with_correct_signs_and_dates() {
    let parser = CsvParser {
        mapping: CsvMapping {
            date: "Transaction Date".to_owned(),
            date_format: DateFormat::DayMonthYear,
            payee: "Description".to_owned(),
            memo: Some("Reference".to_owned()),
            amount: AmountMapping::DebitCredit {
                debit: "Withdrawal".to_owned(),
                credit: "Deposit".to_owned(),
            },
            delimiter: ',',
        },
    };
    let mut staged = parser
        .parse(include_str!("fixtures/generic_bank.csv"))
        .expect("fixture parses");
    normalize::normalize(&mut staged);

    assert_eq!(staged.len(), 5);

    // Signs: withdrawals negative, deposits positive — always.
    let amounts: Vec<Money> = staged.iter().map(|t| t.amount).collect();
    assert_eq!(
        amounts,
        vec![
            Money(-450),
            Money(-12_990),
            Money(520_000),
            Money(1200),
            Money(-805),
        ]
    );

    // Dates: DD/MM/YYYY read in the right order.
    let dates: Vec<NaiveDate> = staged.iter().map(|t| t.date).collect();
    assert_eq!(
        dates,
        vec![
            date(2026, 7, 2),
            date(2026, 7, 5),
            date(2026, 7, 15),
            date(2026, 7, 28),
            date(2026, 7, 30),
        ]
    );

    // Normalized payees: card noise stripped, shouting title-cased; raw
    // payees preserved for dedupe/rules.
    let payees: Vec<&str> = staged.iter().map(|t| t.payee.as_str()).collect();
    assert_eq!(
        payees,
        vec![
            "Kopitiam Pte Ltd",
            "Amazon.Com*Rt4y7, Seattle",
            "Salary Acme Corp",
            "(Reversal) Grab *Ride",
            "7-Eleven",
        ]
    );
    assert_eq!(staged[0].payee_raw, "KOPITIAM PTE LTD XXXX-4512");

    // Memos come from the mapped Reference column.
    assert_eq!(staged[2].memo, "GIRO");

    // Generic CSV provides no bank ids; dedupe will hash content instead.
    assert!(staged.iter().all(|t| t.external_id.is_none()));
}
