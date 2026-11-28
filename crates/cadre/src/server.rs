//! `cadre serve`: the orchestrator plus the control room (JSON API and web UI).
//!
//! Binds to localhost by default. Set `CADRE_API_TOKEN` to require
//! `Authorization: Bearer <token>` on every API call (SSO arrives in Phase 3).
//! The acting person is taken from the `x-cadre-user` header.

use std::sync::Arc;

use anyhow::Result;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use cadre_agent::{Deps, Orchestrator};
use cadre_core::{
    usd_to_micros, Classification, NewProject, NewTask, ProjectStatus, TaskKind, TaskState,
};
use cadre_store::EventFilter;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::config::{self, Overrides};

const UI: &str = include_str!("ui.html");

struct App {
    deps: Arc<Deps>,
    orch: Arc<Orchestrator>,
}

type St = State<Arc<App>>;

struct ApiError(anyhow::Error);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let msg = self.0.to_string();
        let status = if msg.contains("not found") {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::BAD_REQUEST
        };
        (status, Json(json!({"error": msg}))).into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError(e.into())
    }
}

type R<T> = Result<Json<T>, ApiError>;

fn user(h: &HeaderMap) -> String {
    h.get("x-cadre-user")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
        .unwrap_or("operator")
        .to_string()
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn check_token(headers: &HeaderMap) -> (bool, bool) {
    let Some(token) = std::env::var("CADRE_API_TOKEN")
        .ok()
        .filter(|t| !t.is_empty())
    else {
        return (false, true);
    };
    let expected = format!("Bearer {token}");
    let ok = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(|v| ct_eq(v.as_bytes(), expected.as_bytes()))
        .unwrap_or(false);
    (true, ok)
}

async fn auth(req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if path.starts_with("/api/") && path != "/api/auth" {
        let (required, ok) = check_token(req.headers());
        if required && !ok {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "missing or wrong API token"})),
            )
                .into_response();
        }
    }
    next.run(req).await
}

async fn auth_status(h: HeaderMap) -> R<Value> {
    let (auth_required, authenticated) = check_token(&h);
    Ok(Json(json!({
        "auth_required": auth_required,
        "authenticated": authenticated,
    })))
}

pub async fn serve(bind: &str) -> Result<()> {
    let deps = config::build(&Overrides::default()).await?;
    let orch = Orchestrator::new(deps.clone());
    let (tx, rx) = tokio::sync::watch::channel(false);
    let runner = tokio::spawn(orch.clone().run(rx));
    let app = Arc::new(App {
        deps: deps.clone(),
        orch,
    });

    let router = Router::new()
        .route("/", get(|| async { Html(UI) }))
        .route("/api/auth", get(auth_status))
        .route("/api/status", get(status))
        .route("/api/overview", get(overview))
        .route("/api/projects", get(list_projects).post(create_project))
        .route("/api/projects/{id}", get(get_project))
        .route("/api/projects/{id}/status", post(set_status))
        .route("/api/projects/{id}/spec", post(update_spec))
        .route("/api/projects/{id}/restricted", post(update_restricted))
        .route("/api/projects/{id}/limits", post(update_limits))
        .route(
            "/api/projects/{id}/tasks",
            get(list_tasks).post(create_task),
        )
        .route("/api/projects/{id}/metrics", get(metrics))
        .route("/api/projects/{id}/series", get(series))
        .route("/api/projects/{id}/events", get(events))
        .route("/api/projects/{id}/agents", get(agents))
        .route("/api/projects/{id}/memory", get(memory))
        .route("/api/projects/{id}/outbox", get(outbox))
        .route("/api/projects/{id}/spawns", get(spawns))
        .route(
            "/api/projects/{id}/messages",
            get(messages).post(post_message),
        )
        .route("/api/tasks/{id}", get(get_task))
        .route("/api/tasks/{id}/decide", post(decide_task))
        .route("/api/tasks/{id}/resolve", post(resolve_task))
        .route("/api/tasks/{id}/cancel", post(cancel_task))
        .route("/api/approvals", get(list_approvals))
        .route("/api/approvals/{id}", post(decide_approval))
        .route("/api/samples", get(list_samples))
        .route("/api/samples/{task}", post(decide_sample))
        .route("/api/agents/{id}/stop", post(stop_agent))
        .route("/api/agents/{id}/steps", get(agent_steps))
        .layer(middleware::from_fn(auth))
        .with_state(app);

    let listener = tokio::net::TcpListener::bind(bind).await?;
    println!(
        "cadre control room on http://{bind}   model: {}   sandbox: {}",
        deps.models.provider_names().join(","),
        deps.sandboxes.name()
    );
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            let _ = tx.send(true);
        })
        .await?;
    let _ = runner.await;
    Ok(())
}

