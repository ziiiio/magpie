-- The append-only event log (ARCHITECTURE § 6.1), client side.
-- Forward-only: never edit an applied migration (CLAUDE.md hard rule 8).
-- UUIDs are TEXT on SQLite; `seq` is NULL while an event is pending upload.
CREATE TABLE events (
    id          TEXT    NOT NULL PRIMARY KEY,
    budget_id   TEXT    NOT NULL,
    device_id   TEXT    NOT NULL,
    lamport     INTEGER NOT NULL,
    seq         INTEGER,
    kind_json   TEXT    NOT NULL,
    received_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE UNIQUE INDEX events_budget_seq
    ON events (budget_id, seq) WHERE seq IS NOT NULL;

CREATE INDEX events_budget_pending
    ON events (budget_id, lamport) WHERE seq IS NULL;
