-- Materialized read models (ARCHITECTURE § 6.2). Disposable: rebuild() may
-- drop and replay them at any time. All tables are budget-scoped.
-- Mirror of migrations/sqlite/0002_read_models.sql — change both or neither.
CREATE TABLE rm_accounts (
    budget_id  UUID NOT NULL,
    id         UUID NOT NULL,
    name       TEXT NOT NULL,
    kind       TEXT NOT NULL,
    on_budget  BOOLEAN NOT NULL,
    closed     BOOLEAN NOT NULL,
    PRIMARY KEY (budget_id, id)
);

CREATE TABLE rm_payees (
    budget_id           UUID NOT NULL,
    id                  UUID NOT NULL,
    name                TEXT NOT NULL,
    transfer_account_id UUID,
    deleted             BOOLEAN NOT NULL,
    PRIMARY KEY (budget_id, id)
);

CREATE TABLE rm_category_groups (
    budget_id  UUID NOT NULL,
    id         UUID NOT NULL,
    name       TEXT NOT NULL,
    sort_order INTEGER NOT NULL,
    PRIMARY KEY (budget_id, id)
);

CREATE TABLE rm_categories (
    budget_id UUID NOT NULL,
    id        UUID NOT NULL,
    group_id  UUID NOT NULL,
    name      TEXT NOT NULL,
    hidden    BOOLEAN NOT NULL,
    kind_json JSONB NOT NULL,
    deleted   BOOLEAN NOT NULL,
    PRIMARY KEY (budget_id, id)
);

CREATE TABLE rm_transactions (
    budget_id        UUID NOT NULL,
    id               UUID NOT NULL,
    account_id       UUID NOT NULL,
    date             DATE NOT NULL,
    payee_id         UUID,
    category_id      UUID,
    amount           BIGINT NOT NULL,
    memo             TEXT NOT NULL,
    cleared          TEXT NOT NULL,
    parent_id        UUID,
    transfer_pair_id UUID,
    deleted          BOOLEAN NOT NULL,
    PRIMARY KEY (budget_id, id)
);
CREATE INDEX rm_transactions_account ON rm_transactions (budget_id, account_id);
CREATE INDEX rm_transactions_category ON rm_transactions (budget_id, category_id);

CREATE TABLE rm_month_summary (
    budget_id   UUID NOT NULL,
    category_id UUID NOT NULL,
    month       TEXT NOT NULL,
    assigned    BIGINT NOT NULL,
    activity    BIGINT NOT NULL,
    available   BIGINT NOT NULL,
    PRIMARY KEY (budget_id, category_id, month)
);

CREATE TABLE rm_account_balance (
    budget_id  UUID NOT NULL,
    account_id UUID NOT NULL,
    cleared    BIGINT NOT NULL,
    uncleared  BIGINT NOT NULL,
    PRIMARY KEY (budget_id, account_id)
);

CREATE TABLE rm_rta (
    budget_id UUID NOT NULL,
    month     TEXT NOT NULL,
    amount    BIGINT NOT NULL,
    PRIMARY KEY (budget_id, month)
);
