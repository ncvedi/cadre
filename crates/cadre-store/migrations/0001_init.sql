-- cadre schema v1. Postgres is the source of truth for the board, the event log,
-- agent steps (durable execution), memory, messages, approvals and samples.

CREATE TABLE tenants (
    id          UUID PRIMARY KEY,
    name        TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE projects (
    id               UUID PRIMARY KEY,
    tenant_id        UUID NOT NULL REFERENCES tenants(id),
    name             TEXT NOT NULL,
    goal             TEXT NOT NULL DEFAULT '',
    spec             TEXT NOT NULL DEFAULT '',
    spec_version     INT  NOT NULL DEFAULT 0,
    summary          TEXT NOT NULL DEFAULT '',
    budget_micros    BIGINT NOT NULL,
    spent_micros     BIGINT NOT NULL DEFAULT 0,
    max_agents       INT  NOT NULL DEFAULT 5,
    max_agents_cap   INT  NOT NULL DEFAULT 20,
    status           TEXT NOT NULL DEFAULT 'active',
    repo_path        TEXT,
    base_branch      TEXT NOT NULL DEFAULT 'main',
    test_command     TEXT,
    sample_rate      REAL NOT NULL DEFAULT 0.1,
    restricted_names TEXT[] NOT NULL DEFAULT '{}',
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE tasks (
    id                UUID PRIMARY KEY,
    project_id        UUID NOT NULL REFERENCES projects(id),
    parent_id         UUID REFERENCES tasks(id),
    title             TEXT NOT NULL,
    goal              TEXT NOT NULL,
    acceptance        TEXT NOT NULL DEFAULT '',
    kind              TEXT NOT NULL,
    state             TEXT NOT NULL,
    priority          INT  NOT NULL DEFAULT 0,
    classification    SMALLINT NOT NULL DEFAULT 1,
    high_stakes       BOOLEAN NOT NULL DEFAULT false,
    budget_micros     BIGINT NOT NULL,
    spent_micros      BIGINT NOT NULL DEFAULT 0,
    owner_agent       UUID,
    lease_expires_at  TIMESTAMPTZ,
    attempts          INT NOT NULL DEFAULT 0,
    review_rounds     INT NOT NULL DEFAULT 0,
    loop_count        INT NOT NULL DEFAULT 0,
    escalated         BOOLEAN NOT NULL DEFAULT false,
    checks_passed     BOOLEAN NOT NULL DEFAULT false,
    handoff_note      TEXT NOT NULL DEFAULT '',
    progress_note     TEXT NOT NULL DEFAULT '',
    evidence          JSONB NOT NULL DEFAULT '{}',
    review_notes      TEXT NOT NULL DEFAULT '',
    branch            TEXT,
    created_by        TEXT NOT NULL DEFAULT 'human',
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX tasks_claim_idx ON tasks (state, kind, priority DESC, created_at) WHERE owner_agent IS NULL;
CREATE INDEX tasks_project_idx ON tasks (project_id, state);
CREATE INDEX tasks_parent_idx ON tasks (parent_id);
CREATE INDEX tasks_lease_idx ON tasks (lease_expires_at) WHERE lease_expires_at IS NOT NULL;

CREATE TABLE task_deps (
    task_id     UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    depends_on  UUID NOT NULL REFERENCES tasks(id),
    PRIMARY KEY (task_id, depends_on)
);
CREATE INDEX task_deps_rev_idx ON task_deps (depends_on);

CREATE TABLE agents (
    id              UUID PRIMARY KEY,
    project_id      UUID NOT NULL REFERENCES projects(id),
    role            TEXT NOT NULL,
    task_id         UUID REFERENCES tasks(id),
    status          TEXT NOT NULL,           -- running | stopping | done | failed | stopped
    clearance       SMALLINT NOT NULL,
    max_label       SMALLINT NOT NULL DEFAULT 0,  -- highest label this agent has seen
    tainted         BOOLEAN NOT NULL DEFAULT false, -- has read untrusted content
    model           TEXT NOT NULL,
    started_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_step_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    stopped_reason  TEXT
);
CREATE INDEX agents_status_idx ON agents (status, project_id);

-- Durable execution: every model call and tool call is a recorded step, so a
-- restarted agent replays its steps and continues after the last one.
CREATE TABLE agent_steps (
    agent_id     UUID NOT NULL REFERENCES agents(id),
    seq          INT  NOT NULL,
    kind         TEXT NOT NULL,              -- brief | model | tool | handoff | nudge
    payload      JSONB NOT NULL,
    model        TEXT,
    tokens_in    BIGINT NOT NULL DEFAULT 0,
    tokens_out   BIGINT NOT NULL DEFAULT 0,
    cache_read   BIGINT NOT NULL DEFAULT 0,
    cache_write  BIGINT NOT NULL DEFAULT 0,
    cost_micros  BIGINT NOT NULL DEFAULT 0,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (agent_id, seq)
);

-- Append-only event log: every model call, tool call, message, task change,
-- label change and approval. Updates and deletes are refused by trigger.
CREATE TABLE events (
    id              BIGSERIAL PRIMARY KEY,
    project_id      UUID,
    task_id         UUID,
    agent_id        UUID,
    actor           TEXT NOT NULL,
    kind            TEXT NOT NULL,
    classification  SMALLINT NOT NULL DEFAULT 0,
    payload         JSONB NOT NULL DEFAULT '{}',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX events_project_idx ON events (project_id, id);
CREATE INDEX events_task_idx ON events (task_id, id);
CREATE INDEX events_agent_idx ON events (agent_id, id);

CREATE FUNCTION cadre_events_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'events are append-only';
END
$$ LANGUAGE plpgsql;

CREATE TRIGGER events_no_update BEFORE UPDATE OR DELETE ON events
    FOR EACH ROW EXECUTE FUNCTION cadre_events_append_only();
CREATE TRIGGER events_no_truncate BEFORE TRUNCATE ON events
    FOR EACH STATEMENT EXECUTE FUNCTION cadre_events_append_only();

CREATE TABLE memory_entries (
    id              UUID PRIMARY KEY,
    project_id      UUID NOT NULL REFERENCES projects(id),
    kind            TEXT NOT NULL,           -- decision | convention | known_issue | glossary | howto | note
    title           TEXT NOT NULL,
    body            TEXT NOT NULL,
    classification  SMALLINT NOT NULL,
    tainted         BOOLEAN NOT NULL DEFAULT false,
    author          TEXT NOT NULL,
    task_id         UUID,
    superseded_by   UUID,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX memory_project_idx ON memory_entries (project_id, created_at DESC);

CREATE TABLE messages (
    id              BIGSERIAL PRIMARY KEY,
    project_id      UUID NOT NULL REFERENCES projects(id),
    channel         TEXT NOT NULL,
    sender          TEXT NOT NULL,
    recipient       TEXT,
    task_id         UUID,
    body            TEXT NOT NULL,
    classification  SMALLINT NOT NULL,
    tainted         BOOLEAN NOT NULL DEFAULT false,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX messages_channel_idx ON messages (project_id, channel, id);

CREATE TABLE approvals (
    id           UUID PRIMARY KEY,
    project_id   UUID NOT NULL REFERENCES projects(id),
    task_id      UUID NOT NULL REFERENCES tasks(id),
    agent_id     UUID NOT NULL,
    tool         TEXT NOT NULL,
    args         JSONB NOT NULL,
    reason       TEXT NOT NULL,
    status       TEXT NOT NULL DEFAULT 'pending',  -- pending | approved | rejected | expired
    result       TEXT,
    decided_by   TEXT,
    decided_at   TIMESTAMPTZ,
    expires_at   TIMESTAMPTZ NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX approvals_status_idx ON approvals (status, expires_at);

CREATE TABLE spawn_requests (
    id             UUID PRIMARY KEY,
    project_id     UUID NOT NULL REFERENCES projects(id),
    requested_by   UUID,
    role           TEXT NOT NULL,
    count          INT NOT NULL,
    reason         TEXT NOT NULL DEFAULT '',
    status         TEXT NOT NULL DEFAULT 'pending',  -- pending | approved | rejected
    decision_note  TEXT,
    decided_at     TIMESTAMPTZ,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Human sampling: a share of accepted tasks is checked by people. The share
-- they agree with is the confirmed acceptance rate.
CREATE TABLE samples (
    task_id      UUID PRIMARY KEY REFERENCES tasks(id),
    project_id   UUID NOT NULL REFERENCES projects(id),
    verdict      TEXT NOT NULL DEFAULT 'pending',  -- pending | agree | disagree
    notes        TEXT NOT NULL DEFAULT '',
    decided_by   TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    decided_at   TIMESTAMPTZ
);

-- External sends that passed approval. Adapters (email, Slack) read from here.
CREATE TABLE outbox (
    id           BIGSERIAL PRIMARY KEY,
    project_id   UUID NOT NULL REFERENCES projects(id),
    task_id      UUID,
    destination  TEXT NOT NULL,
    body         TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    delivered_at TIMESTAMPTZ
);