async fn status(State(app): St) -> R<Value> {
    Ok(Json(json!({
        "running_agents": app.orch.running_count().await,
        "models": app.deps.models.provider_names(),
        "sandbox": app.deps.sandboxes.name(),
        "roles": app.deps.roles.dispatch_order,
        "version": env!("CARGO_PKG_VERSION"),
        "max_clearance": app.deps.roles.roles.values().map(|r| r.clearance).max(),
    })))
}

/// Every project with its metrics, for the portfolio view.
async fn overview(State(app): St) -> R<Value> {
    let store = &app.deps.store;
    let mut out = vec![];
    for p in store.list_projects().await? {
        let m = store.project_metrics(p.id).await?;
        let running = store
            .list_agents(Some(p.id), Some("running"), 0)
            .await?
            .len();
        out.push(json!({"project": p, "metrics": m, "running_agents": running}));
    }
    Ok(Json(json!(out)))
}

async fn series(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(app.deps.store.project_series(id).await?)))
}

async fn list_projects(State(app): St) -> R<Value> {
    Ok(Json(json!(app.deps.store.list_projects().await?)))
}

async fn get_project(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(app.deps.store.get_project(id).await?)))
}

#[derive(Deserialize)]
struct ProjectIn {
    name: String,
    #[serde(default)]
    goal: String,
    #[serde(default)]
    spec: String,
    #[serde(default = "twenty")]
    budget_usd: f64,
    #[serde(default = "five")]
    max_agents: i32,
    #[serde(default)]
    repo_path: Option<String>,
    #[serde(default)]
    test_command: Option<String>,
    #[serde(default)]
    restricted_names: Vec<String>,
}
fn twenty() -> f64 {
    20.0
}
fn five() -> i32 {
    5
}

async fn create_project(State(app): St, h: HeaderMap, Json(p): Json<ProjectIn>) -> R<Value> {
    let mut np = NewProject::new(p.name, p.goal);
    np.spec = p.spec;
    np.budget_micros = usd_to_micros(p.budget_usd);
    np.max_agents = p.max_agents;
    np.max_agents_cap = p.max_agents.max(20);
    np.repo_path = p.repo_path.filter(|s| !s.is_empty());
    np.test_command = p.test_command.filter(|s| !s.is_empty());
    np.restricted_names = p.restricted_names;
    Ok(Json(json!(
        app.deps
            .store
            .create_project(&np, &format!("human:{}", user(&h)))
            .await?
    )))
}

#[derive(Deserialize)]
struct StatusIn {
    status: String,
}

