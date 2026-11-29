-- Phase 7: analyst deliverables (workbooks, memos), prime-broker
-- reconciliation, delivery adapter bookkeeping and pull-request tracking.

-- Generated files (verified workbooks, IC memos, tear sheets).
CREATE TABLE artifacts (
    id              UUID PRIMARY KEY,
    project_id      UUID NOT NULL REFERENCES projects(id),
    task_id         UUID REFERENCES tasks(id),
    kind            TEXT NOT NULL,          -- workbook | memo
    name            TEXT NOT NULL,
    content_type    TEXT NOT NULL,
    bytes           BYTEA NOT NULL,
    meta            JSONB NOT NULL DEFAULT '{}',
    classification  SMALLINT NOT NULL DEFAULT 1,
    created_by      TEXT NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX artifacts_project_idx ON artifacts (project_id, created_at DESC);

CREATE TABLE recon_runs (
    id          UUID PRIMARY KEY,
    book        TEXT NOT NULL REFERENCES books(name),
    source      TEXT NOT NULL,              -- file name or "api"
    as_of       DATE,
    positions   INT NOT NULL,
    breaks      INT NOT NULL,
    summary     JSONB NOT NULL DEFAULT '{}',
    created_by  TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (book, source)
);

CREATE TABLE recon_breaks (
    run_id      UUID NOT NULL REFERENCES recon_runs(id) ON DELETE CASCADE,
    instrument  TEXT NOT NULL,
    kind        TEXT NOT NULL,              -- missing_at_pb | missing_in_book | quantity | price | cash
    ours        DOUBLE PRECISION,
    theirs      DOUBLE PRECISION,
    difference  DOUBLE PRECISION,
    note        TEXT NOT NULL DEFAULT ''
);
CREATE INDEX recon_breaks_run_idx ON recon_breaks (run_id);

-- Which approvals have been announced to an interactive channel (Slack).
CREATE TABLE approval_notices (
    approval_id  UUID PRIMARY KEY REFERENCES approvals(id) ON DELETE CASCADE,
    outbox_id    BIGINT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Merge queue via a code host: pull requests opened for reviewed work.
ALTER TABLE projects ADD COLUMN pr_provider TEXT;          -- github | gitlab | NULL (local merge)
ALTER TABLE projects ADD COLUMN pr_repo TEXT;              -- owner/name (GitHub) or project id/path (GitLab)
ALTER TABLE projects ADD COLUMN pr_remote TEXT;            -- git remote name or URL to push to
ALTER TABLE projects ADD COLUMN pr_auto_merge BOOLEAN NOT NULL DEFAULT false;

CREATE TABLE pull_requests (
    task_id       UUID PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    project_id    UUID NOT NULL REFERENCES projects(id),
    provider      TEXT NOT NULL,
    number        BIGINT NOT NULL,
    url           TEXT NOT NULL,
    branch        TEXT NOT NULL,
    head_sha      TEXT NOT NULL,
    state         TEXT NOT NULL DEFAULT 'open',   -- open | merged | closed
    checks        TEXT NOT NULL DEFAULT 'pending',-- pending | success | failure
    last_review_id BIGINT,
    last_checked  TIMESTAMPTZ,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
