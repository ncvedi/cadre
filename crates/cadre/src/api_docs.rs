//! Control Room API for document intelligence: layout-preserving ingestion,
//! hybrid search, citations, research matrices and filing redlines.

use std::sync::Arc;

use anyhow::anyhow;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use cadre_core::{usd_to_micros, Classification};
use cadre_gateway::ingest::{embed_query, store_document, RawDoc};
use cadre_store::{NewMatrixColumn, NewMatrixRow, NewSource};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::server::{clearance, user, ApiError, App, St, R};

pub(crate) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route(
            "/api/projects/{id}/documents",
            post(ingest_document).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route("/api/projects/{id}/search", get(hybrid_search))
        .route("/api/sources/{id}/segments", get(segments))
        .route("/api/claims/{id}/citation", get(citation))
        .route(
            "/api/projects/{id}/matrices",
            get(list_matrices).post(create_matrix),
        )
        .route("/api/matrices/{id}", get(get_matrix))
        .route("/api/matrices/{id}/run", post(run_matrix))
        .route("/api/redlines", get(list_redlines).post(create_redline))
        .route("/api/redlines/{id}", get(get_redline))
        .route("/api/embeddings/backfill", post(backfill))
}

fn actor(h: &HeaderMap) -> String {
    format!("human:{}", user(h))
}

fn forbid(what: &str) -> ApiError {
    ApiError(anyhow!("forbidden: {what} is above your clearance"))
}

#[derive(Deserialize)]
struct DocIn {
    kind: String,
    title: String,
    /// html | pdf | layout_text | transcript | text | auto
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    content: Option<String>,
    /// Base64 bytes (PDFs).
    #[serde(default)]
    content_base64: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    entity: Option<String>,
    #[serde(default)]
    published_at: Option<DateTime<Utc>>,
    #[serde(default)]
    classification: Option<Classification>,
    #[serde(default)]
    untrusted: bool,
    /// Store firm-wide (no project), e.g. public filings.
    #[serde(default)]
    firm_wide: bool,
}

async fn ingest_document(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(i): Json<DocIn>,
) -> R<Value> {
    let s = &app.deps.store;
    let bytes = match &i.content_base64 {
        Some(b) => Some(
            base64::engine::general_purpose::STANDARD
                .decode(b.trim())
                .map_err(|e| anyhow!("content_base64 is not valid base64: {e}"))?,
        ),
        None => None,
    };
    let fmt = i.format.clone().or_else(|| {
        (i.kind == "transcript" || i.kind == "expert_call").then(|| "transcript".into())
    });
    let raw = RawDoc::from_parts(fmt.as_deref(), i.content.clone(), bytes)?;
    let preview = raw.parse()?;
    let mut label = i.classification.unwrap_or(Classification::Internal);
    let flagged = cadre_core::mnpi::detect(&i.kind, &format!("{}\n{}", i.title, preview.text));
    if flagged.is_some() {
        label = Classification::Restricted;
    }
    if label > clearance(&app, &h, Some(id)).await {
        return Err(forbid("a document at this label"));
    }
    let entity_id = match i.entity.as_deref() {
        Some(r) => s.resolve_entity(r).await?.map(|e| e.id),
        None => None,
    };
    let (sid, new, doc) = store_document(
        s,
        app.deps.tool_config.embedder.as_ref(),
        NewSource {
            project_id: (!i.firm_wide).then_some(id),
            kind: i.kind.clone(),
            title: i.title.clone(),
            url: i.url,
            publisher: None,
            entity_id,
            published_at: i.published_at,
            content: String::new(),
            classification: label,
            tainted: i.untrusted,
            license: None,
            added_by: actor(&h),
        },
        &raw,
    )
    .await?;
    if let Some(reason) = &flagged {
        s.log(
            cadre_store::NewEvent::new("mnpi_flagged", actor(&h))
                .project(id)
                .label(Classification::Restricted)
                .payload(json!({"title": i.title, "reason": reason, "source": sid})),
        )
        .await?;
    }
    let tables = doc
        .segments
        .iter()
        .filter_map(|s| s.cell.map(|c| c.table))
        .max()
        .unwrap_or(0);
    let mut redline = Value::Null;
    if new && i.kind == "filing" {
        if let Some(prev) = s.previous_filing(sid).await? {
            let (rid, signal, r) = s.redline_sources(prev, sid, 0.35, &actor(&h)).await?;
            redline =
                json!({"id": rid, "previous": prev, "material": r.material, "signal": signal});
        }
    }
    Ok(Json(json!({
        "id": sid, "new": new, "format": raw.format(), "pages": doc.pages, "segments": doc.segments.len(),
        "tables": tables, "chars": doc.text.chars().count(), "classification": label,
        "mnpi_flag": flagged, "redline": redline,
    })))
}

