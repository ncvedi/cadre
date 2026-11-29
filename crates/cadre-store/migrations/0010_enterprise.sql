-- Phase 8: multi-pod isolation with row-level security, cloud WORM export
-- bookkeeping, and SSO identities.

-- Pods: separate investment teams sharing one cluster. A project belongs to
-- at most one pod; NULL means firm-wide (visible to every pod).
CREATE TABLE pods (
    name        TEXT PRIMARY KEY,
    max_agents  INT NOT NULL DEFAULT 20,
    description TEXT NOT NULL DEFAULT '',
    created_by  TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
ALTER TABLE projects ADD COLUMN pod TEXT REFERENCES pods(name);
CREATE INDEX projects_pod_idx ON projects (pod);

-- The session's pod comes from `SET cadre.pod = '<name>'` (set by a
-- pod-scoped connection pool). Unset or empty means unscoped (firm admin,
-- the orchestrator of an unpodded deployment): everything is visible, so
-- existing single-pod deployments behave exactly as before.
CREATE FUNCTION cadre_current_pod() RETURNS TEXT
    LANGUAGE sql STABLE AS $$ SELECT nullif(current_setting('cadre.pod', true), '') $$;

-- A project row is visible when unscoped, firm-wide, or in the session's pod.
-- SECURITY DEFINER so the lookup itself is not filtered by the projects policy.
CREATE FUNCTION cadre_project_visible(pid UUID) RETURNS BOOLEAN
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = public AS $$
DECLARE
    p TEXT := cadre_current_pod();
    owner_pod TEXT;
BEGIN
    IF p IS NULL OR pid IS NULL THEN
        RETURN true;
    END IF;
    SELECT pod INTO owner_pod FROM projects WHERE id = pid;
    RETURN owner_pod IS NULL OR owner_pod = p;
END
$$;

ALTER TABLE projects ENABLE ROW LEVEL SECURITY;
ALTER TABLE projects FORCE ROW LEVEL SECURITY;
-- `(SELECT cadre_current_pod())` is an init plan: evaluated once per query, so
-- an unscoped session pays nothing per row.
CREATE POLICY pod_isolation ON projects
    USING ((SELECT cadre_current_pod()) IS NULL OR pod IS NULL OR pod = (SELECT cadre_current_pod()))
    WITH CHECK ((SELECT cadre_current_pod()) IS NULL OR pod = (SELECT cadre_current_pod()));

-- Every project-scoped table: the same barrier through its project.
DO $$
DECLARE
    t TEXT;
BEGIN
    FOREACH t IN ARRAY ARRAY[
        'tasks', 'agents', 'events', 'sources', 'claims', 'memory_entries', 'messages', 'outbox',
        'approvals', 'spawn_requests', 'triggers', 'theses', 'forecasts', 'matrices', 'artifacts',
        'ensembles', 'red_team_runs', 'batch_jobs', 'pull_requests'
    ] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format('CREATE POLICY pod_isolation ON %I USING ((SELECT cadre_current_pod()) IS NULL OR cadre_project_visible(project_id)) WITH CHECK ((SELECT cadre_current_pod()) IS NULL OR cadre_project_visible(project_id))', t);
    END LOOP;
END
$$;

-- Sealed audit batches exported to write-once object storage.
CREATE TABLE worm_exports (
    id           UUID PRIMARY KEY,
    first_seq    BIGINT NOT NULL,
    last_seq     BIGINT NOT NULL,
    events       INT NOT NULL,
    object_key   TEXT NOT NULL,
    sha256       TEXT NOT NULL,
    backend      TEXT NOT NULL,             -- s3 | gcs | dir
    retain_until TIMESTAMPTZ,
    tsa_token    BYTEA,                     -- RFC 3161 TimeStampResp (DER)
    tsa_url      TEXT,
    status       TEXT NOT NULL DEFAULT 'pending',   -- pending | uploaded | failed
    error        TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    uploaded_at  TIMESTAMPTZ
);
CREATE UNIQUE INDEX worm_exports_range_idx ON worm_exports (first_seq);

-- SSO identities seen through OIDC (subject -> operator name), for audit.
CREATE TABLE sso_identities (
    issuer       TEXT NOT NULL,
    subject      TEXT NOT NULL,
    email        TEXT,
    name         TEXT NOT NULL,
    role         TEXT NOT NULL,
    clearance    SMALLINT NOT NULL,
    groups       TEXT[] NOT NULL DEFAULT '{}',
    first_seen   TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (issuer, subject)
);
