-- The append-only event log (ARCHITECTURE § 6.1), server side.
-- Forward-only: never edit an applied migration (CLAUDE.md hard rule 8).
-- `seq` is assigned per budget on ingest (advisory lock, magpie-server);
-- rows the server stores always have it, but the column stays nullable so
-- the schema mirrors the client's shape.
CREATE TABLE events (
    id          UUID        NOT NULL PRIMARY KEY,
    budget_id   UUID        NOT NULL,
    device_id   UUID        NOT NULL,
    lamport     BIGINT      NOT NULL,
    seq         BIGINT,
    kind_json   JSONB       NOT NULL,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX events_budget_seq
    ON events (budget_id, seq) WHERE seq IS NOT NULL;

CREATE INDEX events_budget_pending
    ON events (budget_id, lamport) WHERE seq IS NULL;
