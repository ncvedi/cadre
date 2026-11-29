//! Control Room API for the research substrate, coverage, decisions and
//! institutional controls. Reads are filtered by the caller's clearance (raised
//! while wall-crossed onto a project); writes are role-checked by the auth
//! middleware in `server.rs`.

use std::sync::Arc;

use anyhow::anyhow;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use cadre_core::risk::{self, Shocks};
use cadre_core::Classification;
use cadre_store::{NewEntity, NewSource, NewThesis, NewTrigger, PositionIn};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::server::{clearance, user, ApiError, App, St, R};

pub(crate) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/metrics", get(prometheus))
        .route("/api/entities", get(find_entities).post(upsert_entity))
        .route("/api/entities/{id}", get(get_entity))
        .route("/api/entities/{id}/metrics/{metric}", get(metric_series))
        .route("/api/edges", post(link))
        .route("/api/metrics", post(add_metric))
        .route(
            "/api/projects/{id}/sources",
            get(search_sources).post(add_source),
        )
        .route("/api/sources/{id}", get(get_source))
        .route("/api/projects/{id}/claims", get(project_claims))
        .route("/api/tasks/{id}/claims", get(task_claims))
        .route("/api/signals", post(ingest_signal))
        .route(
            "/api/projects/{id}/triggers",
            get(list_triggers).post(create_trigger),
        )
        .route("/api/triggers/{id}", post(update_trigger))
        .route(
            "/api/projects/{id}/theses",
            get(list_theses).post(create_thesis),
        )
        .route("/api/theses/{id}", get(get_thesis).post(update_thesis))
        .route("/api/theses/{id}/evaluate", post(evaluate_thesis))
        .route("/api/projects/{id}/changes", get(changes))
        .route("/api/projects/{id}/forecasts", get(forecasts))
        .route("/api/calibration", get(calibration))
        .route("/api/routes", get(list_routes).post(set_route))
        .route("/api/books", get(list_books).post(upsert_book))
        .route("/api/books/{name}/positions", post(load_positions))
        .route("/api/books/{name}/risk", get(book_risk))
        .route("/api/scenarios", get(list_scenarios).post(save_scenario))
        .route("/api/operators", get(list_operators).post(create_operator))
        .route("/api/operators/{name}/active", post(set_operator_active))
        .route("/api/wall-crossings", get(list_crossings).post(cross_wall))
        .route("/api/wall-crossings/{id}/end", post(end_crossing))
        .route("/api/audit/verify", get(verify_audit))
}

fn actor(h: &HeaderMap) -> String {
    format!("human:{}", user(h))
}

fn forbid(what: &str) -> ApiError {
    ApiError(anyhow!("forbidden: {what} is above your clearance"))
}

// ----- metrics ---------------------------------------------------------

