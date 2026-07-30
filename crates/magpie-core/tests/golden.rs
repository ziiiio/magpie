//! Golden budget-math scenario runner (CLAUDE.md testing policy).
//!
//! Each `tests/golden/NN_*.toml` file declares entities by string key, a list
//! of allocations/transactions, and per-month expectations. The runner builds
//! the events, folds them through `BudgetState`, computes engine outputs, and
//! asserts every expectation. Run with `cargo test -p magpie-core golden`.
//!
//! Scenario format (all money in integer minor units):
//! ```toml
//! [[accounts]]      # key, kind (Checking|Savings|Cash|CreditCard|Tracking)
//! [[category_groups]] # key
//! [[categories]]    # key, group, kind (Standard|Inflow) — CC payment in 1.5
//! [[allocations]]   # category, month = "YYYY-MM", assigned
//! [[transactions]]  # account, date = "YYYY-MM-DD", then ONE of:
//!                   #   amount (+ optional category)
//!                   #   split = [{ category, amount }, ...]
//!                   #   transfer_to = "<account key>" + amount (+ category
//!                   #     when the far side is off-budget)
//! [[expect]]        # month, then [expect.categories.<key>] blocks with any
//!                   # of assigned / activity / available
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::NaiveDate;
use magpie_core::engine;
use magpie_core::entities::{Account, AccountKind, Category, CategoryGroup, CategoryKind};
use magpie_core::event::EventKind;
use magpie_core::ids::{AccountId, CategoryGroupId, CategoryId, TransactionId};
use magpie_core::money::Money;
use magpie_core::month::Month;
use magpie_core::state::BudgetState;
use magpie_core::test_support::fresh_uuid;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    #[serde(default)]
    accounts: Vec<AccountSpec>,
    #[serde(default)]
    category_groups: Vec<GroupSpec>,
    #[serde(default)]
    categories: Vec<CategorySpec>,
    #[serde(default)]
    allocations: Vec<AllocationSpec>,
    #[serde(default)]
    transactions: Vec<TxnSpec>,
    expect: Vec<ExpectSpec>,
    /// Range-based spending-report expectations (ROADMAP 6.1).
    #[serde(default)]
    expect_spending: Vec<ExpectSpendingSpec>,
    /// Age of Money over the full ledger, in days (ROADMAP 6.2).
    #[serde(default)]
    expect_age_of_money: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountSpec {
    key: String,
    kind: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupSpec {
    key: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CategorySpec {
    key: String,
    group: String,
    #[serde(default)]
    kind: Option<String>,
    /// Account key; required when `kind = "CreditCardPayment"`.
    #[serde(default)]
    account: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AllocationSpec {
    category: String,
    month: String,
    assigned: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxnSpec {
    account: String,
    date: String,
    #[serde(default)]
    amount: Option<i64>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    split: Vec<SplitLegSpec>,
    #[serde(default)]
    transfer_to: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SplitLegSpec {
    category: String,
    amount: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectSpec {
    month: String,
    #[serde(default)]
    rta: Option<i64>,
    #[serde(default)]
    categories: BTreeMap<String, CategoryExpect>,
    #[serde(default)]
    accounts: BTreeMap<String, AccountExpect>,
    /// Net worth as of this month's end (ROADMAP 6.1).
    #[serde(default)]
    net_worth: Option<NetWorthExpect>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NetWorthExpect {
    assets: i64,
    liabilities: i64,
    net: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectSpendingSpec {
    from: String,
    to: String,
    #[serde(default)]
    total: Option<i64>,
    #[serde(default)]
    categories: BTreeMap<String, i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountExpect {
    /// Working balance (cleared + uncleared) across all live transactions.
    #[serde(default)]
    balance: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CategoryExpect {
    #[serde(default)]
    assigned: Option<i64>,
    #[serde(default)]
    activity: Option<i64>,
    #[serde(default)]
    available: Option<i64>,
}

struct Keyed {
    accounts: BTreeMap<String, AccountId>,
    categories: BTreeMap<String, CategoryId>,
}

fn account_kind(name: &str) -> AccountKind {
    match name {
        "Checking" => AccountKind::Checking,
        "Savings" => AccountKind::Savings,
        "Cash" => AccountKind::Cash,
        "CreditCard" => AccountKind::CreditCard,
        "Tracking" => AccountKind::Tracking,
        other => panic!("unknown account kind {other:?}"),
    }
}

fn build(scenario: &Scenario) -> (BudgetState, Keyed) {
    let mut state = BudgetState::new();
    let mut keyed = Keyed {
        accounts: BTreeMap::new(),
        categories: BTreeMap::new(),
    };
    let mut groups: BTreeMap<String, CategoryGroupId> = BTreeMap::new();

    for spec in &scenario.accounts {
        let kind = account_kind(&spec.kind);
        let account = Account {
            id: AccountId(fresh_uuid()),
            name: spec.key.clone(),
            kind,
            on_budget: kind != AccountKind::Tracking,
            closed: false,
        };
        keyed.accounts.insert(spec.key.clone(), account.id);
        state
            .apply_kind(&EventKind::AccountCreated { account })
            .expect("scenario account");
    }
    for spec in &scenario.category_groups {
        let group = CategoryGroup {
            id: CategoryGroupId(fresh_uuid()),
            name: spec.key.clone(),
            sort_order: 0,
        };
        groups.insert(spec.key.clone(), group.id);
        state
            .apply_kind(&EventKind::CategoryGroupCreated { group })
            .expect("scenario group");
    }
    for spec in &scenario.categories {
        let kind = match spec.kind.as_deref() {
            None | Some("Standard") => CategoryKind::Standard,
            Some("Inflow") => CategoryKind::Inflow,
            Some("CreditCardPayment") => CategoryKind::CreditCardPayment {
                account_id: keyed.accounts[spec
                    .account
                    .as_ref()
                    .expect("CreditCardPayment category needs an account key")],
            },
            Some(other) => panic!("unknown category kind {other:?}"),
        };
        let category = Category {
            id: CategoryId(fresh_uuid()),
            group_id: groups[&spec.group],
            name: spec.key.clone(),
            hidden: false,
            kind,
        };
        keyed.categories.insert(spec.key.clone(), category.id);
        state
            .apply_kind(&EventKind::CategoryCreated { category })
            .expect("scenario category");
    }
    for spec in &scenario.allocations {
        state
            .apply_kind(&EventKind::AllocationSet {
                category_id: keyed.categories[&spec.category],
                month: spec.month.parse().expect("scenario month"),
                assigned: Money(spec.assigned),
            })
            .expect("scenario allocation");
    }
    for spec in &scenario.transactions {
        apply_txn(&mut state, &keyed, spec);
    }
    (state, keyed)
}

fn apply_txn(state: &mut BudgetState, keyed: &Keyed, spec: &TxnSpec) {
    let date: NaiveDate = spec.date.parse().expect("scenario date");
    let account = keyed.accounts[&spec.account];
    let base = |amount: i64| magpie_core::entities::Transaction {
        id: TransactionId(fresh_uuid()),
        account_id: account,
        date,
        payee_id: None,
        category_id: None,
        amount: Money(amount),
        memo: String::new(),
        cleared: magpie_core::entities::ClearedStatus::Uncleared,
        parent_id: None,
        transfer_pair_id: None,
        import_id: None,
    };

    if let Some(to) = &spec.transfer_to {
        let amount = spec.amount.expect("transfer needs amount");
        let mut leg_a = base(amount);
        leg_a.category_id = spec.category.as_ref().map(|c| keyed.categories[c]);
        let mut leg_b = base(-amount);
        leg_b.account_id = keyed.accounts[to];
        leg_a.transfer_pair_id = Some(leg_b.id);
        leg_b.transfer_pair_id = Some(leg_a.id);
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: leg_a })
            .expect("transfer leg a");
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: leg_b })
            .expect("transfer leg b");
    } else if !spec.split.is_empty() {
        let parent_id = TransactionId(fresh_uuid());
        let mut total = 0i64;
        for leg_spec in &spec.split {
            let mut leg = base(leg_spec.amount);
            leg.category_id = Some(keyed.categories[&leg_spec.category]);
            leg.parent_id = Some(parent_id);
            total += leg_spec.amount;
            state
                .apply_kind(&EventKind::TransactionCreated { transaction: leg })
                .expect("split leg");
        }
        if let Some(amount) = spec.amount {
            assert_eq!(amount, total, "split legs must sum to declared amount");
        }
        let mut parent = base(total);
        parent.id = parent_id;
        state
            .apply_kind(&EventKind::TransactionCreated {
                transaction: parent,
            })
            .expect("split parent");
    } else {
        let mut txn = base(spec.amount.expect("transaction needs amount"));
        txn.category_id = spec.category.as_ref().map(|c| keyed.categories[c]);
        state
            .apply_kind(&EventKind::TransactionCreated { transaction: txn })
            .expect("transaction");
    }
}

fn run_scenario(path: &std::path::Path) {
    let text = std::fs::read_to_string(path).expect("readable scenario");
    let scenario: Scenario =
        toml::from_str(&text).unwrap_or_else(|e| panic!("{}: bad scenario: {e}", path.display()));
    let (state, keyed) = build(&scenario);

    // Assertions go through the query API (engine::queries) so the goldens
    // exercise the same surface clients and read models consume.
    for expect in &scenario.expect {
        let month: Month = expect.month.parse().expect("expect month");
        let summary = engine::month_summary(&state, month).unwrap();
        if let Some(rta) = expect.rta {
            assert_eq!(
                summary.rta,
                Money(rta),
                "{}: rta in {month}",
                path.display()
            );
        }
        for (key, want) in &expect.categories {
            let category = *keyed
                .categories
                .get(key)
                .unwrap_or_else(|| panic!("expect references unknown category {key:?}"));
            let ctx = format!("{}: {key} in {month}", path.display());
            let row = summary
                .rows
                .iter()
                .find(|row| row.category_id == category)
                .unwrap_or_else(|| panic!("{ctx}: category missing from month_summary"));
            if let Some(assigned) = want.assigned {
                assert_eq!(row.assigned, Money(assigned), "{ctx}: assigned");
            }
            if let Some(activity) = want.activity {
                assert_eq!(row.activity, Money(activity), "{ctx}: activity");
            }
            if let Some(available) = want.available {
                assert_eq!(row.available, Money(available), "{ctx}: available");
            }
        }
        for (key, want) in &expect.accounts {
            let account = *keyed
                .accounts
                .get(key)
                .unwrap_or_else(|| panic!("expect references unknown account {key:?}"));
            let balance = engine::account_balance(&state, account).unwrap();
            if let Some(total) = want.balance {
                assert_eq!(
                    balance.total().unwrap(),
                    Money(total),
                    "{}: {key} balance",
                    path.display()
                );
            }
        }
        if let Some(want) = &expect.net_worth {
            let rows = engine::net_worth(&state, month, month).unwrap();
            let row = &rows[0];
            let ctx = format!("{}: net worth in {month}", path.display());
            assert_eq!(row.assets, Money(want.assets), "{ctx}: assets");
            assert_eq!(
                row.liabilities,
                Money(want.liabilities),
                "{ctx}: liabilities"
            );
            assert_eq!(row.net, Money(want.net), "{ctx}: net");
        }
    }

    for expect in &scenario.expect_spending {
        let from: Month = expect.from.parse().expect("spending from month");
        let to: Month = expect.to.parse().expect("spending to month");
        let report = engine::spending(&state, from, to).unwrap();
        let ctx = format!("{}: spending {from}..{to}", path.display());
        if let Some(total) = expect.total {
            assert_eq!(report.total, Money(total), "{ctx}: total");
        }
        for (key, want) in &expect.categories {
            let category = *keyed
                .categories
                .get(key)
                .unwrap_or_else(|| panic!("expect references unknown category {key:?}"));
            let spent = report
                .rows
                .iter()
                .find(|row| row.category_id == category)
                .map_or(Money::ZERO, |row| row.spent);
            assert_eq!(spent, Money(*want), "{ctx}: {key}");
        }
        // Rows are sorted most-spent-first, deterministically.
        let mut sorted = report.rows.clone();
        sorted.sort_by(|a, b| (a.spent, &a.name).cmp(&(b.spent, &b.name)));
        assert_eq!(
            report.rows, sorted,
            "{ctx}: rows must be sorted most-spent-first"
        );
    }

    if let Some(want) = scenario.expect_age_of_money {
        assert_eq!(
            engine::age_of_money(&state).unwrap(),
            Some(want),
            "{}: age of money",
            path.display()
        );
    }
}

#[test]
fn golden_scenarios() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .expect("golden dir")
        .map(|entry| entry.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no golden scenarios found");
    for path in paths {
        run_scenario(&path);
    }
}
