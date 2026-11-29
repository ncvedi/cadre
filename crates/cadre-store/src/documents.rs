//! Document intelligence storage: layout segments, embeddings and hybrid
//! retrieval, research matrices, filing redlines and citation lookups.

use std::collections::HashMap;

use anyhow::{anyhow, bail, Result};
use cadre_core::embed::{cosine, rrf};
use cadre_core::layout::Document;
use cadre_core::{Classification, NewTask, TaskKind};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

/// One stored vector: (chunk seq, char_start, char_end, vector).
pub type EmbeddingEntry = (i32, Option<i32>, Option<i32>, Vec<f32>);

#[derive(Debug, Clone, Serialize)]
pub struct SegmentRow {
    pub id: i64,
    pub seq: i32,
    pub kind: String,
    pub page: i32,
    pub char_start: i32,
    pub char_end: i32,
    pub table_no: Option<i32>,
    pub row_no: Option<i32>,
    pub col_no: Option<i32>,
    pub bbox: Option<Vec<f32>>,
    pub attrs: Value,
}

fn segment_row(r: &sqlx::postgres::PgRow) -> Result<SegmentRow> {
    Ok(SegmentRow {
        id: r.try_get("id")?,
        seq: r.try_get("seq")?,
        kind: r.try_get("kind")?,
        page: r.try_get("page")?,
        char_start: r.try_get("char_start")?,
        char_end: r.try_get("char_end")?,
        table_no: r.try_get("table_no")?,
        row_no: r.try_get("row_no")?,
        col_no: r.try_get("col_no")?,
        bbox: r.try_get("bbox")?,
        attrs: r.try_get("attrs")?,
    })
}