/// Prometheus text exposition: agents, board, spend, approvals, claims, audit.
async fn prometheus(State(app): St) -> Result<impl IntoResponse, ApiError> {
    let pool = &app.deps.store.pool;
    let mut out = String::new();
    let mut gauge = |name: &str, help: &str, rows: Vec<(String, f64)>| {
        out.push_str(&format!("# HELP {name} {help}\n# TYPE {name} gauge\n"));
        for (labels, v) in rows {
            out.push_str(&format!("{name}{labels} {v}\n"));
        }
    };
    gauge(
        "cadre_running_agents",
        "Agents running in this process.",
        vec![(String::new(), app.orch.running_count().await as f64)],
    );
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT p.name, t.state, count(*) FROM tasks t JOIN projects p ON p.id = t.project_id GROUP BY 1, 2",
    )
    .fetch_all(pool)
    .await?;
    gauge(
        "cadre_tasks",
        "Tasks by project and state.",
        rows.into_iter()
            .map(|(p, s, n)| {
                (
                    format!("{{project=\"{}\",state=\"{s}\"}}", p.replace('"', "'")),
                    n as f64,
                )
            })
            .collect(),
    );
    let rows: Vec<(String, i64, i64)> =
        sqlx::query_as("SELECT name, spent_micros, budget_micros FROM projects")
            .fetch_all(pool)
            .await?;
    gauge(
        "cadre_project_spend_usd",
        "Spend per project in USD.",
        rows.iter()
            .map(|(p, s, _)| {
                (
                    format!("{{project=\"{}\"}}", p.replace('"', "'")),
                    *s as f64 / 1e6,
                )
            })
            .collect(),
    );
    gauge(
        "cadre_project_budget_usd",
        "Budget per project in USD.",
        rows.iter()
            .map(|(p, _, b)| {
                (
                    format!("{{project=\"{}\"}}", p.replace('"', "'")),
                    *b as f64 / 1e6,
                )
            })
            .collect(),
    );
    let scalar =
        |sql: &'static str| async move { sqlx::query_scalar::<_, i64>(sql).fetch_one(pool).await };
    gauge(
        "cadre_pending_approvals",
        "Held tool calls awaiting a person.",
        vec![(
            String::new(),
            scalar("SELECT count(*) FROM approvals WHERE status = 'pending'").await? as f64,
        )],
    );
    gauge(
        "cadre_claims_verified",
        "Verified claims.",
        vec![(
            String::new(),
            scalar("SELECT count(*) FROM claims WHERE status = 'verified'").await? as f64,
        )],
    );
    gauge(
        "cadre_claims_failed",
        "Claims that failed verification.",
        vec![(
            String::new(),
            scalar("SELECT count(*) FROM claims WHERE status = 'failed'").await? as f64,
        )],
    );
    gauge(
        "cadre_open_forecasts",
        "Forecasts awaiting resolution.",
        vec![(
            String::new(),
            scalar("SELECT count(*) FROM forecasts WHERE status = 'open'").await? as f64,
        )],
    );
    gauge(
        "cadre_undelivered_outbox",
        "Outbox items not yet delivered.",
        vec![(
            String::new(),
            scalar("SELECT count(*) FROM outbox WHERE delivered_at IS NULL").await? as f64,
        )],
    );
    gauge("cadre_unsealed_events", "Audit events not yet in the hash chain.", vec![(String::new(), scalar("SELECT count(*) FROM events e WHERE NOT EXISTS (SELECT 1 FROM event_seals s WHERE s.event_id = e.id)").await? as f64)]);
    gauge(
        "cadre_restricted_blocks_total",
        "Calls blocked by the restricted list.",
        vec![(
            String::new(),
            scalar("SELECT count(*) FROM events WHERE kind = 'restricted_blocked'").await? as f64,
        )],
    );
    Ok(([("content-type", "text/plain; version=0.0.4")], out))
}

// ----- entities ----------------------------------------------------------

#[derive(Deserialize)]
struct Q {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    as_of: Option<DateTime<Utc>>,
    #[serde(default)]
    since_hours: Option<f64>,
    #[serde(default)]
    project: Option<Uuid>,
    #[serde(default)]
    status: Option<String>,
}

async fn find_entities(State(app): St, Query(q): Query<Q>) -> R<Value> {
    Ok(Json(json!(match q.q.as_deref() {
        Some(s) if !s.is_empty() => app.deps.store.find_entities(s, 50).await?,
        _ => app.deps.store.list_entities(500).await?,
    })))
}

async fn upsert_entity(State(app): St, h: HeaderMap, Json(e): Json<NewEntity>) -> R<Value> {
    Ok(Json(json!(
        app.deps.store.upsert_entity(&e, &actor(&h)).await?
    )))
}

async fn get_entity(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    let s = &app.deps.store;
    Ok(Json(json!({
        "entity": s.get_entity(id).await?,
        "metrics": s.entity_metrics(id).await?.into_iter().map(|(m, latest, n)| json!({"metric": m, "latest_period": latest, "points": n})).collect::<Vec<_>>(),
        "upstream": s.neighbors(id, &[], 2, true).await?,
        "downstream": s.neighbors(id, &[], 2, false).await?,
    })))
}

async fn metric_series(
    State(app): St,
    h: HeaderMap,
    Path((id, metric)): Path<(Uuid, String)>,
    Query(q): Query<Q>,
) -> R<Value> {
    let max = clearance(&app, &h, None).await;
    Ok(Json(json!(
        app.deps
            .store
            .metric_series(Some(id), &metric, q.as_of, max, 200)
            .await?
    )))
}

#[derive(Deserialize)]
struct EdgeIn {
    src: String,
    dst: String,
    kind: String,
    #[serde(default)]
    weight: Option<f64>,
    #[serde(default)]
    source_id: Option<Uuid>,
    #[serde(default)]
    attrs: Option<Value>,
}

