//! Control Room API for live data and harness engineering: pollers,
//! ensembles, red-team runs, message batches, backtests and the failure
//! taxonomy.

use std::sync::Arc;

use anyhow::anyhow;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use cadre_core::{usd_to_micros, Classification};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::server::{user, App, St, R};

pub(crate) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/pollers", get(pollers))
        .route(
            "/api/projects/{id}/ensembles",
            get(list_ensembles).post(create_ensemble),
        )
        .route("/api/ensembles/{id}", get(get_ensemble))
        .route(
            "/api/projects/{id}/red-team",
            get(red_team_runs).post(open_red_team),
        )
        .route("/api/batches", get(list_batches))
        .route("/api/batches/{id}", get(get_batch))
        .route("/api/projects/{id}/sweeps", post(create_sweep))
        .route("/api/backtests", post(run_backtest))
        .route("/api/backtests/{id}", get(get_backtest))
        .route("/api/projects/{id}/taxonomy", get(taxonomy))
}

fn actor(h: &HeaderMap) -> String {
    format!("human:{}", user(h))
}

async fn pollers(State(app): St) -> R<Value> {
    Ok(Json(json!(app.deps.store.poller_states().await?)))
}

#[derive(Deserialize)]
struct EnsembleIn {
    title: String,
    goal: String,
    #[serde(default)]
    acceptance: String,
    #[serde(default = "three")]
    n: usize,
    #[serde(default)]
    models: Vec<String>,
    #[serde(default)]
    variants: Vec<String>,
    #[serde(default)]
    budget_usd_per_member: Option<f64>,
    #[serde(default)]
    classification: Option<Classification>,
    #[serde(default)]
    tolerance: Option<f64>,
}
fn three() -> usize {
    3
}

async fn create_ensemble(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(e): Json<EnsembleIn>,
) -> R<Value> {
    let (eid, members, judge) = app
        .deps
        .store
        .create_ensemble(
            id,
            &e.title,
            &e.goal,
            &e.acceptance,
            e.n,
            &e.models,
            &e.variants,
            usd_to_micros(e.budget_usd_per_member.unwrap_or(2.0)),
            e.classification.unwrap_or(Classification::Internal),
            e.tolerance.unwrap_or(0.02),
            &actor(&h),
        )
        .await?;
    Ok(Json(json!({"id": eid, "members": members, "judge": judge})))
}

async fn list_ensembles(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(app.deps.store.list_ensembles(id).await?)))
}

async fn get_ensemble(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    let (report, ctx) =
        cadre_gateway::tools::live::ensemble_comparison(&app.deps.store, id).await?;
    Ok(Json(json!({"report": report, "context": ctx})))
}

async fn red_team_runs(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(app.deps.store.red_team_runs(id).await?)))
}

#[derive(Deserialize)]
struct RedTeamIn {
    target_kind: String,
    target_id: Uuid,
    #[serde(default)]
    context: String,
}

async fn open_red_team(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(r): Json<RedTeamIn>,
) -> R<Value> {
    if !["thesis", "proposal", "task"].contains(&r.target_kind.as_str()) {
        return Err(anyhow!("target_kind must be thesis, proposal or task").into());
    }
    let ctx = if r.context.is_empty() {
        format!("{} {}", r.target_kind, r.target_id)
    } else {
        r.context
    };
    let task = app
        .deps
        .store
        .create_red_team(
            id,
            &r.target_kind,
            r.target_id,
            &ctx,
            Classification::Confidential,
            &actor(&h),
        )
        .await?;
    Ok(Json(json!({"task": task})))
}

async fn list_batches(State(app): St) -> R<Value> {
    Ok(Json(json!(app.deps.store.list_batch_jobs(100).await?)))
}

async fn get_batch(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    let job = app.deps.store.batch_job(id).await?;
    let reqs = app.deps.store.batch_requests(id).await?;
    Ok(Json(
        json!({"job": job, "requests": reqs.iter().map(|r| json!({"custom_id": r.custom_id, "status": r.status, "source_id": r.source_id, "output": r.output_text})).collect::<Vec<_>>()}),
    ))
}

#[derive(Deserialize)]
struct SweepIn {
    name: String,
    #[serde(default = "haiku")]
    model: String,
    source_ids: Vec<Uuid>,
    metrics: Vec<String>,
    #[serde(default = "instr")]
    instructions: String,
}
fn haiku() -> String {
    "claude-haiku-5-5".into()
}
fn instr() -> String {
    "Extract the requested figures from the document.".into()
}

async fn create_sweep(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(s): Json<SweepIn>,
) -> R<Value> {
    let job = cadre_agent::batches::create_sweep(
        &app.deps.store,
        id,
        &s.name,
        &s.model,
        &s.source_ids,
        &s.metrics,
        &s.instructions,
        &actor(&h),
    )
    .await?;
    Ok(Json(json!({"job": job, "requests": s.source_ids.len()})))
}

#[derive(Deserialize)]
struct BacktestIn {
    #[serde(flatten)]
    config: cadre_agent::backtest::Config,
    /// Enqueue fenced agent tasks in this project instead of running baselines.
    #[serde(default)]
    agents_project: Option<Uuid>,
    #[serde(default)]
    budget_usd_per_task: Option<f64>,
}

async fn run_backtest(State(app): St, h: HeaderMap, Json(b): Json<BacktestIn>) -> R<Value> {
    match b.agents_project {
        Some(p) => {
            let (id, tasks) = cadre_agent::backtest::enqueue_agents(
                &app.deps.store,
                p,
                &b.config,
                usd_to_micros(b.budget_usd_per_task.unwrap_or(1.0)),
                &actor(&h),
            )
            .await?;
            Ok(Json(json!({"id": id, "tasks": tasks})))
        }
        None => {
            let (id, report) =
                cadre_agent::backtest::run(&app.deps.store, &b.config, &actor(&h)).await?;
            Ok(Json(json!({"id": id, "summaries": report["summaries"]})))
        }
    }
}

async fn get_backtest(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    let run = app.deps.store.get_backtest(id).await?;
    if run["config"]["agent_tasks"].is_array() {
        let report = cadre_agent::backtest::score_agents(&app.deps.store, id).await?;
        return Ok(Json(json!({"run": run, "report": report})));
    }
    Ok(Json(run))
}

async fn taxonomy(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(app.deps.store.failure_taxonomy(id).await?))
}
