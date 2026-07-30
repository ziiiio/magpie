//! Migration tests for event-schema changes (CLAUDE.md rule 4): every field
//! added to a frozen `EventKind` payload gets a fixture here proving that
//! events written BEFORE the change still decode and replay.

use magpie_core::event::EventKind;
use magpie_core::state::BudgetState;

/// ADR 0006: `Transaction.import_id` was added in 5.2 with a serde default.
/// This JSON is a verbatim pre-5.2 `TransactionCreated` payload (no
/// `import_id` key anywhere).
const PRE_IMPORT_ID_TXN_CREATED: &str = r#"{
  "type": "TransactionCreated",
  "transaction": {
    "id": "0197fa61-9a3b-7b7a-8000-000000000001",
    "account_id": "0197fa61-9a3b-7b7a-8000-000000000002",
    "date": "2026-05-14",
    "payee_id": null,
    "category_id": null,
    "amount": -1250,
    "memo": "written before ADR 0006",
    "cleared": "Uncleared",
    "parent_id": null,
    "transfer_pair_id": null
  }
}"#;

#[test]
fn test_pre_import_id_events_decode_and_replay() {
    let kind: EventKind =
        serde_json::from_str(PRE_IMPORT_ID_TXN_CREATED).expect("old JSON still decodes");
    let EventKind::TransactionCreated { transaction } = &kind else {
        panic!("decoded to the wrong variant");
    };
    assert_eq!(
        transaction.import_id, None,
        "missing field defaults to None"
    );
    assert_eq!(transaction.amount.0, -1250);

    // And it still applies (accountless validation aside — the account must
    // exist, exactly as before the change).
    let mut state = BudgetState::new();
    let account = magpie_core::test_support::on_budget_account(transaction.account_id, "DBS");
    state
        .apply_kind(&EventKind::AccountCreated { account })
        .expect("account creates");
    state
        .apply_kind(&kind)
        .expect("pre-import_id transaction still applies");

    // Old events re-encode WITHOUT the key (skip_serializing_if), so logs
    // that never saw an import round-trip byte-stable.
    let encoded = serde_json::to_string(&kind).unwrap();
    assert_eq!(
        encoded.find("import_id"),
        None,
        "None must not serialize: {encoded}"
    );
}
