//! Control Room API for deliverables and book operations: verified workbooks,
//! artifacts, IC memo export, what-if sizing, factor risk, margin profiles,
//! reconciliation, pull-request settings, and Slack's interactive callback.

use std::sync::Arc;

use anyhow::anyhow;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use cadre_core::margin::{what_if, Change};
use cadre_core::sheet::WorkbookSpec;
use cadre_store::PrSettings;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::server::{clearance, user, ApiError, App, St, R};

pub(crate) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/projects/{id}/workbooks", post(build_workbook))
        .route("/api/projects/{id}/artifacts", get(list_artifacts))
        .route("/api/artifacts/{id}", get(download_artifact))
        .route("/api/theses/{id}/export", get(export_memo))
        .route("/api/books/{name}/whatif", post(whatif))
        .route("/api/books/{name}/factor-risk", get(factor_risk))
        .route("/api/books/{name}/margin", get(margin))
        .route("/api/books/{name}/recon", get(list_recon).post(run_recon))
        .route(
            "/api/projects/{id}/pr-settings",
            get(get_pr_settings).post(set_pr_settings),
        )
        .route("/api/projects/{id}/prs", get(list_prs))
        .route("/slack/interactions", post(slack_interactions))
        .route("/api/pods", get(list_pods).post(save_pod))
        .route("/api/projects/{id}/pod", post(assign_pod))
        .route("/api/audit/exports", get(worm_exports))
}

fn actor(h: &HeaderMap) -> String {
    format!("human:{}", user(h))
}

fn forbid(what: &str) -> ApiError {
    ApiError(anyhow!("forbidden: {what} is above your clearance"))
}

async fn build_workbook(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(spec): Json<WorkbookSpec>,
) -> R<Value> {
    let max = clearance(&app, &h, Some(id)).await;
    let (v, bytes, label) =
        cadre_gateway::tools::deliverables::verify_and_write(&app.deps.store, id, max, &spec)
            .await?;
    let Some(bytes) = bytes else {
        return Ok(Json(json!({"ok": false, "problems": v.problems})));
    };
    let aid = app
        .deps
        .store
        .save_artifact(
            id,
            None,
            "workbook",
            &format!("{}.xlsx", spec.name),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &bytes,
            &json!({"outputs": v.outputs, "claims": v.claims_bound}),
            label,
            &actor(&h),
        )
        .await?;
    Ok(Json(
        json!({"ok": true, "artifact": aid, "outputs": v.outputs, "assumptions": v.assumptions, "claims": v.claims_bound}),
    ))
}

async fn list_artifacts(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    let max = clearance(&app, &h, Some(id)).await;
    let list: Vec<_> = app
        .deps
        .store
        .list_artifacts(id)
        .await?
        .into_iter()
        .filter(|a| a.classification <= max)
        .collect();
    Ok(Json(json!(list)))
}

fn file(bytes: Vec<u8>, content_type: &str, name: &str) -> Response {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || " ._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{safe}\""),
            ),
        ],
        bytes,
    )
        .into_response()
}

async fn download_artifact(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let (meta, bytes) = app.deps.store.get_artifact(id).await?;
    if meta.classification > clearance(&app, &h, Some(meta.project_id)).await {
        return Err(forbid("this artifact"));
    }
    Ok(file(bytes, &meta.content_type, &meta.name))
}

#[derive(Deserialize)]
struct ExportQ {
    #[serde(default)]
    format: Option<String>,
}

async fn export_memo(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<ExportQ>,
) -> Result<Response, ApiError> {
    let t = app.deps.store.get_thesis(id).await?;
    let max = clearance(&app, &h, Some(t.project_id)).await;
    let m = cadre_gateway::memo::build(&app.deps.store, id, max).await?;
    let (bytes, ct, ext) =
        cadre_gateway::memo::render(&m, q.format.as_deref().unwrap_or("html")).await?;
    if ext == "html" {
        return Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, ct.to_string())],
            bytes,
        )
            .into_response());
    }
    Ok(file(bytes, ct, &format!("IC memo - {}.{ext}", m.title)))
}

#[derive(Deserialize)]
struct WhatIfIn {
    changes: Vec<Change>,
}

