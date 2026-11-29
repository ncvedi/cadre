-- Migration 0011: Multi-asset core engine, vertical packs, tensor bitemporal metrics,
-- market-relative forecast calibration, quant trial registry & holdout vault,
-- execution envelopes, catalyst calendar, prompt canary versions, and mid-flight steering.

-- 1. Generalize positions for all asset classes (Track C).
ALTER TABLE positions
    ADD COLUMN IF NOT EXISTS asset_class     TEXT NOT NULL DEFAULT 'equity',
    ADD COLUMN IF NOT EXISTS instrument_type TEXT NOT NULL DEFAULT 'delta_one',
    ADD COLUMN IF NOT EXISTS venue           TEXT,
    ADD COLUMN IF NOT EXISTS expiry_at       TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS settlement_type TEXT,
    ADD COLUMN IF NOT EXISTS terms           JSONB NOT NULL DEFAULT '{}';
CREATE INDEX IF NOT EXISTS positions_asset_class_idx ON positions (book, asset_class);

-- 2. Multi-dimensional bitemporal tensor metrics & actual/house/consensus series (Tracks A3, C, E, F, G).
ALTER TABLE metric_points
    ADD COLUMN IF NOT EXISTS dims        JSONB NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS series_kind TEXT NOT NULL DEFAULT 'actual';
CREATE INDEX IF NOT EXISTS metric_points_dims_idx ON metric_points USING GIN (dims);
CREATE INDEX IF NOT EXISTS metric_points_series_idx ON metric_points (entity_id, metric, series_kind, period_end, known_at DESC);

-- 3. Market-relative calibration & CLV columns on forecasts (Track D2).
ALTER TABLE forecasts
    ADD COLUMN IF NOT EXISTS market_prob       DOUBLE PRECISION,
    ADD COLUMN IF NOT EXISTS closing_line_prob DOUBLE PRECISION,
    ADD COLUMN IF NOT EXISTS fee_bps           DOUBLE PRECISION NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS category          TEXT,
    ADD COLUMN IF NOT EXISTS brier_skill       DOUBLE PRECISION,
    ADD COLUMN IF NOT EXISTS clv_edge          DOUBLE PRECISION;
CREATE INDEX IF NOT EXISTS forecasts_category_idx ON forecasts (category) WHERE status = 'resolved';

-- 4. Vertical packs enabled per project (Track C).
CREATE TABLE IF NOT EXISTS enabled_packs (
    project_id  UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    pack_id     TEXT NOT NULL,
    config      JSONB NOT NULL DEFAULT '{}',
    enabled_by  TEXT NOT NULL,
    enabled_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, pack_id)
);

-- 5. Global Trial Registry & Holdout Data Vault (Track B1).
CREATE TABLE IF NOT EXISTS trial_registry (
    id                 UUID PRIMARY KEY,
    project_id         UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    hypothesis         TEXT NOT NULL,
    author             TEXT NOT NULL,
    git_sha            TEXT,
    data_snapshot_id   TEXT,
    observed_sharpe    DOUBLE PRECISION NOT NULL,
    n_obs              INT NOT NULL DEFAULT 252,
    skewness           DOUBLE PRECISION NOT NULL DEFAULT 0,
    kurtosis           DOUBLE PRECISION NOT NULL DEFAULT 3,
    p_value            DOUBLE PRECISION,
    lookahead_clean    BOOLEAN NOT NULL DEFAULT true,
    params             JSONB NOT NULL DEFAULT '{}',
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS trial_registry_project_idx ON trial_registry (project_id, created_at DESC);

CREATE TABLE IF NOT EXISTS holdout_vaults (
    project_id          UUID PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    partition_hash      TEXT NOT NULL,
    max_queries         INT NOT NULL DEFAULT 5,
    queries_used        INT NOT NULL DEFAULT 0,
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- 6. Versioned role prompts & canary A/B rollouts (Track X3).
CREATE TABLE IF NOT EXISTS prompt_versions (
    id              UUID PRIMARY KEY,
    role_name       TEXT NOT NULL,
    version         INT NOT NULL,
    prompt_text     TEXT NOT NULL,
    canary_weight   DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    active          BOOLEAN NOT NULL DEFAULT false,
    created_by      TEXT NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (role_name, version)
);

-- 7. Policy-bounded pre-authorized execution envelopes (Track C & D).
CREATE TABLE IF NOT EXISTS execution_envelopes (
    id                  UUID PRIMARY KEY,
    project_id          UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name                TEXT NOT NULL,
    asset_class         TEXT NOT NULL,
    max_order_usd       DOUBLE PRECISION NOT NULL,
    max_daily_usd       DOUBLE PRECISION NOT NULL,
    daily_used_usd      DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    min_edge_bps        DOUBLE PRECISION NOT NULL DEFAULT 150.0,
    max_ambiguity_score INT NOT NULL DEFAULT 25,
    enabled             BOOLEAN NOT NULL DEFAULT false,
    kill_switch         BOOLEAN NOT NULL DEFAULT false,
    updated_by          TEXT NOT NULL,
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (project_id, name)
);

-- 8. Catalyst calendar (Tracks A3, D3, E2, F1).
CREATE TABLE IF NOT EXISTS catalyst_events (
    id              UUID PRIMARY KEY,
    project_id      UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    asset_class     TEXT NOT NULL DEFAULT 'equity',
    entity_ref      TEXT NOT NULL,
    title           TEXT NOT NULL,
    event_kind      TEXT NOT NULL, -- earnings | fomc | eia | wasde | pdufa | fnd | resolution | court | unlock
    scheduled_at    TIMESTAMPTZ NOT NULL,
    pre_days        INT NOT NULL DEFAULT 5,
    metadata        JSONB NOT NULL DEFAULT '{}',
    status          TEXT NOT NULL DEFAULT 'scheduled', -- scheduled | pre_triggered | completed
    created_by      TEXT NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS catalyst_events_due_idx ON catalyst_events (project_id, scheduled_at);

-- 9. Interactive mid-flight steering (Pause / Nudge / Inject) (Track X2).
CREATE TABLE IF NOT EXISTS agent_steering (
    id          BIGSERIAL PRIMARY KEY,
    agent_id    UUID NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL, -- pause | resume | nudge
    message     TEXT NOT NULL DEFAULT '',
    issued_by   TEXT NOT NULL,
    consumed    BOOLEAN NOT NULL DEFAULT false,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS agent_steering_pending_idx ON agent_steering (agent_id, consumed) WHERE consumed = false;