/// One retrieved passage from hybrid search.
#[derive(Debug, Clone, Serialize)]
pub struct HybridHit {
    pub id: Uuid,
    pub kind: String,
    pub title: String,
    pub published_at: Option<DateTime<Utc>>,
    pub classification: Classification,
    pub tainted: bool,
    pub snippet: String,
    /// 1-based rank in the full-text list, if it appeared there.
    pub fts_rank: Option<usize>,
    /// 1-based rank in the vector list, if it appeared there.
    pub vector_rank: Option<usize>,
    pub similarity: Option<f32>,
    pub score: f64,
    /// Character span of the best-matching chunk, for vector hits.
    pub char_start: Option<i32>,
    pub char_end: Option<i32>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NewMatrixRow {
    pub label: String,
    #[serde(default)]
    pub entity_id: Option<Uuid>,
    #[serde(default)]
    pub source_id: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NewMatrixColumn {
    pub question: String,
    #[serde(default)]
    pub metric: Option<String>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub period: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MatrixCell {
    pub id: Uuid,
    pub row_id: Uuid,
    pub col_id: Uuid,
    pub status: String,
    pub note: String,
    pub task_id: Option<Uuid>,
    pub task_state: Option<String>,
    pub claim_id: Option<Uuid>,
    pub value: Option<f64>,
    pub unit: Option<String>,
    pub statement: Option<String>,
    pub claim_status: Option<String>,
    pub source_id: Option<Uuid>,
    pub page: Option<i32>,
    pub classification: Option<Classification>,
}

fn s(v: &str) -> String {
    v.to_string()
}

impl Store {
    // ----- segments -------------------------------------------------------

    /// Replace a source's layout segments with those of a parsed document
    /// (whose text must be the stored content).
    pub async fn set_segments(
        &self,
        source_id: Uuid,
        doc: &Document,
        format: &str,
    ) -> Result<usize> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE claims SET segment_id = NULL WHERE source_id = $1")
            .bind(source_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM source_segments WHERE source_id = $1")
            .bind(source_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE sources SET format = $2, pages = $3 WHERE id = $1")
            .bind(source_id)
            .bind(format)
            .bind(doc.pages as i32)
            .execute(&mut *tx)
            .await?;
        for chunk in doc.segments.chunks(2000) {
            let base = 0;
            let mut seq = vec![];
            let mut kind = vec![];
            let mut page = vec![];
            let mut cs = vec![];
            let mut ce = vec![];
            let mut tno: Vec<Option<i32>> = vec![];
            let mut rno: Vec<Option<i32>> = vec![];
            let mut cno: Vec<Option<i32>> = vec![];
            let mut bbox: Vec<String> = vec![];
            let mut attrs: Vec<Value> = vec![];
            for (i, sg) in chunk.iter().enumerate() {
                seq.push((base + i) as i32);
                kind.push(sg.kind.as_str().to_string());
                page.push(sg.page as i32);
                cs.push(sg.char_start as i32);
                ce.push(sg.char_end as i32);
                tno.push(sg.cell.map(|c| c.table as i32));
                rno.push(sg.cell.map(|c| c.row as i32));
                cno.push(sg.cell.map(|c| c.col as i32));
                // REAL[] cannot nest inside UNNEST's arrays: pass as text literals.
                bbox.push(
                    sg.bbox
                        .map(|b| format!("{{{},{},{},{}}}", b[0], b[1], b[2], b[3]))
                        .unwrap_or_default(),
                );
                attrs.push(if sg.attrs.is_null() {
                    json!({})
                } else {
                    sg.attrs.clone()
                });
            }
            sqlx::query(
                "INSERT INTO source_segments (source_id, seq, kind, page, char_start, char_end, table_no, row_no, col_no, bbox, attrs)
                 SELECT $1, s, k, p, a, b, t, r, c, NULLIF(bb, '')::real[], at
                 FROM UNNEST($2::int[], $3::text[], $4::int[], $5::int[], $6::int[], $7::int[], $8::int[], $9::int[], $10::text[], $11::jsonb[])
                      AS x(s, k, p, a, b, t, r, c, bb, at)",
            )
            .bind(source_id)
            .bind(&seq)
            .bind(&kind)
            .bind(&page)
            .bind(&cs)
            .bind(&ce)
            .bind(&tno)
            .bind(&rno)
            .bind(&cno)
            .bind(&bbox)
            .bind(&attrs)
            .execute(&mut *tx)
            .await?;
        }
        // Re-anchor claims already quoting this source.
        sqlx::query(
            "UPDATE claims c SET (segment_id, page) = (
                 SELECT g.id, g.page FROM source_segments g
                 WHERE g.source_id = $1 AND g.char_start <= c.src_start
                   AND c.src_start < greatest(g.char_end, g.char_start + 1)
                 ORDER BY (g.char_end >= c.src_end) DESC, (g.kind = 'table_cell') DESC, g.char_end - g.char_start LIMIT 1)
             WHERE c.source_id = $1 AND c.src_start IS NOT NULL",
        )
        .bind(source_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(doc.segments.len())
    }

    pub async fn source_segments(
        &self,
        source_id: Uuid,
        page: Option<i32>,
    ) -> Result<Vec<SegmentRow>> {
        let rs = sqlx::query(
            "SELECT * FROM source_segments WHERE source_id = $1 AND ($2::int IS NULL OR page = $2) ORDER BY char_start, seq",
        )
        .bind(source_id)
        .bind(page)
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(segment_row).collect()
    }

    pub async fn get_segment(&self, id: i64) -> Result<SegmentRow> {
        let r = sqlx::query("SELECT * FROM source_segments WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("segment {id} not found"))?;
        segment_row(&r)
    }

    // ----- embeddings -----------------------------------------------------

    /// Whether the pgvector extension is installed in this database.
    pub async fn has_pgvector(&self) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'vector')",
        )
        .fetch_one(&self.pool)
        .await?)
    }

    /// Replace an owner's vectors for one model. Each entry: (seq, char_start, char_end, vector).
    pub async fn put_embeddings(
        &self,
        owner_kind: &str,
        owner_id: Uuid,
        model: &str,
        entries: &[EmbeddingEntry],
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "DELETE FROM embeddings WHERE owner_kind = $1 AND owner_id = $2 AND model = $3",
        )
        .bind(owner_kind)
        .bind(owner_id)
        .bind(model)
        .execute(&mut *tx)
        .await?;
        for (seq, a, b, v) in entries {
            sqlx::query(
                "INSERT INTO embeddings (owner_kind, owner_id, seq, char_start, char_end, model, dims, vec)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(owner_kind)
            .bind(owner_id)
            .bind(seq)
            .bind(a)
            .bind(b)
            .bind(model)
            .bind(v.len() as i32)
            .bind(v)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Owners of a kind that have no vectors for a model yet (for backfills).
    pub async fn unembedded(&self, owner_kind: &str, model: &str, limit: i64) -> Result<Vec<Uuid>> {
        let table = match owner_kind {
            "source" => "sources",
            "claim" => "claims",
            "memory" => "memory_entries",
            other => bail!("unknown embedding owner kind {other}"),
        };
        let sql = format!(
            "SELECT t.id FROM {table} t WHERE NOT EXISTS (
                 SELECT 1 FROM embeddings e WHERE e.owner_kind = $1 AND e.owner_id = t.id AND e.model = $2)
             LIMIT $3"
        );
        Ok(sqlx::query_scalar(&sql)
            .bind(owner_kind)
            .bind(model)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?)
    }

    /// Nearest source chunks to a query vector, among sources visible to the
    /// project at `max_label`. Returns (source id, char_start, char_end, similarity), best first.
    pub async fn vector_search_sources(
        &self,
        project_id: Uuid,
        model: &str,
        qvec: &[f32],
        max_label: Classification,
        entity_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<(Uuid, Option<i32>, Option<i32>, f32)>> {
        let dims = qvec.len() as i32;
        let visible = "s.id = e.owner_id AND (s.project_id = $1 OR s.project_id IS NULL) AND s.classification <= $3
                       AND ($4::uuid IS NULL OR s.entity_id = $4)";
        if self.has_pgvector().await? && (dims == 256 || dims == 1024) {
            // Cast expression matches the partial HNSW index for this dimension.
            let sql = format!(
                "SELECT e.owner_id, e.char_start, e.char_end,
                        (1 - (e.vec::vector({dims}) <=> $2::real[]::vector({dims})))::real AS sim
                 FROM embeddings e JOIN sources s ON {visible}
                 WHERE e.owner_kind = 'source' AND e.model = $5 AND e.dims = {dims}
                 ORDER BY e.vec::vector({dims}) <=> $2::real[]::vector({dims}) LIMIT $6"
            );
            let rs = sqlx::query(&sql)
                .bind(project_id)
                .bind(qvec)
                .bind(max_label.as_i16())
                .bind(entity_id)
                .bind(model)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?;
            return rs
                .iter()
                .map(|r| {
                    Ok((
                        r.try_get("owner_id")?,
                        r.try_get("char_start")?,
                        r.try_get("char_end")?,
                        r.try_get("sim")?,
                    ))
                })
                .collect();
        }
        // Exact search in the application (bounded).
        let sql = format!(
            "SELECT e.owner_id, e.char_start, e.char_end, e.vec FROM embeddings e JOIN sources s ON {visible}
             WHERE e.owner_kind = 'source' AND e.model = $2 AND e.dims = $5 LIMIT 200000"
        );
        let rs = sqlx::query(&sql)
            .bind(project_id)
            .bind(model)
            .bind(max_label.as_i16())
            .bind(entity_id)
            .bind(dims)
            .fetch_all(&self.pool)
            .await?;
        let mut scored: Vec<(Uuid, Option<i32>, Option<i32>, f32)> = rs
            .iter()
            .map(|r| {
                let v: Vec<f32> = r.try_get("vec")?;
                Ok((
                    r.try_get("owner_id")?,
                    r.try_get("char_start")?,
                    r.try_get("char_end")?,
                    cosine(qvec, &v),
                ))
            })
            .collect::<Result<_>>()?;
        scored.sort_by(|a, b| b.3.total_cmp(&a.3));
        scored.truncate(limit.max(1) as usize);
        Ok(scored)
    }

    /// Hybrid retrieval over sources: Postgres full-text ranking and vector
    /// similarity, fused with Reciprocal Rank Fusion (k = 60). A source that
    /// only the vector list found gets its best chunk as the snippet.
    #[allow(clippy::too_many_arguments)]
    pub async fn hybrid_search_sources(
        &self,
        project_id: Uuid,
        query: &str,
        model: &str,
        qvec: &[f32],
        max_label: Classification,
        entity_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<HybridHit>> {
        let fts = self
            .search_sources(project_id, query, max_label, entity_id, 50)
            .await?;
        let vec = self
            .vector_search_sources(project_id, model, qvec, max_label, entity_id, 80)
            .await?;
        // Best chunk per source, in vector order.
        let mut best: Vec<(Uuid, Option<i32>, Option<i32>, f32)> = vec![];
        for v in vec {
            if !best.iter().any(|b| b.0 == v.0) {
                best.push(v);
            }
        }
        let fts_ids: Vec<Uuid> = fts.iter().map(|h| h.id).collect();
        let vec_ids: Vec<Uuid> = best.iter().map(|b| b.0).collect();
        let fused = rrf(&[fts_ids.clone(), vec_ids.clone()], 60.0);
        let mut out = vec![];
        for (id, score) in fused.into_iter().take(limit.max(1) as usize) {
            let fr = fts_ids.iter().position(|x| *x == id);
            let vr = vec_ids.iter().position(|x| *x == id);
            let chunk = vr.map(|i| &best[i]);
            let (kind, title, published_at, classification, tainted, snippet) = match fr {
                Some(i) => {
                    let h = &fts[i];
                    (
                        h.kind.clone(),
                        h.title.clone(),
                        h.published_at,
                        h.classification,
                        h.tainted,
                        h.snippet.clone(),
                    )
                }
                None => {
                    let src = self.get_source(id).await?;
                    let (a, b) = chunk
                        .map(|c| (c.1.unwrap_or(0), c.2.unwrap_or(400)))
                        .unwrap_or((0, 400));
                    let text: String = src
                        .content
                        .chars()
                        .skip(a.max(0) as usize)
                        .take(((b - a).clamp(0, 400)) as usize)
                        .collect();
                    (
                        src.kind,
                        src.title,
                        src.published_at,
                        src.classification,
                        src.tainted,
                        text.split_whitespace().collect::<Vec<_>>().join(" "),
                    )
                }
            };
            out.push(HybridHit {
                id,
                kind,
                title,
                published_at,
                classification,
                tainted,
                snippet,
                fts_rank: fr.map(|i| i + 1),
                vector_rank: vr.map(|i| i + 1),
                similarity: chunk.map(|c| c.3),
                score,
                char_start: chunk.and_then(|c| c.1),
                char_end: chunk.and_then(|c| c.2),
            });
        }
        Ok(out)
    }

    // ----- citations ------------------------------------------------------

    /// Everything the side-by-side reader needs for one claim: the source,
    /// a window of text around the quote with the highlight offsets, the
    /// segment (page, table cell, bounding box) and the page's segments.
    pub async fn claim_citation(&self, claim_id: Uuid, window: usize) -> Result<Value> {
        let c = self.get_claim(claim_id).await?;
        let Some(sid) = c.source_id else {
            // A derived claim cites its inputs instead.
            let inputs: HashMap<String, Uuid> =
                serde_json::from_value(c.inputs.clone()).unwrap_or_default();
            return Ok(
                json!({"claim": c, "derived": true, "formula": c.formula, "inputs": inputs}),
            );
        };
        let src = self.get_source(sid).await?;
        let total = src.content.chars().count();
        let (a, b) = match (c.src_start, c.src_end) {
            (Some(a), Some(b)) => (a.max(0) as usize, b.max(0) as usize),
            _ => (0, 0),
        };
        let w0 = a.saturating_sub(window);
        let w1 = (b + window).min(total);
        let text: String = src.content.chars().skip(w0).take(w1 - w0).collect();
        let segment = match c.segment_id {
            Some(id) => Some(self.get_segment(id).await?),
            None => None,
        };
        let page_segments = match &segment {
            Some(sg) => self.source_segments(sid, Some(sg.page)).await?,
            None => vec![],
        };
        Ok(json!({
            "claim": c,
            "derived": false,
            "source": {
                "id": src.id, "title": src.title, "kind": src.kind, "url": src.url,
                "publisher": src.publisher, "published_at": src.published_at,
                "classification": src.classification, "tainted": src.tainted,
                "chars": total,
            },
            "window_start": w0,
            "text": text,
            "highlight": if c.src_start.is_some() { json!([a - w0, b - w0]) } else { Value::Null },
            "segment": segment,
            "page_segments": page_segments,
        }))
    }

    // ----- matrices -------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub async fn create_matrix(
        &self,
        project_id: Uuid,
        name: &str,
        description: &str,
        rows: &[NewMatrixRow],
        columns: &[NewMatrixColumn],
        budget_micros_per_cell: i64,
        classification: Classification,
        actor: &str,
    ) -> Result<Uuid> {
        if rows.is_empty() || columns.is_empty() {
            bail!("a matrix needs at least one row and one column");
        }
        if rows.len() * columns.len() > 5000 {
            bail!("a matrix may have at most 5,000 cells");
        }
        let id = Uuid::new_v4();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO matrices (id, project_id, name, description, budget_micros_per_cell, classification, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(project_id)
        .bind(name)
        .bind(description)
        .bind(budget_micros_per_cell)
        .bind(classification.as_i16())
        .bind(actor)
        .execute(&mut *tx)
        .await?;
        let mut row_ids = vec![];
        for (i, r) in rows.iter().enumerate() {
            let rid = Uuid::new_v4();
            sqlx::query("INSERT INTO matrix_rows (id, matrix_id, seq, label, entity_id, source_id) VALUES ($1, $2, $3, $4, $5, $6)")
                .bind(rid)
                .bind(id)
                .bind(i as i32)
                .bind(&r.label)
                .bind(r.entity_id)
                .bind(r.source_id)
                .execute(&mut *tx)
                .await?;
            row_ids.push(rid);
        }
        let mut col_ids = vec![];
        for (i, c) in columns.iter().enumerate() {
            let cid = Uuid::new_v4();
            sqlx::query("INSERT INTO matrix_columns (id, matrix_id, seq, question, metric, unit, period) VALUES ($1, $2, $3, $4, $5, $6, $7)")
                .bind(cid)
                .bind(id)
                .bind(i as i32)
                .bind(&c.question)
                .bind(&c.metric)
                .bind(&c.unit)
                .bind(&c.period)
                .execute(&mut *tx)
                .await?;
            col_ids.push(cid);
        }
        for r in &row_ids {
            for c in &col_ids {
                sqlx::query("INSERT INTO matrix_cells (id, matrix_id, row_id, col_id) VALUES ($1, $2, $3, $4)")
                    .bind(Uuid::new_v4())
                    .bind(id)
                    .bind(r)
                    .bind(c)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        self.log(
            NewEvent::new("matrix_created", actor)
                .project(project_id)
                .payload(json!({"matrix": id, "name": name, "rows": rows.len(), "columns": columns.len()})),
        )
        .await?;
        Ok(id)
    }

    pub async fn list_matrices(&self, project_id: Uuid) -> Result<Vec<Value>> {
        let rs = sqlx::query(
            "SELECT m.id, m.name, m.description, m.created_by, m.created_at, m.classification,
                    (SELECT count(*) FROM matrix_rows r WHERE r.matrix_id = m.id) AS rows,
                    (SELECT count(*) FROM matrix_columns c WHERE c.matrix_id = m.id) AS columns,
                    (SELECT count(*) FROM matrix_cells c WHERE c.matrix_id = m.id AND c.status = 'filled') AS filled,
                    (SELECT count(*) FROM matrix_cells c WHERE c.matrix_id = m.id) AS cells
             FROM matrices m WHERE m.project_id = $1 ORDER BY m.created_at DESC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| {
                Ok(json!({
                    "id": r.try_get::<Uuid, _>("id")?, "name": r.try_get::<String, _>("name")?,
                    "description": r.try_get::<String, _>("description")?,
                    "created_by": r.try_get::<String, _>("created_by")?,
                    "created_at": r.try_get::<DateTime<Utc>, _>("created_at")?,
                    "classification": Classification::from_i16(r.try_get("classification")?),
                    "rows": r.try_get::<i64, _>("rows")?, "columns": r.try_get::<i64, _>("columns")?,
                    "filled": r.try_get::<i64, _>("filled")?, "cells": r.try_get::<i64, _>("cells")?,
                }))
            })
            .collect()
    }

    /// A matrix with its rows, columns and cells (each cell with its claim's
    /// value and verification status). Cells whose task finished without a
    /// bound claim are marked failed here.
    pub async fn get_matrix(&self, id: Uuid) -> Result<Value> {
        sqlx::query(
            "UPDATE matrix_cells c SET status = 'failed', note = 'task finished without a verified claim', updated_at = now()
             FROM tasks t WHERE c.matrix_id = $1 AND c.task_id = t.id AND c.status = 'running'
               AND t.state IN ('done', 'cancelled')",
        )
        .bind(id)
        .execute(&self.pool)
        .await?;
        let m = sqlx::query("SELECT * FROM matrices WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("matrix {id} not found"))?;
        let rows = sqlx::query(
            "SELECT r.*, e.name AS entity_name, e.ticker, s.title AS source_title
             FROM matrix_rows r LEFT JOIN entities e ON e.id = r.entity_id LEFT JOIN sources s ON s.id = r.source_id
             WHERE r.matrix_id = $1 ORDER BY r.seq",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let cols = sqlx::query("SELECT * FROM matrix_columns WHERE matrix_id = $1 ORDER BY seq")
            .bind(id)
            .fetch_all(&self.pool)
            .await?;
        let cells = self.matrix_cells(id).await?;
        Ok(json!({
            "id": id,
            "project_id": m.try_get::<Uuid, _>("project_id")?,
            "name": m.try_get::<String, _>("name")?,
            "description": m.try_get::<String, _>("description")?,
            "classification": Classification::from_i16(m.try_get("classification")?),
            "budget_micros_per_cell": m.try_get::<i64, _>("budget_micros_per_cell")?,
            "rows": rows.iter().map(|r| Ok(json!({
                "id": r.try_get::<Uuid, _>("id")?, "label": r.try_get::<String, _>("label")?,
                "entity_id": r.try_get::<Option<Uuid>, _>("entity_id")?, "entity_name": r.try_get::<Option<String>, _>("entity_name")?,
                "ticker": r.try_get::<Option<String>, _>("ticker")?,
                "source_id": r.try_get::<Option<Uuid>, _>("source_id")?, "source_title": r.try_get::<Option<String>, _>("source_title")?,
            }))).collect::<Result<Vec<_>>>()?,
            "columns": cols.iter().map(|c| Ok(json!({
                "id": c.try_get::<Uuid, _>("id")?, "question": c.try_get::<String, _>("question")?,
                "metric": c.try_get::<Option<String>, _>("metric")?, "unit": c.try_get::<Option<String>, _>("unit")?,
                "period": c.try_get::<Option<String>, _>("period")?,
            }))).collect::<Result<Vec<_>>>()?,
            "cells": cells,
        }))
    }

    pub async fn matrix_cells(&self, matrix_id: Uuid) -> Result<Vec<MatrixCell>> {
        let rs = sqlx::query(
            "SELECT c.id, c.row_id, c.col_id, c.status, c.note, c.task_id, t.state AS task_state, c.claim_id,
                    k.value, k.unit, k.statement, k.status AS claim_status, k.source_id, k.page, k.classification
             FROM matrix_cells c LEFT JOIN tasks t ON t.id = c.task_id LEFT JOIN claims k ON k.id = c.claim_id
             WHERE c.matrix_id = $1",
        )
        .bind(matrix_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| {
                Ok(MatrixCell {
                    id: r.try_get("id")?,
                    row_id: r.try_get("row_id")?,
                    col_id: r.try_get("col_id")?,
                    status: r.try_get("status")?,
                    note: r.try_get("note")?,
                    task_id: r.try_get("task_id")?,
                    task_state: r.try_get("task_state")?,
                    claim_id: r.try_get("claim_id")?,
                    value: r.try_get("value")?,
                    unit: r.try_get("unit")?,
                    statement: r.try_get("statement")?,
                    claim_status: r.try_get("claim_status")?,
                    source_id: r.try_get("source_id")?,
                    page: r.try_get("page")?,
                    classification: r
                        .try_get::<Option<i16>, _>("classification")?
                        .map(Classification::from_i16),
                })
            })
            .collect()
    }

    /// Fan out: one analysis task per cell (only empty or failed cells unless
    /// `rerun_all`). Each task's goal names the cell, the entity, the source
    /// and the question; the worker answers with a verified claim and binds it
    /// with `fill_matrix_cell`. Returns the created task ids.
    pub async fn run_matrix(
        &self,
        matrix_id: Uuid,
        rerun_all: bool,
        actor: &str,
    ) -> Result<Vec<Uuid>> {
        let m = self.get_matrix(matrix_id).await?;
        let project_id: Uuid = serde_json::from_value(m["project_id"].clone())?;
        let classification: Classification = serde_json::from_value(m["classification"].clone())?;
        let budget = m["budget_micros_per_cell"].as_i64().unwrap_or(500_000);
        let rows: HashMap<String, &Value> = m["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| (r["id"].as_str().unwrap_or("").to_string(), r))
            .collect();
        let cols: HashMap<String, &Value> = m["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| (c["id"].as_str().unwrap_or("").to_string(), c))
            .collect();
        let cells = self.matrix_cells(matrix_id).await?;
        let mut created = vec![];
        for c in cells {
            if !rerun_all && !(c.status == "empty" || c.status == "failed") {
                continue;
            }
            let (Some(r), Some(col)) = (
                rows.get(&c.row_id.to_string()),
                cols.get(&c.col_id.to_string()),
            ) else {
                continue;
            };
            let label = r["label"].as_str().unwrap_or("");
            let q = col["question"].as_str().unwrap_or("");
            let mut goal = format!(
                "Answer one cell of the research matrix \"{}\".\nMatrix cell: {}\nRow: {}\nQuestion: {}\n",
                m["name"].as_str().unwrap_or(""), c.id, label, q
            );
            if let Some(e) = r["entity_id"].as_str() {
                goal.push_str(&format!(
                    "Entity: {} ({})\n",
                    r["entity_name"].as_str().unwrap_or(label),
                    e
                ));
            }
            if let Some(sid) = r["source_id"].as_str() {
                goal.push_str(&format!(
                    "Source: {sid} ({})\n",
                    r["source_title"].as_str().unwrap_or("")
                ));
            }
            for (k, label) in [("metric", "Metric"), ("unit", "Unit"), ("period", "Period")] {
                if let Some(v) = col[k].as_str() {
                    goal.push_str(&format!("{label}: {v}\n"));
                }
            }
            goal.push_str(
                "Find the answer in the source (read_source / search_sources), record it with record_claim quoting the exact text \
                 (or derive it with a formula), then call fill_matrix_cell with the cell id and the verified claim id. \
                 If the source does not contain the answer, call fill_matrix_cell with not_found and a note, then submit.",
            );
            let mut t = NewTask::new(
                project_id,
                format!("Matrix: {label} — {}", clip(q, 60)),
                goal,
            );
            t.kind = TaskKind::Analysis;
            t.classification = classification;
            t.budget_micros = budget;
            t.acceptance = s("The cell is bound to a verified claim that answers the question for this row, or marked not_found with a reason.");
            t.created_by = actor.to_string();
            let task = self.create_task(&t).await?;
            sqlx::query("UPDATE matrix_cells SET task_id = $2, status = 'running', claim_id = NULL, note = '', updated_at = now() WHERE id = $1")
                .bind(c.id)
                .bind(task.id)
                .execute(&self.pool)
                .await?;
            created.push(task.id);
        }
        self.log(
            NewEvent::new("matrix_run", actor)
                .project(project_id)
                .payload(json!({"matrix": matrix_id, "tasks": created.len()})),
        )
        .await?;
        Ok(created)
    }

    /// Bind a cell to a verified claim recorded by the cell's own task, or mark
    /// it not found. Returns the matrix id.
    pub async fn fill_matrix_cell(
        &self,
        cell_id: Uuid,
        task_id: Uuid,
        claim_id: Option<Uuid>,
        not_found: Option<&str>,
    ) -> Result<Uuid> {
        let r = sqlx::query("SELECT matrix_id, task_id FROM matrix_cells WHERE id = $1")
            .bind(cell_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("matrix cell {cell_id} not found"))?;
        let matrix_id: Uuid = r.try_get("matrix_id")?;
        let owner: Option<Uuid> = r.try_get("task_id")?;
        if owner != Some(task_id) {
            bail!("cell {cell_id} belongs to another task");
        }
        match (claim_id, not_found) {
            (Some(cid), _) => {
                let c = self.get_claim(cid).await?;
                if c.task_id != Some(task_id) {
                    bail!("claim {cid} was not recorded by this task");
                }
                if c.status != "verified" {
                    bail!(
                        "claim {cid} is {} ({}); only verified claims can fill a cell",
                        c.status,
                        c.verify_note
                    );
                }
                sqlx::query("UPDATE matrix_cells SET claim_id = $2, status = 'filled', note = '', updated_at = now() WHERE id = $1")
                    .bind(cell_id)
                    .bind(cid)
                    .execute(&self.pool)
                    .await?;
            }
            (None, Some(note)) => {
                sqlx::query("UPDATE matrix_cells SET claim_id = NULL, status = 'not_found', note = $2, updated_at = now() WHERE id = $1")
                    .bind(cell_id)
                    .bind(note)
                    .execute(&self.pool)
                    .await?;
            }
            (None, None) => bail!("give a verified claim id, or not_found with a reason"),
        }
        Ok(matrix_id)
    }

    /// The matrix cell a task was created for, if any.
    pub async fn cell_for_task(&self, task_id: Uuid) -> Result<Option<Uuid>> {
        Ok(
            sqlx::query_scalar("SELECT id FROM matrix_cells WHERE task_id = $1")
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    // ----- redlines -------------------------------------------------------

    /// The most recent earlier filing for the same entity whose title starts
    /// with the same form (e.g. "10-Q"), for automatic redlining.
    pub async fn previous_filing(&self, source_id: Uuid) -> Result<Option<Uuid>> {
        let src = self.get_source(source_id).await?;
        let Some(entity) = src.entity_id else {
            return Ok(None);
        };
        let form = src
            .title
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string();
        if form.is_empty() {
            return Ok(None);
        }
        Ok(sqlx::query_scalar(
            "SELECT id FROM sources
             WHERE entity_id = $1 AND kind = 'filing' AND id <> $2 AND split_part(title, ' ', 1) = $3
               AND coalesce(published_at, retrieved_at) < coalesce($4, now())
             ORDER BY coalesce(published_at, retrieved_at) DESC LIMIT 1",
        )
        .bind(entity)
        .bind(source_id)
        .bind(&form)
        .bind(src.published_at)
        .fetch_optional(&self.pool)
        .await?)
    }

    /// Redline two stored sources, persist the result, and when anything is
    /// material emit a `filing_redline` signal (which fires matching
    /// triggers). Returns (redline id, signal id).
    pub async fn redline_sources(
        &self,
        prev: Uuid,
        cur: Uuid,
        threshold: f64,
        actor: &str,
    ) -> Result<(Uuid, Option<i64>, cadre_core::redline::Redline)> {
        let a = self.get_source(prev).await?;
        let b = self.get_source(cur).await?;
        let r = cadre_core::redline::redline(&a.content, &b.content, threshold);
        let result = serde_json::to_value(&r)?;
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO redlines (id, entity_id, prev_source_id, cur_source_id, max_materiality, material, result, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (prev_source_id, cur_source_id) DO UPDATE SET max_materiality = EXCLUDED.max_materiality,
                 material = EXCLUDED.material, result = EXCLUDED.result
             RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(b.entity_id.or(a.entity_id))
        .bind(prev)
        .bind(cur)
        .bind(r.max_materiality)
        .bind(&r.material)
        .bind(&result)
        .bind(actor)
        .fetch_one(&self.pool)
        .await?;
        let mut signal = None;
        if !r.material.is_empty() {
            let flags: Vec<String> = r
                .sections
                .iter()
                .filter(|s| r.material.contains(&s.key))
                .flat_map(|s| s.flags.iter().map(move |f| format!("{}: {f}", s.key)))
                .collect();
            let res = self
                .ingest_signal(
                    "filing_redline",
                    b.entity_id,
                    &json!({"redline": id, "previous": prev, "current": cur, "title": b.title,
                            "material": r.material, "max_materiality": r.max_materiality, "flags": flags}),
                    actor,
                )
                .await?;
            sqlx::query("UPDATE redlines SET signal_id = $2 WHERE id = $1")
                .bind(id)
                .bind(res.signal_id)
                .execute(&self.pool)
                .await?;
            signal = Some(res.signal_id);
        }
        Ok((id, signal, r))
    }

    pub async fn list_redlines(&self, entity_id: Option<Uuid>, limit: i64) -> Result<Vec<Value>> {
        let rs = sqlx::query(
            "SELECT r.id, r.entity_id, e.name AS entity_name, r.prev_source_id, r.cur_source_id, p.title AS prev_title,
                    c.title AS cur_title, r.max_materiality, r.material, r.signal_id, r.created_at
             FROM redlines r JOIN sources p ON p.id = r.prev_source_id JOIN sources c ON c.id = r.cur_source_id
             LEFT JOIN entities e ON e.id = r.entity_id
             WHERE ($1::uuid IS NULL OR r.entity_id = $1) ORDER BY r.created_at DESC LIMIT $2",
        )
        .bind(entity_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| {
                Ok(json!({
                    "id": r.try_get::<Uuid, _>("id")?, "entity_id": r.try_get::<Option<Uuid>, _>("entity_id")?,
                    "entity_name": r.try_get::<Option<String>, _>("entity_name")?,
                    "prev_source_id": r.try_get::<Uuid, _>("prev_source_id")?, "cur_source_id": r.try_get::<Uuid, _>("cur_source_id")?,
                    "prev_title": r.try_get::<String, _>("prev_title")?, "cur_title": r.try_get::<String, _>("cur_title")?,
                    "max_materiality": r.try_get::<f64, _>("max_materiality")?, "material": r.try_get::<Vec<String>, _>("material")?,
                    "signal_id": r.try_get::<Option<i64>, _>("signal_id")?, "created_at": r.try_get::<DateTime<Utc>, _>("created_at")?,
                }))
            })
            .collect()
    }

    pub async fn get_redline(&self, id: Uuid) -> Result<Value> {
        let r = sqlx::query("SELECT result FROM redlines WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("redline {id} not found"))?;
        Ok(r.try_get("result")?)
    }
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}