async fn link(State(app): St, h: HeaderMap, Json(e): Json<EdgeIn>) -> R<Value> {
    let s = &app.deps.store;
    let src = s
        .resolve_entity(&e.src)
        .await?
        .ok_or_else(|| anyhow!("no entity {}", e.src))?;
    let dst = s
        .resolve_entity(&e.dst)
        .await?
        .ok_or_else(|| anyhow!("no entity {}", e.dst))?;
    let id = s
        .link_entities(
            src.id,
            dst.id,
            &e.kind,
            e.weight,
            e.source_id,
            e.attrs.unwrap_or_else(|| json!({})),
            &actor(&h),
        )
        .await?;
    Ok(Json(json!({"id": id})))
}

#[derive(Deserialize)]
struct MetricIn {
    entity: String,
    metric: String,
    period_end: chrono::NaiveDate,
    value: f64,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    period: Option<String>,
    /// When the value became public; defaults to now.
    #[serde(default)]
    valid_at: Option<DateTime<Utc>>,
    #[serde(default)]
    classification: Option<Classification>,
}

/// Feed a metric observation (alt data, prices, a vendor series) into the
/// bitemporal store. Thesis criteria watching it are re-checked at once.
async fn add_metric(State(app): St, h: HeaderMap, Json(m): Json<MetricIn>) -> R<Value> {
    let s = &app.deps.store;
    let e = s
        .resolve_entity(&m.entity)
        .await?
        .ok_or_else(|| anyhow!("no entity matches {:?}", m.entity))?;
    let added = s
        .add_metric_point(&cadre_store::NewMetricPoint {
            entity_id: Some(e.id),
            metric: m.metric.clone(),
            period_end: m.period_end,
            period: m.period,
            value: m.value,
            unit: m.unit,
            valid_at: m.valid_at.unwrap_or_else(Utc::now),
            known_at: None,
            claim_id: None,
            source_id: None,
            classification: m.classification.unwrap_or(Classification::Internal),
            author: actor(&h),
        })
        .await?;
    let changes = s
        .evaluate_criteria(None, Some(e.id), Some(&m.metric))
        .await?;
    Ok(Json(json!({"added": added, "criteria_changes": changes})))
}

// ----- sources and claims ----------------------------------------------

async fn search_sources(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<Q>,
) -> R<Value> {
    let max = clearance(&app, &h, Some(id)).await;
    Ok(Json(json!(
        app.deps
            .store
            .search_sources(id, q.q.as_deref().unwrap_or(""), max, None, 50)
            .await?
    )))
}

#[derive(Deserialize)]
struct SourceIn {
    kind: String,
    title: String,
    content: String,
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
}

async fn add_source(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(i): Json<SourceIn>,
) -> R<Value> {
    let s = &app.deps.store;
    let mut label = i.classification.unwrap_or(Classification::Internal);
    let flagged = cadre_core::mnpi::detect(&i.kind, &format!("{}\n{}", i.title, i.content));
    if flagged.is_some() {
        label = Classification::Restricted;
    }
    let entity_id = match i.entity.as_deref() {
        Some(r) => s.resolve_entity(r).await?.map(|e| e.id),
        None => None,
    };
    let (sid, new) = s
        .add_source(&NewSource {
            project_id: Some(id),
            kind: i.kind,
            title: i.title.clone(),
            url: i.url,
            publisher: None,
            entity_id,
            published_at: i.published_at,
            content: i.content,
            classification: label,
            tainted: i.untrusted,
            license: None,
            added_by: actor(&h),
        })
        .await?;
    if let Some(reason) = &flagged {
        s.log(
            cadre_store::NewEvent::new("mnpi_flagged", actor(&h))
                .project(id)
                .label(Classification::Restricted)
                .payload(json!({"source": sid, "title": i.title, "reason": reason})),
        )
        .await?;
    }
    Ok(Json(
        json!({"id": sid, "new": new, "classification": label, "mnpi_flag": flagged}),
    ))
}

async fn get_source(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    let src = app.deps.store.get_source(id).await?;
    if src.classification > clearance(&app, &h, src.project_id).await {
        return Err(forbid("this source"));
    }
    Ok(Json(json!(src)))
}

async fn project_claims(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<Q>,
) -> R<Value> {
    let max = clearance(&app, &h, Some(id)).await;
    Ok(Json(json!(
        app.deps
            .store
            .search_claims(id, None, None, q.q.as_deref(), max, 500)
            .await?
    )))
}

async fn task_claims(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    let task = app.deps.store.get_task(id).await?;
    if task.classification > clearance(&app, &h, Some(task.project_id)).await {
        return Err(forbid("this task"));
    }
    Ok(Json(json!(app.deps.store.claims_for_task(id).await?)))
}