async fn set_status(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(s): Json<StatusIn>,
) -> R<Value> {
    let status = ProjectStatus::parse(&s.status)
        .ok_or_else(|| anyhow::anyhow!("unknown status {}", s.status))?;
    app.deps
        .store
        .set_project_status(id, status, &format!("human:{}", user(&h)))
        .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct SpecIn {
    spec: String,
}

async fn update_spec(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(s): Json<SpecIn>,
) -> R<Value> {
    let version = app
        .deps
        .store
        .update_spec(id, &s.spec, &format!("human:{}", user(&h)))
        .await?;
    Ok(Json(json!({"version": version})))
}

#[derive(Deserialize)]
struct RestrictedIn {
    restricted_names: Vec<String>,
}

async fn update_restricted(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(r): Json<RestrictedIn>,
) -> R<Value> {
    let names = app
        .deps
        .store
        .update_restricted_names(id, &r.restricted_names, &format!("human:{}", user(&h)))
        .await?;
    Ok(Json(json!({"restricted_names": names})))
}

#[derive(Deserialize)]
struct LimitsIn {
    budget_usd: f64,
    max_agents: i32,
}

async fn update_limits(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(l): Json<LimitsIn>,
) -> R<Value> {
    let project = app
        .deps
        .store
        .update_limits(
            id,
            usd_to_micros(l.budget_usd),
            l.max_agents,
            &format!("human:{}", user(&h)),
        )
        .await?;
    Ok(Json(json!(project)))
}

async fn outbox(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(app.deps.store.list_outbox(id, 100).await?)))
}

async fn spawns(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(
        app.deps.store.list_spawn_requests(id, 100).await?
    )))
}

async fn list_tasks(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(
        app.deps
            .store
            .list_tasks(id, None, Classification::Restricted, 0)
            .await?
    )))
}

#[derive(Deserialize)]
struct TaskIn {
    title: String,
    goal: String,
    #[serde(default)]
    acceptance: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    priority: i32,
    #[serde(default)]
    budget_usd: Option<f64>,
    #[serde(default)]
    high_stakes: bool,
    #[serde(default)]
    classification: Option<String>,
    #[serde(default)]
    parent_id: Option<Uuid>,
    #[serde(default)]
    depends_on: Vec<Uuid>,
}

async fn create_task(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(t): Json<TaskIn>,
) -> R<Value> {
    let kind = match t.kind.as_deref() {
        Some(k) if !k.is_empty() => {
            TaskKind::parse(k).ok_or_else(|| anyhow::anyhow!("unknown kind {k}"))?
        }
        _ => TaskKind::Document,
    };
    let classification = match t.classification.as_deref() {
        Some(c) if !c.is_empty() => {
            Classification::parse(c).ok_or_else(|| anyhow::anyhow!("unknown classification {c}"))?
        }
        _ => Classification::Internal,
    };
    let task = app
        .deps
        .store
        .create_task(&NewTask {
            project_id: id,
            parent_id: t.parent_id,
            title: t.title,
            goal: t.goal,
            acceptance: t.acceptance,
            kind,
            priority: t.priority,
            classification,
            high_stakes: t.high_stakes,
            budget_micros: usd_to_micros(t.budget_usd.unwrap_or(2.0)),
            depends_on: t.depends_on,
            created_by: format!("human:{}", user(&h)),
        })
        .await?;
    Ok(Json(json!(task)))
}

async fn metrics(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(app.deps.store.project_metrics(id).await?)))
}

#[derive(Deserialize)]
struct EventsQ {
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    task: Option<Uuid>,
    #[serde(default)]
    after: Option<i64>,
}

async fn events(State(app): St, Path(id): Path<Uuid>, Query(q): Query<EventsQ>) -> R<Value> {
    let f = EventFilter {
        project_id: Some(id),
        task_id: q.task,
        kind: q.kind,
        after_id: q.after,
        limit: q.limit.unwrap_or(100),
        ..Default::default()
    };
    Ok(Json(json!(app.deps.store.events(&f).await?)))
}

async fn agents(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(
        app.deps.store.list_agents(Some(id), None, 100).await?
    )))
}

async fn memory(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(
        app.deps
            .store
            .list_memory(id, Classification::Restricted, 100)
            .await?
    )))
}

async fn messages(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(
        app.deps
            .store
            .list_messages(id, None, Classification::Restricted, 100)
            .await?
    )))
}