async fn whatif(State(app): St, Path(name): Path<String>, Json(w): Json<WhatIfIn>) -> R<Value> {
    let (book, settings, positions) = app.deps.store.get_book(&name).await?;
    let scenarios = app.deps.store.scenarios().await?;
    let r = what_if(&positions, book.nav, &settings, &scenarios, &w.changes);
    // Flags the platform checks on every proposal: 13D/13G threshold.
    let mut flags = vec![];
    for c in &w.changes {
        if let Some(e) = app.deps.store.resolve_entity(&c.instrument).await? {
            if let Some(shares) = app.deps.store.shares_outstanding(e.id).await? {
                let held: f64 = r
                    .after
                    .exposures
                    .top
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(&c.instrument))
                    .map(|_| {
                        cadre_core::margin::apply(&positions, &w.changes)
                            .iter()
                            .filter(|p| p.instrument.eq_ignore_ascii_case(&c.instrument))
                            .map(|p| p.quantity)
                            .sum()
                    })
                    .unwrap_or(0.0);
                let own = held / shares;
                if own.abs() >= 0.05 {
                    flags.push(format!(
                        "{}: {:.1}% of shares outstanding crosses the 13D/13G threshold",
                        c.instrument,
                        own * 100.0
                    ));
                } else if own.abs() >= 0.04 {
                    flags.push(format!(
                        "{}: {:.1}% of shares outstanding, within 1 point of 5%",
                        c.instrument,
                        own * 100.0
                    ));
                }
            }
        }
    }
    Ok(Json(json!({"what_if": r, "flags": flags})))
}

#[derive(Deserialize)]
struct FactorQ {
    #[serde(default)]
    metric: Option<String>,
    #[serde(default)]
    lookback: Option<i64>,
}

async fn factor_risk(
    State(app): St,
    Path(name): Path<String>,
    Query(q): Query<FactorQ>,
) -> R<Value> {
    let crowded = cadre_agent::riskpack::crowded_from_env();
    let r = cadre_agent::riskpack::factor_report(
        &app.deps.store,
        &name,
        q.metric.as_deref().unwrap_or("close_price"),
        q.lookback.unwrap_or(260),
        &crowded,
    )
    .await?;
    Ok(Json(json!(r)))
}

async fn margin(State(app): St, Path(name): Path<String>) -> R<Value> {
    Ok(Json(json!(
        cadre_agent::riskpack::margin_profiles(&app.deps.store, &name).await?
    )))
}

#[derive(Deserialize)]
struct ReconIn {
    csv: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    account: Option<String>,
}

async fn run_recon(
    State(app): St,
    h: HeaderMap,
    Path(name): Path<String>,
    Json(r): Json<ReconIn>,
) -> R<Value> {
    let source = r
        .source
        .unwrap_or_else(|| format!("api-{}", chrono::Utc::now().format("%Y%m%d-%H%M%S")));
    let (id, breaks) = cadre_agent::recon::reconcile_book(
        &app.deps.store,
        &name,
        &r.csv,
        &source,
        r.account.as_deref(),
        &actor(&h),
    )
    .await?;
    Ok(Json(json!({"id": id, "breaks": breaks})))
}

async fn list_recon(State(app): St, Path(name): Path<String>) -> R<Value> {
    Ok(Json(json!(app.deps.store.list_recons(&name, 20).await?)))
}

async fn get_pr_settings(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(app.deps.store.pr_settings(id).await?)))
}

#[derive(Deserialize)]
struct PrIn {
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    remote: Option<String>,
    #[serde(default)]
    auto_merge: bool,
}

async fn set_pr_settings(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(p): Json<PrIn>,
) -> R<Value> {
    if let Some(pv) = &p.provider {
        if pv != "github" && pv != "gitlab" {
            return Err(anyhow!("provider must be github or gitlab").into());
        }
    }
    let s = PrSettings {
        provider: p.provider,
        repo: p.repo,
        remote: p.remote,
        auto_merge: p.auto_merge,
    };
    app.deps.store.set_pr_settings(id, &s, &actor(&h)).await?;
    Ok(Json(json!(s)))
}

async fn list_prs(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(app.deps.store.list_prs(id).await?)))
}