// ----- coverage ------------------------------------------------------------

#[derive(Deserialize)]
struct SignalIn {
    kind: String,
    #[serde(default)]
    entity: Option<String>,
    #[serde(default)]
    payload: Value,
    #[serde(default)]
    source: Option<String>,
}

/// Inbound events from feeders (EDGAR RSS, transcript vendors, price alerts,
/// permit scrapers). Matching triggers turn them into tasks.
async fn ingest_signal(State(app): St, h: HeaderMap, Json(i): Json<SignalIn>) -> R<Value> {
    let s = &app.deps.store;
    let entity = match i.entity.as_deref() {
        Some(r) => Some(
            s.resolve_entity(r)
                .await?
                .ok_or_else(|| anyhow!("no entity matches {r:?}"))?
                .id,
        ),
        None => None,
    };
    let payload = if i.payload.is_null() {
        json!({})
    } else {
        i.payload
    };
    Ok(Json(json!(
        s.ingest_signal(
            &i.kind,
            entity,
            &payload,
            &i.source.unwrap_or_else(|| actor(&h))
        )
        .await?
    )))
}

async fn list_triggers(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(app.deps.store.list_triggers(id).await?)))
}

async fn create_trigger(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(t): Json<NewTrigger>,
) -> R<Value> {
    Ok(Json(json!(
        app.deps.store.create_trigger(id, &t, &actor(&h)).await?
    )))
}

#[derive(Deserialize)]
struct EnabledIn {
    enabled: bool,
}

async fn update_trigger(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(e): Json<EnabledIn>,
) -> R<Value> {
    app.deps
        .store
        .set_trigger_enabled(id, e.enabled, &actor(&h))
        .await?;
    Ok(Json(json!({"ok": true})))
}

async fn list_theses(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    let max = clearance(&app, &h, Some(id)).await;
    Ok(Json(json!(app.deps.store.list_theses(id, max).await?)))
}

async fn create_thesis(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(t): Json<NewThesis>,
) -> R<Value> {
    Ok(Json(json!(
        app.deps.store.create_thesis(id, &t, &actor(&h)).await?
    )))
}

async fn get_thesis(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    let t = app.deps.store.get_thesis(id).await?;
    if t.classification > clearance(&app, &h, Some(t.project_id)).await {
        return Err(forbid("this thesis"));
    }
    Ok(Json(json!(t)))
}

#[derive(Deserialize)]
struct ThesisUpdateIn {
    #[serde(default)]
    confidence: Option<f32>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    note: String,
}

async fn update_thesis(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(u): Json<ThesisUpdateIn>,
) -> R<Value> {
    Ok(Json(json!(
        app.deps
            .store
            .update_thesis(id, u.confidence, u.status.as_deref(), &u.note, &actor(&h))
            .await?
    )))
}

async fn evaluate_thesis(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(
        app.deps
            .store
            .evaluate_criteria(Some(id), None, None)
            .await?
    )))
}

/// The morning brief's data: what changed in a project in the last N hours.
async fn changes(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<Q>,
) -> R<Value> {
    let max = clearance(&app, &h, Some(id)).await;
    let since =
        Utc::now() - chrono::Duration::seconds((q.since_hours.unwrap_or(24.0) * 3600.0) as i64);
    Ok(Json(app.deps.store.changes_since(id, since, max).await?))
}

// ----- decisions -----------------------------------------------------------

async fn forecasts(State(app): St, Path(id): Path<Uuid>, Query(q): Query<Q>) -> R<Value> {
    Ok(Json(json!(
        app.deps
            .store
            .list_forecasts(id, q.status.as_deref(), 500)
            .await?
    )))
}

async fn calibration(State(app): St, Query(q): Query<Q>) -> R<Value> {
    Ok(Json(json!(app.deps.store.calibration(q.project).await?)))
}

async fn list_routes(State(app): St) -> R<Value> {
    Ok(Json(json!(app.deps.store.list_model_routes().await?)))
}

#[derive(Deserialize)]
struct RouteIn {
    role: String,
    task_kind: String,
    model: String,
    #[serde(default)]
    reason: String,
}

async fn set_route(State(app): St, h: HeaderMap, Json(r): Json<RouteIn>) -> R<Value> {
    if app.deps.roles.get(&r.role).is_none() {
        return Err(ApiError(anyhow!("unknown role {}", r.role)));
    }
    app.deps
        .store
        .set_model_route(&r.role, &r.task_kind, &r.model, &r.reason, &actor(&h))
        .await?;
    Ok(Json(json!({"ok": true})))
}