#[derive(Deserialize)]
struct MessageIn {
    channel: String,
    body: String,
    #[serde(default)]
    task_id: Option<Uuid>,
}

async fn post_message(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(m): Json<MessageIn>,
) -> R<Value> {
    let mid = app
        .deps
        .store
        .post_message(
            id,
            &m.channel,
            &format!("human:{}", user(&h)),
            None,
            m.task_id,
            &m.body,
            Classification::Internal,
            false,
        )
        .await?;
    Ok(Json(json!({"id": mid})))
}

async fn get_task(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    let store = &app.deps.store;
    let task = store.get_task(id).await?;
    let children = store.children(id).await?;
    let deps = store.dependencies(id).await?;
    let events = store
        .events(&EventFilter {
            task_id: Some(id),
            limit: 200,
            ..Default::default()
        })
        .await?;
    Ok(Json(
        json!({"task": task, "children": children, "dependencies": deps, "events": events}),
    ))
}

#[derive(Deserialize)]
struct DecideIn {
    approve: bool,
    #[serde(default)]
    notes: String,
}

async fn decide_task(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(d): Json<DecideIn>,
) -> R<Value> {
    let store = &app.deps.store;
    let task = store.get_task(id).await?;
    let project = store.get_project(task.project_id).await?;
    let next: TaskState = store
        .human_decide(
            id,
            d.approve,
            &user(&h),
            &d.notes,
            project.repo_path.is_some(),
        )
        .await?;
    Ok(Json(json!({"state": next})))
}

#[derive(Deserialize)]
struct ResolveIn {
    retry: bool,
    #[serde(default)]
    note: String,
}

async fn resolve_task(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(r): Json<ResolveIn>,
) -> R<Value> {
    let next = app
        .deps
        .store
        .resolve_escalation(id, None, r.retry, &r.note, &format!("human:{}", user(&h)))
        .await?;
    Ok(Json(json!({"state": next})))
}

async fn cancel_task(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    app.deps
        .store
        .cancel_task(id, &format!("human:{}", user(&h)))
        .await?;
    Ok(Json(json!({"ok": true})))
}

async fn list_approvals(State(app): St) -> R<Value> {
    Ok(Json(json!(app.deps.store.pending_approvals(None).await?)))
}

#[derive(Deserialize)]
struct ApproveIn {
    approve: bool,
}

async fn decide_approval(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(a): Json<ApproveIn>,
) -> R<Value> {
    let result = cadre_agent::approvals::decide(&app.deps, id, a.approve, &user(&h)).await?;
    Ok(Json(json!({"result": result})))
}

async fn list_samples(State(app): St) -> R<Value> {
    Ok(Json(json!(app.deps.store.pending_samples(None).await?)))
}

#[derive(Deserialize)]
struct SampleIn {
    agree: bool,
    #[serde(default)]
    notes: String,
}

async fn decide_sample(
    State(app): St,
    h: HeaderMap,
    Path(task): Path<Uuid>,
    Json(s): Json<SampleIn>,
) -> R<Value> {
    app.deps
        .store
        .decide_sample(task, s.agree, &user(&h), &s.notes)
        .await?;
    Ok(Json(json!({"ok": true})))
}

async fn stop_agent(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    app.deps.store.request_agent_stop(id).await?;
    Ok(Json(json!({"ok": true})))
}

async fn agent_steps(State(app): St, Path(id): Path<Uuid>) -> R<Value> {
    Ok(Json(json!(app.deps.store.load_steps(id).await?)))
}

#[cfg(test)]
mod tests {
    use super::ct_eq;

    #[test]
    fn constant_time_compare() {
        assert!(ct_eq(b"Bearer secret-token", b"Bearer secret-token"));
        assert!(!ct_eq(b"Bearer secret-token", b"Bearer secret-tokeN"));
        assert!(!ct_eq(b"Bearer short", b"Bearer longer-token"));
        assert!(ct_eq(b"", b""));
    }
}
