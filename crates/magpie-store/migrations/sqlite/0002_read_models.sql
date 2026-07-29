-- Materialized read models (ARCHITECTURE § 6.2). Disposable: rebuild() may
-- drop and replay them at any time. All tables are budget-scoped.
CREATE TABLE rm_accounts (
    budget_id  TEXT NOT NULL,
    id         TEXT NOT NULL,
    name       TEXT NOT NULL,
    kind       TEXT NOT NULL,
    on_budget  INTEGER NOT NULL,
    closed     INTEGER NOT NULL,
    PRIMARY KEY (budget_id, id)
);

CREATE TABLE rm_payees (
    budget_id           TEXT NOT NULL,
    id                  TEXT NOT NULL,
    name                TEXT NOT NULL,
    transfer_account_id TEXT,
    deleted             INTEGER NOT NULL,
    PRIMARY KEY (budget_id, id)
);

CREATE TABLE rm_category_groups (
    budget_id  TEXT NOT NULL,
    id         TEXT NOT NULL,
    name       TEXT NOT NULL,
    sort_order INTEGER NOT NULL,
    PRIMARY KEY (budget_id, id)
);

CREATE TABLE rm_categories (
    budget_id TEXT NOT NULL,
    id        TEXT NOT NULL,
    group_id  TEXT NOT NULL,
    name      TEXT NOT NULL,
    hidden    INTEGER NOT NULL,
    kind_json TEXT NOT NULL,
    deleted   INTEGER NOT NULL,
    PRIMARY KEY (budget_id, id)
);

CREATE TABLE rm_transactions (
    budget_id        TEXT NOT NULL,
    id               TEXT NOT NULL,
    account_id       TEXT NOT NULL,
    date             TEXT NOT NULL,
    payee_id         TEXT,
    category_id      TEXT,
    amount           INTEGER NOT NULL,
    memo             TEXT NOT NULL,
    cleared          TEXT NOT NULL,
    parent_id        TEXT,
    transfer_pair_id TEXT,
    deleted          INTEGER NOT NULL,
    PRIMARY KEY (budget_id, id)
);
CREATE INDEX rm_transactions_account ON rm_transactions (budget_id, account_id);
CREATE INDEX rm_transactions_category ON rm_transactions (budget_id, category_id);

CREATE TABLE rm_month_summary (
    budget_id   TEXT NOT NULL,
    category_id TEXT NOT NULL,
    month       TEXT NOT NULL,
    assigned    INTEGER NOT NULL,
    activity    INTEGER NOT NULL,
    available   INTEGER NOT NULL,
    PRIMARY KEY (budget_id, category_id, month)
);

CREATE TABLE rm_account_balance (
    budget_id  TEXT NOT NULL,
    account_id TEXT NOT NULL,
    cleared    INTEGER NOT NULL,
    uncleared  INTEGER NOT NULL,
    PRIMARY KEY (budget_id, account_id)
);

CREATE TABLE rm_rta (
    budget_id TEXT NOT NULL,
    month     TEXT NOT NULL,
    amount    INTEGER NOT NULL,
    PRIMARY KEY (budget_id, month)
);
