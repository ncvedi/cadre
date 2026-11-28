-- Research substrate: entities and their graph, source documents, claims with
-- provenance, and a bitemporal metric store (what was true when, and when we
-- learned it), so as-of queries never see the future.

CREATE TABLE entities (
    id          UUID PRIMARY KEY,
    kind        TEXT NOT NULL,            -- issuer | person | facility | product | contract | lab | other
    name        TEXT NOT NULL,
    ticker      TEXT,
    exchange    TEXT,
    cik         TEXT,
    figi        TEXT,
    isin        TEXT,
    cusip       TEXT,
    lei         TEXT,
    aliases     TEXT[] NOT NULL DEFAULT '{}',
    parent_id   UUID REFERENCES entities(id),
    attrs       JSONB NOT NULL DEFAULT '{}',
    created_by  TEXT NOT NULL DEFAULT 'human',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX entities_name_idx ON entities (lower(name));
CREATE INDEX entities_ticker_idx ON entities (upper(ticker));
CREATE INDEX entities_cik_idx ON entities (cik);
CREATE INDEX entities_parent_idx ON entities (parent_id);
CREATE INDEX entities_aliases_idx ON entities USING GIN (aliases);

-- Typed, sourced relationships: supplies, customer_of, owns, builds, powers,
-- competes_with, located_in, ... The supply-chain graph lives here.
CREATE TABLE entity_edges (
    id          UUID PRIMARY KEY,
    src         UUID NOT NULL REFERENCES entities(id),
    dst         UUID NOT NULL REFERENCES entities(id),
    kind        TEXT NOT NULL,
    weight      DOUBLE PRECISION,
    attrs       JSONB NOT NULL DEFAULT '{}',
    source_id   UUID,
    valid_from  DATE,
    valid_to    DATE,
    created_by  TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (src, dst, kind)
);
CREATE INDEX entity_edges_dst_idx ON entity_edges (dst, kind);

-- Source documents: filings, transcripts, web pages, notes, expert calls.
-- project_id NULL means firm-wide (for example SEC filings).
CREATE TABLE sources (
    id              UUID PRIMARY KEY,
    project_id      UUID REFERENCES projects(id),
    kind            TEXT NOT NULL,        -- filing | transcript | web | note | dataset | expert_call | xbrl | other
    title           TEXT NOT NULL,
    url             TEXT,
    publisher       TEXT,
    entity_id       UUID REFERENCES entities(id),
    published_at    TIMESTAMPTZ,
    retrieved_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    content         TEXT NOT NULL,
    content_sha256  TEXT NOT NULL,
    classification  SMALLINT NOT NULL DEFAULT 0,
    tainted         BOOLEAN NOT NULL DEFAULT false,
    license         TEXT,
    added_by        TEXT NOT NULL,
    tsv             TSVECTOR GENERATED ALWAYS AS (
                        to_tsvector('english', title || ' ' || left(content, 1000000))) STORED
);
CREATE UNIQUE INDEX sources_dedupe_idx ON sources (coalesce(project_id, '00000000-0000-0000-0000-000000000000'::uuid), content_sha256);
CREATE INDEX sources_tsv_idx ON sources USING GIN (tsv);
CREATE INDEX sources_entity_idx ON sources (entity_id, published_at DESC);

-- Atomic, sourced assertions. A claim is either quoted (source + quote, and the
-- value must appear in the quote) or derived (formula over other claims).
CREATE TABLE claims (
    id              UUID PRIMARY KEY,
    project_id      UUID NOT NULL REFERENCES projects(id),
    task_id         UUID REFERENCES tasks(id),
    entity_id       UUID REFERENCES entities(id),
    metric          TEXT,
    statement       TEXT NOT NULL,
    value           DOUBLE PRECISION,
    unit            TEXT,
    period          TEXT,
    period_end      DATE,
    source_id       UUID REFERENCES sources(id),
    quote           TEXT,
    span_start      INT,
    span_end        INT,
    formula         TEXT,
    inputs          JSONB NOT NULL DEFAULT '{}',
    status          TEXT NOT NULL DEFAULT 'unverified',  -- unverified | verified | failed | superseded
    verify_note     TEXT NOT NULL DEFAULT '',
    confidence      REAL,
    classification  SMALLINT NOT NULL DEFAULT 1,
    tainted         BOOLEAN NOT NULL DEFAULT false,
    author          TEXT NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX claims_task_idx ON claims (task_id);
CREATE INDEX claims_entity_idx ON claims (entity_id, metric);
CREATE INDEX claims_project_idx ON claims (project_id, created_at DESC);

-- Bitemporal metric store. valid_at: when the value became true/public (for a
-- filing, its filing date). known_at: when cadre learned it. An as-of query
-- at time T sees rows with valid_at <= T AND known_at <= T, and for each
-- (entity, metric, period_end) the most recently known one.
CREATE TABLE metric_points (
    id              BIGSERIAL PRIMARY KEY,
    entity_id       UUID REFERENCES entities(id),
    metric          TEXT NOT NULL,
    period_end      DATE NOT NULL,
    period          TEXT,
    value           DOUBLE PRECISION NOT NULL,
    unit            TEXT,
    valid_at        TIMESTAMPTZ NOT NULL,
    known_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    claim_id        UUID REFERENCES claims(id),
    source_id       UUID REFERENCES sources(id),
    classification  SMALLINT NOT NULL DEFAULT 0,
    author          TEXT NOT NULL
);
CREATE INDEX metric_points_lookup_idx ON metric_points (entity_id, metric, period_end, known_at DESC);
CREATE UNIQUE INDEX metric_points_dedupe_idx ON metric_points (coalesce(entity_id, '00000000-0000-0000-0000-000000000000'::uuid), metric, period_end, value, valid_at);

-- Memory gets real full-text search instead of LIKE.
ALTER TABLE memory_entries ADD COLUMN tsv TSVECTOR
    GENERATED ALWAYS AS (to_tsvector('english', title || ' ' || body)) STORED;
CREATE INDEX memory_tsv_idx ON memory_entries USING GIN (tsv);

-- Analysis deliverables must cite their numbers (on by default).
ALTER TABLE projects ADD COLUMN require_citations BOOLEAN NOT NULL DEFAULT true;
