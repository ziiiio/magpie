-- Compacted BudgetState snapshots (ARCHITECTURE § 7): bootstrap = snapshot
-- + tail events with seq > snapshots.seq. Mirror of the sqlite migration —
-- change both or neither.
CREATE TABLE snapshots (
    budget_id  UUID        NOT NULL,
    seq        BIGINT      NOT NULL,
    state_json JSONB       NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (budget_id, seq)
);