/// Slack interactivity callback for approval cards. Verifies Slack's request
/// signature (`CADRE_SLACK_SIGNING_SECRET`), maps the Slack user to an operator
/// (`CADRE_SLACK_USERS` = {"U0123": "alice"}), requires a pm or admin role when
/// operators are configured, and records the decision as that person.
async fn slack_interactions(State(app): St, h: HeaderMap, body: Bytes) -> Response {
    let reply =
        |text: String| Json(json!({"replace_original": true, "text": text})).into_response();
    let Ok(secret) = std::env::var("CADRE_SLACK_SIGNING_SECRET") else {
        return (
            StatusCode::NOT_FOUND,
            "slack interactions are not configured",
        )
            .into_response();
    };
    let ts = h
        .get("x-slack-request-timestamp")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let sig = h
        .get("x-slack-signature")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !cadre_agent::delivery::verify_slack_signature(
        &secret,
        ts,
        &body,
        sig,
        chrono::Utc::now().timestamp(),
    ) {
        return (StatusCode::UNAUTHORIZED, "bad signature").into_response();
    }
    let form: std::collections::HashMap<String, String> =
        url::form_urlencoded::parse(&body).into_owned().collect();
    let Some(payload) = form
        .get("payload")
        .and_then(|p| serde_json::from_str::<Value>(p).ok())
    else {
        return (StatusCode::BAD_REQUEST, "no payload").into_response();
    };
    let slack_user = payload["user"]["id"].as_str().unwrap_or("");
    let users: std::collections::HashMap<String, String> = std::env::var("CADRE_SLACK_USERS")
        .ok()
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default();
    let Some(name) = users.get(slack_user).cloned() else {
        return reply(format!("Slack user {slack_user} is not mapped to a cadre operator; decide in the Control Room."));
    };
    if app.deps.store.operators_exist().await.unwrap_or(false) {
        let ops = app.deps.store.list_operators().await.unwrap_or_default();
        match ops.iter().find(|o| o.name == name && o.active) {
            Some(o) if o.role == "pm" || o.role == "admin" => {}
            _ => return reply(format!("{name} may not decide approvals.")),
        }
    }
    let Some(action) = payload["actions"].as_array().and_then(|a| a.first()) else {
        return reply("No action.".into());
    };
    let approve = action["action_id"] == "cadre_approve";
    let Some(id) = action["value"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
    else {
        return reply("No approval id.".into());
    };
    match cadre_agent::approvals::decide(&app.deps, id, approve, &format!("{name} (slack)")).await {
        Ok(_) => reply(format!(
            "{} by {name}.",
            if approve { "Approved" } else { "Rejected" }
        )),
        Err(e) => reply(format!("Could not record the decision: {e}")),
    }
}

async fn list_pods(State(app): St) -> R<Value> {
    Ok(Json(
        json!({"current": app.deps.store.current_pod().await?, "pods": app.deps.store.list_pods().await?}),
    ))
}

#[derive(Deserialize)]
struct PodIn {
    name: String,
    #[serde(default = "twenty")]
    max_agents: i32,
    #[serde(default)]
    description: String,
}
fn twenty() -> i32 {
    20
}

async fn save_pod(State(app): St, h: HeaderMap, Json(p): Json<PodIn>) -> R<Value> {
    if h.get("x-cadre-role").and_then(|v| v.to_str().ok()) != Some("admin") {
        return Err(anyhow!("forbidden: only an admin manages pods").into());
    }
    app.deps
        .store
        .create_pod(&p.name, p.max_agents, &p.description, &actor(&h))
        .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct AssignIn {
    #[serde(default)]
    pod: Option<String>,
}

async fn assign_pod(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(a): Json<AssignIn>,
) -> R<Value> {
    if h.get("x-cadre-role").and_then(|v| v.to_str().ok()) != Some("admin") {
        return Err(anyhow!("forbidden: only an admin moves projects between pods").into());
    }
    app.deps
        .store
        .set_project_pod(id, a.pod.as_deref(), &actor(&h))
        .await?;
    Ok(Json(json!({"ok": true})))
}

async fn worm_exports(State(app): St) -> R<Value> {
    Ok(Json(json!(app.deps.store.list_worm_exports(50).await?)))
}
