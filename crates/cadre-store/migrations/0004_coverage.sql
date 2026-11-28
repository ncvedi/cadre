-- Always-on coverage: inbound signals, triggers that turn signals (or a
-- schedule) into tasks, theses with KPIs and kill criteria, outbox delivery
-- bookkeeping, and board notifications so the orchestrator wakes at once.

CREATE TABLE signals (
    id           BIGSERIAL PRIMARY KEY,
    kind         TEXT NOT NULL,          -- filing | transcript | price_move | news | permit | interconnection | custom ...
    entity_id    UUID REFERENCES entities(id),
    payload      JSONB NOT NULL DEFAULT '{}',
    source       TEXT NOT NULL,
    fired_tasks  UUID[] NOT NULL DEFAULT '{}',
    received_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX signals_kind_idx ON signals (kind, received_at DESC);

CREATE TABLE triggers (
    id             UUID PRIMARY KEY,
    project_id     UUID NOT NULL REFERENCES projects(id),
    name           TEXT NOT NULL,
    signal_kind    TEXT,                 -- NULL: schedule-only
    filter         JSONB NOT NULL DEFAULT '{}',
    template       JSONB NOT NULL,       -- title, goal, acceptance, kind, budget_usd, classification, priority, high_stakes
    cooldown_secs  DOUBLE PRECISION NOT NULL DEFAULT 0,
    schedule_secs  DOUBLE PRECISION,     -- fire every N seconds (morning brief, weekly red team)
    enabled        BOOLEAN NOT NULL DEFAULT true,
    last_fired_at  TIMESTAMPTZ,
    fired_count    INT NOT NULL DEFAULT 0,
    created_by     TEXT NOT NULL,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX triggers_kind_idx ON triggers (signal_kind) WHERE enabled;

CREATE TABLE theses (
    id           UUID PRIMARY KEY,
    project_id   UUID NOT NULL REFERENCES projects(id),
    title        TEXT NOT NULL,
    statement    TEXT NOT NULL,
    mechanism    TEXT NOT NULL DEFAULT '',
    positions    TEXT[] NOT NULL DEFAULT '{}',
    premortem    TEXT NOT NULL DEFAULT '',
    status       TEXT NOT NULL DEFAULT 'active',   -- active | at_risk | killed | closed
    confidence   REAL NOT NULL DEFAULT 0.5,
    classification SMALLINT NOT NULL DEFAULT 2,
    created_by   TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- KPIs to watch and kill criteria, each tied to a metric in the metric store.
CREATE TABLE thesis_criteria (
    id            UUID PRIMARY KEY,
    thesis_id     UUID NOT NULL REFERENCES theses(id) ON DELETE CASCADE,
    kind          TEXT NOT NULL,          -- kill | kpi
    description   TEXT NOT NULL,
    entity_id     UUID REFERENCES entities(id),
    metric        TEXT NOT NULL,
    op            TEXT NOT NULL,          -- < <= > >=
    threshold     DOUBLE PRECISION NOT NULL,
    warn_margin   DOUBLE PRECISION NOT NULL DEFAULT 0.1,
    state         TEXT NOT NULL DEFAULT 'unknown',  -- unknown | ok | warning | breached
    last_value    DOUBLE PRECISION,
    last_period   DATE,
    checked_at    TIMESTAMPTZ
);
CREATE INDEX thesis_criteria_metric_idx ON thesis_criteria (entity_id, metric);

CREATE TABLE thesis_evidence (
    id          UUID PRIMARY KEY,
    thesis_id   UUID NOT NULL REFERENCES theses(id) ON DELETE CASCADE,
    claim_id    UUID REFERENCES claims(id),
    direction   TEXT NOT NULL,            -- for | against
    weight      REAL NOT NULL DEFAULT 1,
    note        TEXT NOT NULL,
    author      TEXT NOT NULL,
    tainted     BOOLEAN NOT NULL DEFAULT false,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX thesis_evidence_idx ON thesis_evidence (thesis_id, created_at DESC);

-- Outbox delivery bookkeeping for the webhook adapters.
ALTER TABLE outbox ADD COLUMN attempts INT NOT NULL DEFAULT 0;
ALTER TABLE outbox ADD COLUMN last_error TEXT;
ALTER TABLE outbox ADD COLUMN classification SMALLINT NOT NULL DEFAULT 1;

-- Wake the orchestrator the moment work becomes claimable.
CREATE FUNCTION cadre_board_notify() RETURNS trigger AS $$
BEGIN
    PERFORM pg_notify('cadre_board', NEW.project_id::text);
    RETURN NULL;
END
$$ LANGUAGE plpgsql;

CREATE TRIGGER tasks_board_notify AFTER INSERT OR UPDATE OF state, owner_agent ON tasks
    FOR EACH ROW EXECUTE FUNCTION cadre_board_notify();
