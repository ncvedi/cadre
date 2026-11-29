-- Phase 5: document intelligence. Layout segments (pages, tables, cells,
-- footnotes, transcript turns) over stored sources; embeddings for hybrid
-- retrieval (pgvector when the extension is available, exact search
-- otherwise); research matrices whose cells are verified claims; persisted
-- filing redlines.

ALTER TABLE sources ADD COLUMN format TEXT;            -- html | pdf | text | transcript
ALTER TABLE sources ADD COLUMN pages INT;

CREATE TABLE source_segments (
    id          BIGSERIAL PRIMARY KEY,
    source_id   UUID NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    seq         INT NOT NULL,
    kind        TEXT NOT NULL,                         -- heading | paragraph | table_cell | footnote | turn
    page        INT NOT NULL DEFAULT 1,
    char_start  INT NOT NULL,
    char_end    INT NOT NULL,
    table_no    INT,
    row_no      INT,
    col_no      INT,
    bbox        REAL[],
    attrs       JSONB NOT NULL DEFAULT '{}'
);
CREATE INDEX source_segments_lookup_idx ON source_segments (source_id, char_start);
CREATE INDEX source_segments_page_idx ON source_segments (source_id, page);

-- Where a verified quote sits in the original text, and the segment holding it.
ALTER TABLE claims ADD COLUMN src_start INT;
ALTER TABLE claims ADD COLUMN src_end INT;
ALTER TABLE claims ADD COLUMN page INT;
ALTER TABLE claims ADD COLUMN segment_id BIGINT REFERENCES source_segments(id) ON DELETE SET NULL;

CREATE TABLE embeddings (
    id          BIGSERIAL PRIMARY KEY,
    owner_kind  TEXT NOT NULL,                         -- source | claim | memory
    owner_id    UUID NOT NULL,
    seq         INT NOT NULL DEFAULT 0,
    char_start  INT,
    char_end    INT,
    model       TEXT NOT NULL,
    dims        INT NOT NULL,
    vec         REAL[] NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (owner_kind, owner_id, model, seq)
);
CREATE INDEX embeddings_owner_idx ON embeddings (owner_kind, model, owner_id);

-- pgvector, where installed: approximate nearest-neighbour indexes over the
-- same REAL[] column cast to vector, one per supported dimension. Without the
-- extension, search falls back to exact cosine similarity in the application.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_available_extensions WHERE name = 'vector') THEN
        BEGIN
            CREATE EXTENSION IF NOT EXISTS vector;
            EXECUTE 'CREATE INDEX embeddings_hnsw_256 ON embeddings USING hnsw ((vec::vector(256)) vector_cosine_ops) WHERE dims = 256';
            EXECUTE 'CREATE INDEX embeddings_hnsw_1024 ON embeddings USING hnsw ((vec::vector(1024)) vector_cosine_ops) WHERE dims = 1024';
        EXCEPTION WHEN insufficient_privilege THEN
            RAISE NOTICE 'pgvector is available but this role cannot create it; using exact search';
        END;
    END IF;
END
$$;

CREATE TABLE matrices (
    id                      UUID PRIMARY KEY,
    project_id              UUID NOT NULL REFERENCES projects(id),
    name                    TEXT NOT NULL,
    description             TEXT NOT NULL DEFAULT '',
    budget_micros_per_cell  BIGINT NOT NULL DEFAULT 500000,
    classification          SMALLINT NOT NULL DEFAULT 1,
    created_by              TEXT NOT NULL,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE matrix_rows (
    id          UUID PRIMARY KEY,
    matrix_id   UUID NOT NULL REFERENCES matrices(id) ON DELETE CASCADE,
    seq         INT NOT NULL,
    label       TEXT NOT NULL,
    entity_id   UUID REFERENCES entities(id),
    source_id   UUID REFERENCES sources(id)
);

CREATE TABLE matrix_columns (
    id          UUID PRIMARY KEY,
    matrix_id   UUID NOT NULL REFERENCES matrices(id) ON DELETE CASCADE,
    seq         INT NOT NULL,
    question    TEXT NOT NULL,
    metric      TEXT,
    unit        TEXT,
    period      TEXT
);

CREATE TABLE matrix_cells (
    id          UUID PRIMARY KEY,
    matrix_id   UUID NOT NULL REFERENCES matrices(id) ON DELETE CASCADE,
    row_id      UUID NOT NULL REFERENCES matrix_rows(id) ON DELETE CASCADE,
    col_id      UUID NOT NULL REFERENCES matrix_columns(id) ON DELETE CASCADE,
    task_id     UUID REFERENCES tasks(id),
    claim_id    UUID REFERENCES claims(id),
    status      TEXT NOT NULL DEFAULT 'empty',         -- empty | running | filled | not_found | failed
    note        TEXT NOT NULL DEFAULT '',
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (row_id, col_id)
);
CREATE INDEX matrix_cells_task_idx ON matrix_cells (task_id);

CREATE TABLE redlines (
    id               UUID PRIMARY KEY,
    entity_id        UUID REFERENCES entities(id),
    prev_source_id   UUID NOT NULL REFERENCES sources(id),
    cur_source_id    UUID NOT NULL REFERENCES sources(id),
    max_materiality  DOUBLE PRECISION NOT NULL,
    material         TEXT[] NOT NULL DEFAULT '{}',
    result           JSONB NOT NULL,
    signal_id        BIGINT,
    created_by       TEXT NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (prev_source_id, cur_source_id)
);
CREATE INDEX redlines_entity_idx ON redlines (entity_id, created_at DESC);
