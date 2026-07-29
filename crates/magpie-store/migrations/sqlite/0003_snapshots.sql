-- Compacted BudgetState snapshots (ARCHITECTURE § 7): bootstrap = snapshot
-- + tail events with seq > snapshots.seq. Mirror of the postgres migration —
-- change both or neither.
CREATE TABLE snapshots (
    budget_id  TEXT    NOT NULL,
    seq        INTEGER NOT NULL,
    state_json TEXT    NOT NULL,
    created_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (budget_id, seq)
);
