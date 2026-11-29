//! The research substrate: entities and their graph, source documents, claims
//! with provenance and mechanical verification, and the bitemporal metric
//! store.

use std::collections::HashMap;

use anyhow::{anyhow, bail, Result};
use cadre_core::evidence::{locate_quote, locate_quote_raw, value_in_text};
use cadre_core::{formula, Classification};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

// ---------------------------------------------------------------------------
// Entities
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entity {
    pub id: Uuid,
    pub kind: String,
    pub name: String,
    pub ticker: Option<String>,
    pub exchange: Option<String>,
    pub cik: Option<String>,
    pub figi: Option<String>,
    pub isin: Option<String>,
    pub cusip: Option<String>,
    pub lei: Option<String>,
    pub aliases: Vec<String>,
    pub parent_id: Option<Uuid>,
    pub attrs: Value,
}

fn entity(r: &PgRow) -> Result<Entity> {
    Ok(Entity {
        id: r.try_get("id")?,
        kind: r.try_get("kind")?,
        name: r.try_get("name")?,
        ticker: r.try_get("ticker")?,
        exchange: r.try_get("exchange")?,
        cik: r.try_get("cik")?,
        figi: r.try_get("figi")?,
        isin: r.try_get("isin")?,
        cusip: r.try_get("cusip")?,
        lei: r.try_get("lei")?,
        aliases: r.try_get("aliases")?,
        parent_id: r.try_get("parent_id")?,
        attrs: r.try_get("attrs")?,
    })
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewEntity {
    #[serde(default = "default_kind")]
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub ticker: Option<String>,
    #[serde(default)]
    pub exchange: Option<String>,
    #[serde(default)]
    pub cik: Option<String>,
    #[serde(default)]
    pub figi: Option<String>,
    #[serde(default)]
    pub isin: Option<String>,
    #[serde(default)]
    pub cusip: Option<String>,
    #[serde(default)]
    pub lei: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    #[serde(default)]
    pub attrs: Option<Value>,
}

fn default_kind() -> String {
    "issuer".into()
}

#[derive(Debug, Clone, Serialize)]
pub struct Edge {
    pub id: Uuid,
    pub src: Uuid,
    pub src_name: String,
    pub dst: Uuid,
    pub dst_name: String,
    pub kind: String,
    pub weight: Option<f64>,
    pub depth: i32,
    pub source_id: Option<Uuid>,
}

// ---------------------------------------------------------------------------
// Sources
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct NewSource {
    pub project_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub url: Option<String>,
    pub publisher: Option<String>,
    pub entity_id: Option<Uuid>,
    pub published_at: Option<DateTime<Utc>>,
    pub content: String,
    pub classification: Classification,
    pub tainted: bool,
    pub license: Option<String>,
    pub added_by: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub url: Option<String>,
    pub publisher: Option<String>,
    pub entity_id: Option<Uuid>,
    pub published_at: Option<DateTime<Utc>>,
    pub retrieved_at: DateTime<Utc>,
    pub content: String,
    pub content_sha256: String,
    pub classification: Classification,
    pub tainted: bool,
    pub license: Option<String>,
    pub added_by: String,
}

fn source(r: &PgRow) -> Result<Source> {
    Ok(Source {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        kind: r.try_get("kind")?,
        title: r.try_get("title")?,
        url: r.try_get("url")?,
        publisher: r.try_get("publisher")?,
        entity_id: r.try_get("entity_id")?,
        published_at: r.try_get("published_at")?,
        retrieved_at: r.try_get("retrieved_at")?,
        content: r.try_get("content")?,
        content_sha256: r.try_get("content_sha256")?,
        classification: Classification::from_i16(r.try_get("classification")?),
        tainted: r.try_get("tainted")?,
        license: r.try_get("license")?,
        added_by: r.try_get("added_by")?,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceHit {
    pub id: Uuid,
    pub kind: String,
    pub title: String,
    pub published_at: Option<DateTime<Utc>>,
    pub classification: Classification,
    pub tainted: bool,
    pub snippet: String,
    pub rank: f32,
}

// ---------------------------------------------------------------------------
// Claims
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewClaim {
    #[serde(skip)]
    pub project_id: Uuid,
    #[serde(skip)]
    pub task_id: Option<Uuid>,
    #[serde(default)]
    pub entity_id: Option<Uuid>,
    #[serde(default)]
    pub metric: Option<String>,
    pub statement: String,
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub period: Option<String>,
    #[serde(default)]
    pub period_end: Option<NaiveDate>,
    #[serde(default)]
    pub source_id: Option<Uuid>,
    #[serde(default)]
    pub quote: Option<String>,
    #[serde(default)]
    pub formula: Option<String>,
    /// Formula variable name -> claim id.
    #[serde(default)]
    pub inputs: HashMap<String, Uuid>,
    #[serde(default)]
    pub confidence: Option<f32>,
    #[serde(skip)]
    pub classification: Classification,
    #[serde(skip)]
    pub tainted: bool,
    #[serde(skip)]
    pub author: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Claim {
    pub id: Uuid,
    pub project_id: Uuid,
    pub task_id: Option<Uuid>,
    pub entity_id: Option<Uuid>,
    pub metric: Option<String>,
    pub statement: String,
    pub value: Option<f64>,
    pub unit: Option<String>,
    pub period: Option<String>,
    pub period_end: Option<NaiveDate>,
    pub source_id: Option<Uuid>,
    pub quote: Option<String>,
    pub span_start: Option<i32>,
    pub span_end: Option<i32>,
    pub formula: Option<String>,
    pub inputs: Value,
    pub status: String,
    pub verify_note: String,
    pub confidence: Option<f32>,
    pub classification: Classification,
    pub tainted: bool,
    pub author: String,
    pub created_at: DateTime<Utc>,
    /// Character span of the quote in the original source text.
    pub src_start: Option<i32>,
    pub src_end: Option<i32>,
    /// Page and layout segment (table cell, paragraph) holding the quote.
    pub page: Option<i32>,
    pub segment_id: Option<i64>,
}

fn claim(r: &PgRow) -> Result<Claim> {
    Ok(Claim {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        task_id: r.try_get("task_id")?,
        entity_id: r.try_get("entity_id")?,
        metric: r.try_get("metric")?,
        statement: r.try_get("statement")?,
        value: r.try_get("value")?,
        unit: r.try_get("unit")?,
        period: r.try_get("period")?,
        period_end: r.try_get("period_end")?,
        source_id: r.try_get("source_id")?,
        quote: r.try_get("quote")?,
        span_start: r.try_get("span_start")?,
        span_end: r.try_get("span_end")?,
        formula: r.try_get("formula")?,
        inputs: r.try_get("inputs")?,
        status: r.try_get("status")?,
        verify_note: r.try_get("verify_note")?,
        confidence: r.try_get("confidence")?,
        classification: Classification::from_i16(r.try_get("classification")?),
        tainted: r.try_get("tainted")?,
        author: r.try_get("author")?,
        created_at: r.try_get("created_at")?,
        src_start: r.try_get("src_start")?,
        src_end: r.try_get("src_end")?,
        page: r.try_get("page")?,
        segment_id: r.try_get("segment_id")?,
    })
}

impl Claim {
    /// The typed part of a claim: safe to hand to any agent even when the
    /// author had read untrusted content, because validated numbers, units,
    /// dates and ids cannot carry instructions. Free text is left out.
    pub fn typed_view(&self) -> Value {
        json!({
            "id": self.id,
            "entity_id": self.entity_id,
            "metric": self.metric,
            "value": self.value,
            "unit": self.unit,
            "period": self.period,
            "period_end": self.period_end,
            "source_id": self.source_id,
            "status": self.status,
        })
    }
}

// ---------------------------------------------------------------------------
// Metrics
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct NewMetricPoint {
    pub entity_id: Option<Uuid>,
    pub metric: String,
    pub period_end: NaiveDate,
    pub period: Option<String>,
    pub value: f64,
    pub unit: Option<String>,
    pub valid_at: DateTime<Utc>,
    /// None means now.
    pub known_at: Option<DateTime<Utc>>,
    pub claim_id: Option<Uuid>,
    pub source_id: Option<Uuid>,
    pub classification: Classification,
    pub author: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MetricPoint {
    pub entity_id: Option<Uuid>,
    pub metric: String,
    pub period_end: NaiveDate,
    pub period: Option<String>,
    pub value: f64,
    pub unit: Option<String>,
    pub valid_at: DateTime<Utc>,
    pub known_at: DateTime<Utc>,
    pub claim_id: Option<Uuid>,
    pub source_id: Option<Uuid>,
    pub classification: Classification,
}

fn metric_point(r: &PgRow) -> Result<MetricPoint> {
    Ok(MetricPoint {
        entity_id: r.try_get("entity_id")?,
        metric: r.try_get("metric")?,
        period_end: r.try_get("period_end")?,
        period: r.try_get("period")?,
        value: r.try_get("value")?,
        unit: r.try_get("unit")?,
        valid_at: r.try_get("valid_at")?,
        known_at: r.try_get("known_at")?,
        claim_id: r.try_get("claim_id")?,
        source_id: r.try_get("source_id")?,
        classification: Classification::from_i16(r.try_get("classification")?),
    })
}

/// Relative tolerance for a recomputed derived value.
pub const FORMULA_TOLERANCE: f64 = 0.005;

impl Store {
    // ----- entities ------------------------------------------------------

    /// Create an entity, or merge into the existing one with the same ticker,
    /// CIK or (kind, name). Identifiers fill in; aliases accumulate.
    pub async fn upsert_entity(&self, e: &NewEntity, actor: &str) -> Result<Entity> {
        if e.name.trim().is_empty() {
            bail!("an entity needs a name");
        }
        let existing = sqlx::query(
            "SELECT * FROM entities
             WHERE ($1::text IS NOT NULL AND upper(ticker) = upper($1))
                OR ($2::text IS NOT NULL AND cik = $2)
                OR (kind = $3 AND lower(name) = lower($4))
             ORDER BY created_at LIMIT 1",
        )
        .bind(&e.ticker)
        .bind(&e.cik)
        .bind(&e.kind)
        .bind(&e.name)
        .fetch_optional(&self.pool)
        .await?;
        let attrs = e.attrs.clone().unwrap_or_else(|| json!({}));
        let row = if let Some(r) = existing {
            let id: Uuid = r.try_get("id")?;
            sqlx::query(
                "UPDATE entities SET
                    ticker = coalesce($2, ticker), exchange = coalesce($3, exchange),
                    cik = coalesce($4, cik), figi = coalesce($5, figi), isin = coalesce($6, isin),
                    cusip = coalesce($7, cusip), lei = coalesce($8, lei),
                    aliases = ARRAY(SELECT DISTINCT unnest(aliases || $9::text[])),
                    parent_id = coalesce($10, parent_id),
                    attrs = attrs || $11
                 WHERE id = $1 RETURNING *",
            )
            .bind(id)
            .bind(&e.ticker)
            .bind(&e.exchange)
            .bind(&e.cik)
            .bind(&e.figi)
            .bind(&e.isin)
            .bind(&e.cusip)
            .bind(&e.lei)
            .bind(&e.aliases)
            .bind(e.parent_id)
            .bind(&attrs)
            .fetch_one(&self.pool)
            .await?
        } else {
            let row = sqlx::query(
                "INSERT INTO entities (id, kind, name, ticker, exchange, cik, figi, isin, cusip, lei, aliases, parent_id, attrs, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) RETURNING *",
            )
            .bind(Uuid::new_v4())
            .bind(&e.kind)
            .bind(e.name.trim())
            .bind(&e.ticker)
            .bind(&e.exchange)
            .bind(&e.cik)
            .bind(&e.figi)
            .bind(&e.isin)
            .bind(&e.cusip)
            .bind(&e.lei)
            .bind(&e.aliases)
            .bind(e.parent_id)
            .bind(&attrs)
            .bind(actor)
            .fetch_one(&self.pool)
            .await?;
            let ent = entity(&row)?;
            self.log(
                NewEvent::new("entity_created", actor)
                    .payload(json!({"entity": ent.id, "name": ent.name, "ticker": ent.ticker})),
            )
            .await?;
            row
        };
        entity(&row)
    }

    pub async fn get_entity(&self, id: Uuid) -> Result<Entity> {
        let r = sqlx::query("SELECT * FROM entities WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("entity {id} not found"))?;
        entity(&r)
    }

    /// Resolve a reference (id, ticker, CIK, exact name or alias) to one entity.
    pub async fn resolve_entity(&self, reference: &str) -> Result<Option<Entity>> {
        let reference = reference.trim().trim_start_matches('$');
        if let Ok(id) = Uuid::parse_str(reference) {
            return Ok(Some(self.get_entity(id).await?));
        }
        let r = sqlx::query(
            "SELECT * FROM entities
             WHERE upper(ticker) = upper($1) OR cik = ltrim($1, '0') OR cik = $1
                OR lower(name) = lower($1)
                OR EXISTS (SELECT 1 FROM unnest(aliases) a WHERE lower(a) = lower($1))
             ORDER BY (upper(ticker) = upper($1)) DESC NULLS LAST, created_at LIMIT 1",
        )
        .bind(reference)
        .fetch_optional(&self.pool)
        .await?;
        r.as_ref().map(entity).transpose()
    }

    /// Fuzzy entity search for agents: prefix and substring on name, ticker and aliases.
    pub async fn find_entities(&self, query: &str, limit: i64) -> Result<Vec<Entity>> {
        let q = query.trim().trim_start_matches('$');
        let rs = sqlx::query(
            "SELECT * FROM entities
             WHERE upper(ticker) = upper($1) OR lower(name) LIKE '%' || lower($1) || '%'
                OR EXISTS (SELECT 1 FROM unnest(aliases) a WHERE lower(a) LIKE '%' || lower($1) || '%')
             ORDER BY (upper(ticker) = upper($1)) DESC NULLS LAST, (lower(name) = lower($1)) DESC, length(name)
             LIMIT $2",
        )
        .bind(q)
        .bind(if limit <= 0 { 10 } else { limit })
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(entity).collect()
    }

    pub async fn list_entities(&self, limit: i64) -> Result<Vec<Entity>> {
        let rs = sqlx::query("SELECT * FROM entities ORDER BY name LIMIT $1")
            .bind(if limit <= 0 { 500 } else { limit })
            .fetch_all(&self.pool)
            .await?;
        rs.iter().map(entity).collect()
    }

    /// Add or update a typed edge in the entity graph.
    #[allow(clippy::too_many_arguments)]
    pub async fn link_entities(
        &self,
        src: Uuid,
        dst: Uuid,
        kind: &str,
        weight: Option<f64>,
        source_id: Option<Uuid>,
        attrs: Value,
        actor: &str,
    ) -> Result<Uuid> {
        if src == dst {
            bail!("an entity cannot link to itself");
        }
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO entity_edges (id, src, dst, kind, weight, source_id, attrs, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (src, dst, kind) DO UPDATE SET weight = coalesce(EXCLUDED.weight, entity_edges.weight),
                 source_id = coalesce(EXCLUDED.source_id, entity_edges.source_id),
                 attrs = entity_edges.attrs || EXCLUDED.attrs
             RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(src)
        .bind(dst)
        .bind(kind)
        .bind(weight)
        .bind(source_id)
        .bind(&attrs)
        .bind(actor)
        .fetch_one(&self.pool)
        .await?;
        self.log(
            NewEvent::new("entity_linked", actor).payload(
                json!({"edge": id, "src": src, "dst": dst, "kind": kind, "weight": weight}),
            ),
        )
        .await?;
        Ok(id)
    }

    /// Walk the graph from an entity, up to `depth` hops, in either direction
    /// ("out": what it depends on / links to, "in": what links to it).
    pub async fn neighbors(
        &self,
        entity_id: Uuid,
        kinds: &[String],
        depth: i32,
        inbound: bool,
    ) -> Result<Vec<Edge>> {
        let (from, to) = if inbound {
            ("dst", "src")
        } else {
            ("src", "dst")
        };
        let sql = format!(
            "WITH RECURSIVE walk(id, node, depth, path) AS (
                SELECT e.id, e.{to}, 1, ARRAY[e.{from}, e.{to}] FROM entity_edges e
                WHERE e.{from} = $1 AND (cardinality($2::text[]) = 0 OR e.kind = ANY($2))
              UNION ALL
                SELECT e.id, e.{to}, w.depth + 1, w.path || e.{to} FROM entity_edges e
                JOIN walk w ON e.{from} = w.node
                WHERE w.depth < $3 AND NOT e.{to} = ANY(w.path)
                  AND (cardinality($2::text[]) = 0 OR e.kind = ANY($2)))
             SELECT DISTINCT ON (e.id) e.id, e.src, s.name AS src_name, e.dst, d.name AS dst_name,
                    e.kind, e.weight, w.depth, e.source_id
             FROM walk w JOIN entity_edges e ON e.id = w.id
             JOIN entities s ON s.id = e.src JOIN entities d ON d.id = e.dst
             ORDER BY e.id, w.depth"
        );
        let rs = sqlx::query(&sql)
            .bind(entity_id)
            .bind(kinds)
            .bind(depth.clamp(1, 6))
            .fetch_all(&self.pool)
            .await?;
        let mut out = rs
            .iter()
            .map(|r| {
                Ok(Edge {
                    id: r.try_get("id")?,
                    src: r.try_get("src")?,
                    src_name: r.try_get("src_name")?,
                    dst: r.try_get("dst")?,
                    dst_name: r.try_get("dst_name")?,
                    kind: r.try_get("kind")?,
                    weight: r.try_get("weight")?,
                    depth: r.try_get("depth")?,
                    source_id: r.try_get("source_id")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        out.sort_by_key(|e| e.depth);
        Ok(out)
    }

    /// Every screening term for the entities a project restricts: each
    /// restricted name is resolved against the entity table, and a match adds
    /// the entity's name, aliases, ticker and identifiers, plus those of its
    /// subsidiaries. Unresolved names are screened as plain names.
    pub async fn expand_restricted(&self, names: &[String]) -> Result<Vec<cadre_core::Term>> {
        use cadre_core::Term;
        let mut terms: Vec<Term> = names.iter().map(|n| Term::name(n, n)).collect();
        if names.is_empty() {
            return Ok(terms);
        }
        let rs = sqlx::query(
            "WITH RECURSIVE hit AS (
                SELECT * FROM entities
                WHERE lower(name) = ANY(SELECT lower(x) FROM unnest($1::text[]) x)
                   OR upper(ticker) = ANY(SELECT upper(x) FROM unnest($1::text[]) x)
                   OR EXISTS (SELECT 1 FROM unnest(aliases) a WHERE lower(a) = ANY(SELECT lower(x) FROM unnest($1::text[]) x))
              UNION
                SELECT e.* FROM entities e JOIN hit h ON e.parent_id = h.id)
             SELECT * FROM hit",
        )
        .bind(names)
        .fetch_all(&self.pool)
        .await?;
        for r in &rs {
            let e = entity(r)?;
            terms.push(Term::name(&e.name, &e.name));
            for a in &e.aliases {
                terms.push(Term::name(a, &e.name));
            }
            if let Some(t) = &e.ticker {
                terms.push(Term::ticker(t, &e.name));
            }
            for id in [&e.cik, &e.figi, &e.isin, &e.cusip, &e.lei]
                .into_iter()
                .flatten()
            {
                terms.push(Term::identifier(id, &e.name));
            }
        }
        Ok(terms)
    }

    // ----- sources -------------------------------------------------------

    /// Store a document. Identical content in the same scope is stored once;
    /// the existing id is returned with `false`.
    pub async fn add_source(&self, s: &NewSource) -> Result<(Uuid, bool)> {
        if s.content.trim().is_empty() {
            bail!("a source needs content");
        }
        let r = sqlx::query(
            "INSERT INTO sources (id, project_id, kind, title, url, publisher, entity_id, published_at, content,
                                  content_sha256, classification, tainted, license, added_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, encode(sha256(convert_to($9, 'UTF8')), 'hex'),
                     $10, $11, $12, $13)
             ON CONFLICT (coalesce(project_id, '00000000-0000-0000-0000-000000000000'::uuid), content_sha256)
             DO UPDATE SET classification = GREATEST(sources.classification, EXCLUDED.classification),
                           tainted = sources.tainted OR EXCLUDED.tainted
             RETURNING id, (xmax = 0) AS inserted",
        )
        .bind(Uuid::new_v4())
        .bind(s.project_id)
        .bind(&s.kind)
        .bind(&s.title)
        .bind(&s.url)
        .bind(&s.publisher)
        .bind(s.entity_id)
        .bind(s.published_at)
        .bind(&s.content)
        .bind(s.classification.as_i16())
        .bind(s.tainted)
        .bind(&s.license)
        .bind(&s.added_by)
        .fetch_one(&self.pool)
        .await?;
        let id: Uuid = r.try_get("id")?;
        let inserted: bool = r.try_get("inserted")?;
        if inserted {
            let mut ev = NewEvent::new("source_added", s.added_by.clone())
                .label(s.classification)
                .payload(
                    json!({"source": id, "kind": s.kind, "title": s.title, "url": s.url,
                                "tainted": s.tainted, "bytes": s.content.len()}),
                );
            if let Some(p) = s.project_id {
                ev = ev.project(p);
            }
            self.log(ev).await?;
        }
        Ok((id, inserted))
    }

    pub async fn get_source(&self, id: Uuid) -> Result<Source> {
        let r = sqlx::query("SELECT * FROM sources WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("source {id} not found"))?;
        source(&r)
    }

    /// Full-text search over the sources a project can see (its own and
    /// firm-wide ones) at or below a clearance.
    pub async fn search_sources(
        &self,
        project_id: Uuid,
        query: &str,
        max_label: Classification,
        entity_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<SourceHit>> {
        let rs = sqlx::query(
            "SELECT id, kind, title, published_at, classification, tainted,
                    ts_headline('english', left(content, 200000), q,
                        'MaxWords=40, MinWords=15, MaxFragments=2, FragmentDelimiter=\" … \"') AS snippet,
                    ts_rank(tsv, q) AS rank
             FROM sources, websearch_to_tsquery('english', $2) q
             WHERE (project_id = $1 OR project_id IS NULL) AND classification <= $3
               AND ($4::uuid IS NULL OR entity_id = $4)
               AND (q::text = '' OR tsv @@ q)
             ORDER BY rank DESC, published_at DESC NULLS LAST LIMIT $5",
        )
        .bind(project_id)
        .bind(query)
        .bind(max_label.as_i16())
        .bind(entity_id)
        .bind(if limit <= 0 { 10 } else { limit })
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| {
                Ok(SourceHit {
                    id: r.try_get("id")?,
                    kind: r.try_get("kind")?,
                    title: r.try_get("title")?,
                    published_at: r.try_get("published_at")?,
                    classification: Classification::from_i16(r.try_get("classification")?),
                    tainted: r.try_get("tainted")?,
                    snippet: r.try_get("snippet")?,
                    rank: r.try_get("rank")?,
                })
            })
            .collect()
    }

    // ----- claims --------------------------------------------------------

    /// Record a claim and verify it mechanically at once.
    pub async fn record_claim(&self, c: &NewClaim) -> Result<Claim> {
        if c.statement.trim().is_empty() {
            bail!("a claim needs a statement");
        }
        if c.formula.is_none() && (c.source_id.is_none() || c.quote.is_none()) {
            bail!("a claim needs either source_id and quote (the exact text that supports it) or a formula over other claims");
        }
        if let Some(f) = &c.formula {
            for v in formula::variables(f).map_err(|e| anyhow!("invalid formula: {e}"))? {
                if !c.inputs.contains_key(&v) {
                    bail!("formula uses {v} but inputs does not map it to a claim id");
                }
            }
        }
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO claims (id, project_id, task_id, entity_id, metric, statement, value, unit, period, period_end,
                                 source_id, quote, formula, inputs, confidence, classification, tainted, author)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)",
        )
        .bind(id)
        .bind(c.project_id)
        .bind(c.task_id)
        .bind(c.entity_id)
        .bind(&c.metric)
        .bind(&c.statement)
        .bind(c.value)
        .bind(&c.unit)
        .bind(&c.period)
        .bind(c.period_end)
        .bind(c.source_id)
        .bind(&c.quote)
        .bind(&c.formula)
        .bind(json!(c.inputs))
        .bind(c.confidence)
        .bind(c.classification.as_i16())
        .bind(c.tainted)
        .bind(&c.author)
        .execute(&self.pool)
        .await?;
        self.verify_claim(id).await
    }

    pub async fn get_claim(&self, id: Uuid) -> Result<Claim> {
        let r = sqlx::query("SELECT * FROM claims WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("claim {id} not found"))?;
        claim(&r)
    }

    pub async fn claims_for_task(&self, task_id: Uuid) -> Result<Vec<Claim>> {
        let rs = sqlx::query(
            "SELECT * FROM claims WHERE task_id = $1 AND status <> 'superseded' ORDER BY created_at",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(claim).collect()
    }

    pub async fn search_claims(
        &self,
        project_id: Uuid,
        entity_id: Option<Uuid>,
        metric: Option<&str>,
        text: Option<&str>,
        max_label: Classification,
        limit: i64,
    ) -> Result<Vec<Claim>> {
        let rs = sqlx::query(
            "SELECT * FROM claims
             WHERE project_id = $1 AND classification <= $2 AND status <> 'superseded'
               AND ($3::uuid IS NULL OR entity_id = $3)
               AND ($4::text IS NULL OR metric = $4)
               AND ($5::text IS NULL OR statement ILIKE '%' || $5 || '%')
             ORDER BY (status = 'verified') DESC, created_at DESC LIMIT $6",
        )
        .bind(project_id)
        .bind(max_label.as_i16())
        .bind(entity_id)
        .bind(metric)
        .bind(text)
        .bind(if limit <= 0 { 20 } else { limit })
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(claim).collect()
    }

    /// Check a claim against its evidence and store the verdict:
    /// - quoted claims: the quote must occur in the source, and the value (if
    ///   any) must occur in the quote, allowing for units and rounding;
    /// - derived claims: every input must be verified, and the formula
    ///   recomputed from the inputs must match the stated value.
    ///
    /// A verified claim with an entity, metric, period end and value also lands
    /// in the bitemporal metric store.
    pub async fn verify_claim(&self, id: Uuid) -> Result<Claim> {
        let c = self.get_claim(id).await?;
        let mut span: Option<(usize, usize)> = None;
        let mut raw: Option<(usize, usize)> = None;
        let mut value = c.value;
        let mut source_time: Option<DateTime<Utc>> = None;
        let verdict: std::result::Result<String, String> = if let Some(f) = &c.formula {
            let map: HashMap<String, Uuid> =
                serde_json::from_value(c.inputs.clone()).unwrap_or_default();
            let mut vars = HashMap::new();
            let mut problem = None;
            for (name, cid) in &map {
                match self.get_claim(*cid).await {
                    Ok(input) if input.status == "verified" && input.value.is_some() => {
                        vars.insert(name.clone(), input.value.unwrap_or_default());
                    }
                    Ok(input) => {
                        problem = Some(format!(
                            "input {name} (claim {cid}) is {} or has no value",
                            input.status
                        ));
                        break;
                    }
                    Err(_) => {
                        problem = Some(format!("input {name} refers to an unknown claim {cid}"));
                        break;
                    }
                }
            }
            match problem {
                Some(p) => Err(p),
                None => match formula::eval(f, &vars) {
                    Err(e) => Err(format!("formula error: {e}")),
                    Ok(computed) => match c.value {
                        None => {
                            value = Some(computed);
                            Ok(format!("computed {computed} from {} inputs", vars.len()))
                        }
                        Some(stated) => {
                            let tol = FORMULA_TOLERANCE * stated.abs().max(computed.abs());
                            if (stated - computed).abs() <= tol.max(1e-9) {
                                Ok(format!("recomputed {computed} matches the stated {stated}"))
                            } else {
                                Err(format!("stated {stated} but the formula gives {computed}"))
                            }
                        }
                    },
                },
            }
        } else {
            let (Some(sid), Some(quote)) = (c.source_id, c.quote.as_deref()) else {
                bail!("claim {id} has neither a formula nor a quoted source");
            };
            match self.get_source(sid).await {
                Err(_) => Err(format!("source {sid} does not exist")),
                Ok(src) => {
                    source_time = src.published_at;
                    match locate_quote(&src.content, quote) {
                        None => Err("the quote does not appear in the source (quote the text exactly, at least 8 characters)".into()),
                        Some(s) => {
                            span = Some(s);
                            raw = locate_quote_raw(&src.content, quote);
                            match c.value {
                                Some(v) if !value_in_text(v, quote) => Err(format!(
                                    "the value {v} does not appear in the quote (check units and scale)"
                                )),
                                _ => Ok("quote found in source".to_string()),
                            }
                        }
                    }
                }
            }
        };
        let (status, note) = match &verdict {
            Ok(n) => ("verified", n.clone()),
            Err(n) => ("failed", n.clone()),
        };
        let r = sqlx::query(
            "WITH seg AS (
                 SELECT id, page FROM source_segments
                 WHERE source_id = $9 AND $7::int IS NOT NULL AND char_start <= $7 AND $7 < greatest(char_end, char_start + 1)
                 ORDER BY (char_end >= $8) DESC, (kind = 'table_cell') DESC, char_end - char_start LIMIT 1)
             UPDATE claims SET status = $2, verify_note = $3, value = $4, span_start = $5, span_end = $6,
                    src_start = $7, src_end = $8,
                    segment_id = (SELECT id FROM seg), page = (SELECT page FROM seg)
             WHERE id = $1 RETURNING *",
        )
        .bind(id)
        .bind(status)
        .bind(&note)
        .bind(value)
        .bind(span.map(|s| s.0 as i32))
        .bind(span.map(|s| s.1 as i32))
        .bind(raw.map(|s| s.0 as i32))
        .bind(raw.map(|s| s.1 as i32))
        .bind(c.source_id)
        .fetch_one(&self.pool)
        .await?;
        let c = claim(&r)?;
        let mut ev = NewEvent::new("claim_verified", c.author.clone())
            .project(c.project_id)
            .label(c.classification)
            .payload(json!({"claim": c.id, "status": status, "note": note, "value": c.value}));
        if let Some(t) = c.task_id {
            ev = ev.task(t);
        }
        self.log(ev).await?;
        if status == "verified" {
            if let (Some(eid), Some(metric), Some(pe), Some(v)) =
                (c.entity_id, c.metric.clone(), c.period_end, c.value)
            {
                self.add_metric_point(&NewMetricPoint {
                    entity_id: Some(eid),
                    metric,
                    period_end: pe,
                    period: c.period.clone(),
                    value: v,
                    unit: c.unit.clone(),
                    valid_at: source_time.unwrap_or(c.created_at),
                    known_at: None,
                    claim_id: Some(c.id),
                    source_id: c.source_id,
                    classification: c.classification,
                    author: c.author.clone(),
                })
                .await?;
            }
        }
        Ok(c)
    }

    // ----- metrics -------------------------------------------------------

    /// Add a point to the metric store. An identical observation (same entity,
    /// metric, period, value and validity time) is stored once.
    pub async fn add_metric_point(&self, p: &NewMetricPoint) -> Result<bool> {
        let n = sqlx::query(
            "INSERT INTO metric_points (entity_id, metric, period_end, period, value, unit, valid_at, known_at,
                                        claim_id, source_id, classification, author)
             VALUES ($1, $2, $3, $4, $5, $6, $7, coalesce($8, now()), $9, $10, $11, $12)
             ON CONFLICT DO NOTHING",
        )
        .bind(p.entity_id)
        .bind(&p.metric)
        .bind(p.period_end)
        .bind(&p.period)
        .bind(p.value)
        .bind(&p.unit)
        .bind(p.valid_at)
        .bind(p.known_at)
        .bind(p.claim_id)
        .bind(p.source_id)
        .bind(p.classification.as_i16())
        .bind(&p.author)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if n > 0 {
            sqlx::query("SELECT pg_notify('cadre_metric', $1)")
                .bind(json!({"entity": p.entity_id, "metric": p.metric}).to_string())
                .execute(&self.pool)
                .await?;
        }
        Ok(n > 0)
    }

    /// A metric's history as it was knowable at `as_of` (default: now): for
    /// each period, the latest value that was both public and known to cadre
    /// by then. This is what makes backtests and replay evals free of
    /// look-ahead.
    pub async fn metric_series(
        &self,
        entity_id: Option<Uuid>,
        metric: &str,
        as_of: Option<DateTime<Utc>>,
        max_label: Classification,
        limit: i64,
    ) -> Result<Vec<MetricPoint>> {
        let rs = sqlx::query(
            "SELECT * FROM (
                SELECT DISTINCT ON (period_end) * FROM metric_points
                WHERE entity_id IS NOT DISTINCT FROM $1 AND metric = $2
                  AND valid_at <= coalesce($3, now()) AND known_at <= coalesce($3, now())
                  AND classification <= $4
                ORDER BY period_end, valid_at DESC, known_at DESC) x
             ORDER BY period_end DESC LIMIT $5",
        )
        .bind(entity_id)
        .bind(metric)
        .bind(as_of)
        .bind(max_label.as_i16())
        .bind(if limit <= 0 { 40 } else { limit })
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(metric_point).collect()
    }

    /// The latest value of a metric as knowable at `as_of`.
    pub async fn latest_metric(
        &self,
        entity_id: Option<Uuid>,
        metric: &str,
        as_of: Option<DateTime<Utc>>,
    ) -> Result<Option<MetricPoint>> {
        Ok(self
            .metric_series(entity_id, metric, as_of, Classification::Restricted, 1)
            .await?
            .into_iter()
            .next())
    }

    /// Metrics recorded for an entity, with their latest period.
    pub async fn entity_metrics(&self, entity_id: Uuid) -> Result<Vec<(String, NaiveDate, i64)>> {
        let rs = sqlx::query(
            "SELECT metric, max(period_end) AS latest, count(*) AS n FROM metric_points
             WHERE entity_id = $1 GROUP BY metric ORDER BY metric",
        )
        .bind(entity_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| Ok((r.try_get("metric")?, r.try_get("latest")?, r.try_get("n")?)))
            .collect()
    }
}
