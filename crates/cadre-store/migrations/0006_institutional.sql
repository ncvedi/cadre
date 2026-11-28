-- Institutional controls: named operators with per-person tokens, roles and
-- clearances; wall crossings that raise one person's clearance for one
-- project; and a hash chain over the audit log.

CREATE TABLE operators (
    id            UUID PRIMARY KEY,
    name          TEXT NOT NULL UNIQUE,
    role          TEXT NOT NULL,            -- viewer | analyst | pm | compliance | admin
    clearance     SMALLINT NOT NULL,
    token_sha256  TEXT NOT NULL UNIQUE,
    active        BOOLEAN NOT NULL DEFAULT true,
    created_by    TEXT NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at  TIMESTAMPTZ
);

CREATE TABLE wall_crossings (
    id           UUID PRIMARY KEY,
    operator_id  UUID NOT NULL REFERENCES operators(id),
    project_id   UUID NOT NULL REFERENCES projects(id),
    reason       TEXT NOT NULL,
    approved_by  TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    ended_at     TIMESTAMPTZ,
    ended_by     TEXT
);
CREATE INDEX wall_crossings_active_idx ON wall_crossings (operator_id, project_id) WHERE ended_at IS NULL;

-- Tamper evidence. A sealer appends each event, in commit-safe order, to a
-- SHA-256 chain: hash = sha256(prev_hash | canonical event). Editing or
-- deleting a sealed event (which the append-only trigger already refuses to
-- anyone short of a superuser disabling it) breaks every later link.
CREATE TABLE event_seals (
    seq         BIGSERIAL PRIMARY KEY,
    event_id    BIGINT NOT NULL UNIQUE,
    prev_hash   TEXT NOT NULL,
    hash        TEXT NOT NULL,
    sealed_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TRIGGER event_seals_no_update BEFORE UPDATE OR DELETE ON event_seals
    FOR EACH ROW EXECUTE FUNCTION cadre_events_append_only();
CREATE TRIGGER event_seals_no_truncate BEFORE TRUNCATE ON event_seals
    FOR EACH STATEMENT EXECUTE FUNCTION cadre_events_append_only();