async fn list_books(State(app): St, h: HeaderMap) -> R<Value> {
    if clearance(&app, &h, None).await < Classification::Confidential {
        return Err(forbid("the book"));
    }
    Ok(Json(json!(app.deps.store.list_books().await?)))
}

#[derive(Deserialize)]
struct BookIn {
    name: String,
    nav: f64,
    #[serde(default)]
    settings: Value,
}

async fn upsert_book(State(app): St, h: HeaderMap, Json(b): Json<BookIn>) -> R<Value> {
    app.deps
        .store
        .upsert_book(&b.name, b.nav, &b.settings, &actor(&h))
        .await?;
    Ok(Json(json!({"ok": true})))
}

async fn load_positions(
    State(app): St,
    h: HeaderMap,
    Path(name): Path<String>,
    Json(p): Json<Vec<PositionIn>>,
) -> R<Value> {
    let n = app
        .deps
        .store
        .replace_positions(&name, &p, &actor(&h))
        .await?;
    Ok(Json(json!({"positions": n})))
}

async fn book_risk(State(app): St, h: HeaderMap, Path(name): Path<String>) -> R<Value> {
    if clearance(&app, &h, None).await < Classification::Confidential {
        return Err(forbid("the book"));
    }
    let (book, settings, positions) = app.deps.store.get_book(&name).await?;
    let scenarios = app.deps.store.scenarios().await?;
    let r = risk::report(&positions, book.nav, &settings, &scenarios);
    Ok(Json(
        json!({"book": book, "report": r, "positions": positions, "text": cadre_gateway::tools::decision::render_report(&name, &r)}),
    ))
}

async fn list_scenarios(State(app): St) -> R<Value> {
    Ok(Json(json!(app.deps.store.scenarios().await?)))
}

#[derive(Deserialize)]
struct ScenarioIn {
    name: String,
    #[serde(default)]
    description: String,
    shocks: Shocks,
}

async fn save_scenario(State(app): St, h: HeaderMap, Json(s): Json<ScenarioIn>) -> R<Value> {
    app.deps
        .store
        .upsert_scenario(&s.name, &s.description, &s.shocks, &actor(&h))
        .await?;
    Ok(Json(json!({"ok": true})))
}

// ----- institutional -------------------------------------------------------

async fn list_operators(State(app): St) -> R<Value> {
    Ok(Json(json!(app.deps.store.list_operators().await?)))
}

#[derive(Deserialize)]
struct OperatorIn {
    name: String,
    role: String,
    #[serde(default)]
    clearance: Option<Classification>,
}

/// Create an operator. The token is returned once and never stored.
async fn create_operator(State(app): St, h: HeaderMap, Json(o): Json<OperatorIn>) -> R<Value> {
    let (op, token) = app
        .deps
        .store
        .create_operator(
            &o.name,
            &o.role,
            o.clearance.unwrap_or(Classification::Confidential),
            &actor(&h),
        )
        .await?;
    Ok(Json(json!({"operator": op, "token": token})))
}

async fn set_operator_active(
    State(app): St,
    h: HeaderMap,
    Path(name): Path<String>,
    Json(e): Json<EnabledIn>,
) -> R<Value> {
    app.deps
        .store
        .set_operator_active(&name, e.enabled, &actor(&h))
        .await?;
    Ok(Json(json!({"ok": true})))
}

async fn list_crossings(State(app): St, Query(q): Query<Q>) -> R<Value> {
    Ok(Json(json!(
        app.deps.store.list_wall_crossings(q.project).await?
    )))
}

#[derive(Deserialize)]
struct CrossIn {
    operator: String,
    project_id: Uuid,
    reason: String,
}

async fn cross_wall(State(app): St, h: HeaderMap, Json(c): Json<CrossIn>) -> R<Value> {
    Ok(Json(
        json!({"id": app.deps.store.wall_cross(&c.operator, c.project_id, &c.reason, &actor(&h)).await?}),
    ))
}

async fn end_crossing(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    app.deps.store.end_wall_crossing(id, &actor(&h)).await?;
    Ok(Json(json!({"ok": true})))
}

async fn verify_audit(State(app): St) -> R<Value> {
    Ok(Json(json!(app.deps.store.verify_audit_chain().await?)))
}
