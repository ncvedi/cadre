-- Decisions and risk: a forecast ledger scored against the metric store, the
-- book of positions with per-book risk settings, named stress scenarios, and
-- model routes chosen from calibration results.

CREATE TABLE forecasts (
    id              UUID PRIMARY KEY,
    project_id      UUID NOT NULL REFERENCES projects(id),
    task_id         UUID REFERENCES tasks(id),
    author          TEXT NOT NULL,
    role            TEXT NOT NULL,
    model           TEXT NOT NULL,
    question        TEXT NOT NULL,
    entity_id       UUID REFERENCES entities(id),
    metric          TEXT NOT NULL,
    period_end      DATE NOT NULL,
    kind            TEXT NOT NULL,          -- numeric | binary
    point           DOUBLE PRECISION,       -- numeric: best estimate
    p10             DOUBLE PRECISION,       -- numeric: 80% interval
    p90             DOUBLE PRECISION,
    op              TEXT,                   -- binary: metric op threshold
    threshold       DOUBLE PRECISION,
    probability     DOUBLE PRECISION,       -- binary: P(condition is true)
    rationale       TEXT NOT NULL DEFAULT '',
    status          TEXT NOT NULL DEFAULT 'open',  -- open | resolved | void
    actual          DOUBLE PRECISION,
    outcome         BOOLEAN,
    brier           DOUBLE PRECISION,
    log_score       DOUBLE PRECISION,
    abs_pct_error   DOUBLE PRECISION,
    in_interval     BOOLEAN,
    classification  SMALLINT NOT NULL DEFAULT 2,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    resolved_at     TIMESTAMPTZ
);
CREATE INDEX forecasts_open_idx ON forecasts (status, period_end) WHERE status = 'open';
CREATE INDEX forecasts_calibration_idx ON forecasts (role, model) WHERE status = 'resolved';

CREATE TABLE books (
    name        TEXT PRIMARY KEY,
    nav         DOUBLE PRECISION NOT NULL,
    settings    JSONB NOT NULL DEFAULT '{}',
    updated_by  TEXT NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE positions (
    id               UUID PRIMARY KEY,
    book             TEXT NOT NULL REFERENCES books(name),
    instrument       TEXT NOT NULL,
    entity_id        UUID REFERENCES entities(id),
    quantity         DOUBLE PRECISION NOT NULL,
    price            DOUBLE PRECISION NOT NULL,
    multiplier       DOUBLE PRECISION NOT NULL DEFAULT 1,
    beta             DOUBLE PRECISION NOT NULL DEFAULT 1,
    adv              DOUBLE PRECISION,        -- average daily volume, in units of the instrument
    themes           TEXT[] NOT NULL DEFAULT '{}',
    option_type      TEXT,                    -- call | put | NULL for delta-one
    underlying_price DOUBLE PRECISION,
    delta            DOUBLE PRECISION,
    gamma            DOUBLE PRECISION,
    vega             DOUBLE PRECISION,
    updated_by       TEXT NOT NULL,
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX positions_book_idx ON positions (book);

CREATE TABLE scenarios (
    id           UUID PRIMARY KEY,
    name         TEXT NOT NULL UNIQUE,
    description  TEXT NOT NULL DEFAULT '',
    shocks       JSONB NOT NULL,              -- {"market": -0.1, "themes": {"ai_compute": -0.35}, "vol": 0.2}
    created_by   TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- A person's routing decision, made from the calibration report: which model
-- a role uses for a task kind.
CREATE TABLE model_routes (
    role        TEXT NOT NULL,
    task_kind   TEXT NOT NULL,
    model       TEXT NOT NULL,
    reason      TEXT NOT NULL DEFAULT '',
    set_by      TEXT NOT NULL,
    set_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (role, task_kind)
);