#[derive(Deserialize)]
struct SearchQ {
    q: String,
    #[serde(default)]
    entity: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
}

async fn hybrid_search(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<SearchQ>,
) -> R<Value> {
    let s = &app.deps.store;
    let max = clearance(&app, &h, Some(id)).await;
    let entity = match q.entity.as_deref() {
        Some(r) => s.resolve_entity(r).await?.map(|e| e.id),
        None => None,
    };
    let e = app.deps.tool_config.embedder.as_ref();
    let qv = embed_query(e, &q.q).await?;
    let hits = s
        .hybrid_search_sources(
            id,
            &q.q,
            e.model(),
            &qv,
            max,
            entity,
            q.limit.unwrap_or(20).min(100),
        )
        .await?;
    Ok(Json(
        json!({"model": e.model(), "pgvector": s.has_pgvector().await?, "hits": hits}),
    ))
}

#[derive(Deserialize)]
struct PageQ {
    #[serde(default)]
    page: Option<i32>,
}

async fn segments(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<PageQ>,
) -> R<Value> {
    let src = app.deps.store.get_source(id).await?;
    if src.classification > clearance(&app, &h, src.project_id).await {
        return Err(forbid("this source"));
    }
    Ok(Json(json!(
        app.deps.store.source_segments(id, q.page).await?
    )))
}

#[derive(Deserialize)]
struct WinQ {
    #[serde(default)]
    window: Option<usize>,
}

async fn citation(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<WinQ>,
) -> R<Value> {
    let s = &app.deps.store;
    let c = s.get_claim(id).await?;
    let max = clearance(&app, &h, Some(c.project_id)).await;
    if c.classification > max {
        return Err(forbid("this claim"));
    }
    if let Some(sid) = c.source_id {
        if s.get_source(sid).await?.classification > max {
            return Err(forbid("this claim's source"));
        }
    }
    Ok(Json(
        s.claim_citation(id, q.window.unwrap_or(1500).min(20_000))
            .await?,
    ))
}

async fn list_matrices(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(app.deps.store.list_matrices(id).await?)))
}

#[derive(Deserialize)]
struct RowIn {
    label: String,
    #[serde(default)]
    entity: Option<String>,
    #[serde(default)]
    source_id: Option<Uuid>,
}

#[derive(Deserialize)]
struct MatrixIn {
    name: String,
    #[serde(default)]
    description: String,
    rows: Vec<RowIn>,
    columns: Vec<NewMatrixColumn>,
    #[serde(default)]
    budget_usd_per_cell: Option<f64>,
    #[serde(default)]
    classification: Option<Classification>,
    /// Start the fan-out immediately.
    #[serde(default)]
    run: bool,
}

