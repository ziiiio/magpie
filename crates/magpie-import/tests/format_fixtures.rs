//! AC for ROADMAP task 5.3 (parser half): OFX and QIF fixture statements
//! stage identically — same dates, signs, payees — with OFX contributing
//! FITIDs as external ids and QIF falling back to content hashing.

use chrono::NaiveDate;
use magpie_core::money::Money;
use magpie_import::{normalize, parser_for, DateFormat, StatementFormat};

#[test]
fn test_ofx_and_qif_fixtures_stage_identically() {
    let ofx = parser_for(StatementFormat::Ofx)
        .parse(include_str!("fixtures/sample.ofx"))
        .expect("ofx fixture parses");
    let qif = parser_for(StatementFormat::Qif(DateFormat::DayMonthYear))
        .parse(include_str!("fixtures/sample.qif"))
        .expect("qif fixture parses");

    assert_eq!(ofx.len(), 3);
    assert_eq!(qif.len(), 3);
    for (o, q) in ofx.iter().zip(&qif) {
        assert_eq!(o.date, q.date);
        assert_eq!(o.amount, q.amount);
        assert_eq!(o.payee_raw, q.payee_raw);
        assert_eq!(o.memo, q.memo);
    }

    assert_eq!(
        ofx[0].date,
        NaiveDate::from_ymd_opt(2026, 7, 2).unwrap(),
        "timezone-suffixed DTPOSTED"
    );
    assert_eq!(ofx[1].amount, Money(-8820), "debit stays negative");
    assert_eq!(
        ofx[2].amount,
        Money(520_000),
        "thousands separator (QIF) / plain (OFX)"
    );
    assert_eq!(ofx[0].external_id.as_deref(), Some("DBS2026070201"));
    assert!(qif.iter().all(|t| t.external_id.is_none()));

    // Normalize applies uniformly regardless of source format.
    let mut staged = ofx;
    normalize::normalize(&mut staged);
    assert_eq!(staged[1].payee, "Ntuc Fairprice");
}
