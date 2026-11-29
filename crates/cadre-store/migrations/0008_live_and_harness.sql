-- Phase 6: live data pollers, test-time compute (ensembles, red team),
-- message batches, walk-forward backtests and harness telemetry.

-- What pollers have already seen, so each new filing or print signals once.
CREATE TABLE poller_seen (
    source   TEXT NOT NULL,              -- edgar | prices | ...
    key      TEXT NOT NULL,              -- accession number, ticker@timestamp ...
    seen_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (source, key)
);

CREATE TABLE poller_state (
    name      TEXT PRIMARY KEY,
    last_run  TIMESTAMPTZ,
    last_ok   TIMESTAMPTZ,
    last_error TEXT,
    stats     JSONB NOT NULL DEFAULT '{}'
);

-- Per-task execution options that are not part of the task's identity:
-- a forced model (ensemble members), a point-in-time fence (backtests: tools
-- see nothing published after as_of), and the ensemble a task belongs to.
CREATE TABLE task_options (
    task_id      UUID PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    model        TEXT,
    as_of        TIMESTAMPTZ,
    ensemble_id  UUID,
    member_index INT,
    prompt_variant TEXT
);

CREATE TABLE ensembles (
    id           UUID PRIMARY KEY,
    project_id   UUID NOT NULL REFERENCES projects(id),
    title        TEXT NOT NULL,
    goal         TEXT NOT NULL,
    members      UUID[] NOT NULL,
    judge_task   UUID NOT NULL REFERENCES tasks(id),
    models       TEXT[] NOT NULL DEFAULT '{}',
    tolerance    DOUBLE PRECISION NOT NULL DEFAULT 0.02,
    report       JSONB,
    created_by   TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Adversarial review: a red-team task attached to a thesis, proposal or task,
-- scored on contradicting evidence it surfaces.
CREATE TABLE red_team_runs (
    id           UUID PRIMARY KEY,
    project_id   UUID NOT NULL REFERENCES projects(id),
    task_id      UUID NOT NULL REFERENCES tasks(id),
    target_kind  TEXT NOT NULL,          -- thesis | proposal | task
    target_id    UUID NOT NULL,
    score        DOUBLE PRECISION,
    contradicting_sources INT,
    against_evidence INT,
    verified_against INT,
    scored_at    TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (target_kind, target_id, task_id)
);
CREATE INDEX red_team_target_idx ON red_team_runs (target_kind, target_id);

-- Anthropic Message Batches: one row per submitted batch, one per request.
CREATE TABLE batch_jobs (
    id            UUID PRIMARY KEY,
    project_id    UUID REFERENCES projects(id),
    name          TEXT NOT NULL,
    provider_id   TEXT,                  -- msgbatch_...
    status        TEXT NOT NULL DEFAULT 'pending',  -- pending | submitted | in_progress | ended | failed | canceled
    model         TEXT NOT NULL,
    request_count INT NOT NULL DEFAULT 0,
    succeeded     INT NOT NULL DEFAULT 0,
    errored       INT NOT NULL DEFAULT 0,
    cost_micros   BIGINT NOT NULL DEFAULT 0,
    error         TEXT,
    created_by    TEXT NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    submitted_at  TIMESTAMPTZ,
    ended_at      TIMESTAMPTZ
);

CREATE TABLE batch_requests (
    job_id       UUID NOT NULL REFERENCES batch_jobs(id) ON DELETE CASCADE,
    custom_id    TEXT NOT NULL,
    params       JSONB NOT NULL,
    source_id    UUID REFERENCES sources(id),
    status       TEXT NOT NULL DEFAULT 'pending',  -- pending | succeeded | errored | canceled | expired
    result       JSONB,
    output_text  TEXT,
    usage        JSONB,
    cost_micros  BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (job_id, custom_id)
);

CREATE TABLE backtest_runs (
    id          UUID PRIMARY KEY,
    name        TEXT NOT NULL,
    config      JSONB NOT NULL,
    status      TEXT NOT NULL DEFAULT 'running',
    report      JSONB,
    created_by  TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ
);

-- Harness telemetry: failure modes tagged per agent session.
CREATE TABLE session_tags (
    agent_id    UUID NOT NULL,
    task_id     UUID,
    project_id  UUID,
    tag         TEXT NOT NULL,          -- looped | stalled | citation_rejected | reviewer_rejected | budget_exhausted | tool_errors | refused | clean
    detail      JSONB NOT NULL DEFAULT '{}',
    tagged_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (agent_id, tag)
);
CREATE INDEX session_tags_project_idx ON session_tags (project_id, tag);