async fn create_matrix(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(m): Json<MatrixIn>,
) -> R<Value> {
    let s = &app.deps.store;
    let mut rows = vec![];
    for r in m.rows {
        let entity_id = match r.entity.as_deref() {
            Some(e) => Some(
                s.resolve_entity(e)
                    .await?
                    .ok_or_else(|| anyhow!("no entity matches {e:?}"))?
                    .id,
            ),
            None => None,
        };
        rows.push(NewMatrixRow {
            label: r.label,
            entity_id,
            source_id: r.source_id,
        });
    }
    let mid = s
        .create_matrix(
            id,
            &m.name,
            &m.description,
            &rows,
            &m.columns,
            usd_to_micros(m.budget_usd_per_cell.unwrap_or(0.5)),
            m.classification.unwrap_or(Classification::Internal),
            &actor(&h),
        )
        .await?;
    let tasks = if m.run {
        s.run_matrix(mid, false, &actor(&h)).await?
    } else {
        vec![]
    };
    Ok(Json(json!({"id": mid, "tasks": tasks})))
}

async fn get_matrix(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    let mut m = app.deps.store.get_matrix(id).await?;
    let project: Uuid = serde_json::from_value(m["project_id"].clone())?;
    let max = clearance(&app, &h, Some(project)).await;
    let label: Classification = serde_json::from_value(m["classification"].clone())?;
    if label > max {
        return Err(forbid("this matrix"));
    }
    // Withhold any cell whose claim is above the caller's clearance.
    if let Some(cells) = m["cells"].as_array_mut() {
        for c in cells {
            let cl: Option<Classification> = serde_json::from_value(c["classification"].clone())
                .ok()
                .flatten();
            if cl.is_some_and(|l| l > max) {
                for k in ["value", "statement", "claim_id", "source_id", "page"] {
                    c[k] = Value::Null;
                }
                c["status"] = json!("withheld");
            }
        }
    }
    Ok(Json(m))
}

#[derive(Deserialize, Default)]
struct RunIn {
    #[serde(default)]
    rerun_all: bool,
}

async fn run_matrix(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    body: Option<Json<RunIn>>,
) -> R<Value> {
    let r = body.map(|b| b.0).unwrap_or_default();
    let tasks = app
        .deps
        .store
        .run_matrix(id, r.rerun_all, &actor(&h))
        .await?;
    Ok(Json(json!({"tasks": tasks})))
}

#[derive(Deserialize)]
struct RedlineQ {
    #[serde(default)]
    entity: Option<String>,
}

async fn list_redlines(State(app): St, Query(q): Query<RedlineQ>) -> R<Value> {
    let s = &app.deps.store;
    let entity = match q.entity.as_deref() {
        Some(r) => s.resolve_entity(r).await?.map(|e| e.id),
        None => None,
    };
    Ok(Json(json!(s.list_redlines(entity, 100).await?)))
}

#[derive(Deserialize)]
struct RedlineIn {
    #[serde(default)]
    previous: Option<Uuid>,
    current: Uuid,
    #[serde(default)]
    threshold: Option<f64>,
}

async fn create_redline(State(app): St, h: HeaderMap, Json(i): Json<RedlineIn>) -> R<Value> {
    let s = &app.deps.store;
    let cur = s.get_source(i.current).await?;
    let max = clearance(&app, &h, cur.project_id).await;
    let prev = match i.previous {
        Some(p) => p,
        None => s
            .previous_filing(i.current)
            .await?
            .ok_or_else(|| anyhow!("no earlier filing of the same form; pass previous"))?,
    };
    if cur.classification > max || s.get_source(prev).await?.classification > max {
        return Err(forbid("these filings"));
    }
    let (id, signal, r) = s
        .redline_sources(prev, i.current, i.threshold.unwrap_or(0.35), &actor(&h))
        .await?;
    Ok(Json(json!({"id": id, "signal": signal, "redline": r})))
}

async fn get_redline(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(app.deps.store.get_redline(id).await?))
}

async fn backfill(State(app): St) -> R<Value> {
    let n = cadre_gateway::ingest::backfill(
        &app.deps.store,
        app.deps.tool_config.embedder.as_ref(),
        10_000,
    )
    .await?;
    Ok(Json(
        json!({"indexed": n, "model": app.deps.tool_config.embedder.model()}),
    ))
}
