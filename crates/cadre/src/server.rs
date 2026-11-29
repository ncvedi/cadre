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

pub(crate) struct App {
    pub(crate) deps: Arc<Deps>,
    pub(crate) orch: Arc<Orchestrator>,
    pub(crate) sso: Arc<crate::sso::Sso>,
}

pub(crate) type St = State<Arc<App>>;

pub(crate) struct ApiError(pub(crate) anyhow::Error);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let msg = self.0.to_string();
        let status = if msg.contains("not found") {
            StatusCode::NOT_FOUND
        } else if msg.starts_with("forbidden") {
            StatusCode::FORBIDDEN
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

pub(crate) type R<T> = Result<Json<T>, ApiError>;

pub(crate) fn user(h: &HeaderMap) -> String {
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

/// What each operator role may change. Everyone signed in may read (subject
/// to clearance); writes are checked here, in one place.
pub(crate) fn allowed(role: &str, method: &axum::http::Method, path: &str) -> bool {
    if path.starts_with("/api/operators") && method != axum::http::Method::GET {
        return role == "admin";
    }
    if role == "admin" || method == axum::http::Method::GET {
        return true;
    }
    // A what-if simulation changes nothing.
    if path.ends_with("/whatif") && !role.is_empty() {
        return true;
    }
    let compliance_only = ["/restricted", "/wall-crossings", "/samples/"];
    let pm_and_compliance = ["/status"];
    let pm_only = [
        "/api/approvals/",
        "/decide",
        "/resolve",
        "/cancel",
        "/api/books",
        "/api/scenarios",
        "/api/routes",
        "/limits",
        "/stop",
    ];
    let has = |list: &[&str]| list.iter().any(|p| path.contains(p));
    match role {
        "compliance" => has(&compliance_only) || has(&pm_and_compliance),
        "pm" => !has(&compliance_only),
        "analyst" => !has(&compliance_only) && !has(&pm_and_compliance) && !has(&pm_only),
        _ => false,
    }
}

const IDENTITY_HEADERS: [&str; 4] = [
    "x-cadre-role",
    "x-cadre-clearance",
    "x-cadre-operator",
    "x-cadre-auth",
];

fn set_header(req: &mut Request, name: &'static str, value: &str) {
    if let Ok(v) = axum::http::HeaderValue::from_str(value) {
        req.headers_mut().insert(name, v);
    }
}

/// Authentication and authorization. With operators configured, every API
/// call needs a personal bearer token; the operator's name, role and clearance
/// replace anything the client claimed. Without operators, the legacy shared
/// `CADRE_API_TOKEN` (if set) gates access and callers act with full rights.
async fn auth(State(app): St, mut req: Request, next: Next) -> Response {
    for h in IDENTITY_HEADERS {
        req.headers_mut().remove(h);
    }
    let path = req.uri().path().to_string();
    let protected = (path.starts_with("/api/") && path != "/api/auth") || path == "/metrics";
    if !protected {
        return next.run(req).await;
    }
    let deny = |code: StatusCode, msg: &str| (code, Json(json!({"error": msg}))).into_response();
    // Short-lived session tokens issued after SSO sign-in.
    let bearer = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string);
    if let Some(tok) = bearer
        .as_deref()
        .filter(|t| t.matches('.').count() == 2 && app.sso.tokens_enabled())
    {
        let claims = match app.sso.verify(tok, "access") {
            Ok(c) => c,
            Err(_) => {
                return deny(
                    StatusCode::UNAUTHORIZED,
                    "the session has expired or is invalid; sign in again",
                )
            }
        };
        // An operator record of the same name, if any, supplies the id used for
        // wall crossings; a disabled one stays locked out.
        let op = app
            .deps
            .store
            .list_operators()
            .await
            .ok()
            .and_then(|ops| ops.into_iter().find(|o| o.name == claims.sub));
        if op.as_ref().is_some_and(|o| !o.active) {
            return deny(StatusCode::FORBIDDEN, "this account is disabled in cadre");
        }
        if !allowed(&claims.role, req.method(), &path) {
            return deny(
                StatusCode::FORBIDDEN,
                &format!("forbidden: the {} role may not do this", claims.role),
            );
        }
        set_header(&mut req, "x-cadre-user", &claims.sub);
        set_header(&mut req, "x-cadre-role", &claims.role);
        set_header(&mut req, "x-cadre-clearance", claims.clearance.as_str());
        if let Some(o) = op {
            set_header(&mut req, "x-cadre-operator", &o.id.to_string());
        }
        set_header(&mut req, "x-cadre-auth", "sso");
        return next.run(req).await;
    }
    match app.deps.store.operators_exist().await {
        Ok(true) => {
            let token = req
                .headers()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .map(str::to_string);
            let Some(token) = token else {
                return deny(StatusCode::UNAUTHORIZED, "missing operator token");
            };
            let op = match app.deps.store.authenticate(&token).await {
                Ok(Some(op)) => op,
                Ok(None) => {
                    return deny(
                        StatusCode::UNAUTHORIZED,
                        "unknown or inactive operator token",
                    )
                }
                Err(e) => return deny(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            };
            if !allowed(&op.role, req.method(), &path) {
                return deny(
                    StatusCode::FORBIDDEN,
                    &format!("forbidden: the {} role may not do this", op.role),
                );
            }
            set_header(&mut req, "x-cadre-user", &op.name);
            set_header(&mut req, "x-cadre-role", &op.role);
            set_header(&mut req, "x-cadre-clearance", op.clearance.as_str());
            set_header(&mut req, "x-cadre-operator", &op.id.to_string());
            set_header(&mut req, "x-cadre-auth", "operator");
        }
        Ok(false) => {
            let (required, ok) = check_token(req.headers());
            if required && !ok {
                return deny(StatusCode::UNAUTHORIZED, "missing or wrong API token");
            }
            set_header(&mut req, "x-cadre-role", "admin");
            set_header(&mut req, "x-cadre-clearance", "restricted");
            set_header(
                &mut req,
                "x-cadre-auth",
                if required { "shared_token" } else { "none" },
            );
        }
        Err(e) => return deny(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
    next.run(req).await
}

/// The caller's clearance for a project (raised while wall-crossed onto it).
pub(crate) async fn clearance(app: &App, h: &HeaderMap, project: Option<Uuid>) -> Classification {
    let base = h
        .get("x-cadre-clearance")
        .and_then(|v| v.to_str().ok())
        .and_then(Classification::parse)
        .unwrap_or(Classification::Public);
    let role = h
        .get("x-cadre-role")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if role == "admin" || role == "compliance" {
        return Classification::Restricted;
    }
    let operator = h
        .get("x-cadre-operator")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| Uuid::parse_str(v).ok());
    match (operator, project) {
        (Some(op), Some(p)) => app
            .deps
            .store
            .effective_clearance(op, base, p)
            .await
            .unwrap_or(base),
        _ => base,
    }
}

async fn auth_status(State(app): St, h: HeaderMap) -> R<Value> {
    if let Some(tok) = h
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| t.matches('.').count() == 2)
    {
        if let Ok(c) = app.sso.verify(tok, "access") {
            return Ok(Json(json!({
                "auth_required": true, "mode": "sso", "sso": true, "authenticated": true,
                "operator": {"name": c.sub, "role": c.role, "clearance": c.clearance}, "expires_at": c.exp,
            })));
        }
    }
    if app.deps.store.operators_exist().await? {
        let token = h
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "));
        let op = match token {
            Some(t) => app.deps.store.authenticate(t).await?,
            None => None,
        };
        return Ok(Json(json!({
            "auth_required": true,
            "mode": "operators",
            "sso": app.sso.enabled(),
            "authenticated": op.is_some(),
            "operator": op.as_ref().map(|o| json!({"name": o.name, "role": o.role, "clearance": o.clearance})),
        })));
    }
    let (auth_required, authenticated) = check_token(&h);
    Ok(Json(json!({
        "sso": app.sso.enabled(),
        "auth_required": auth_required,
        "mode": if auth_required { "shared_token" } else { "none" },
        "authenticated": authenticated,
    })))
}

/// The control room: web UI, JSON API, metrics, behind auth.
pub(crate) fn router(app: Arc<App>) -> Router {
    Router::new()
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
        .merge(crate::api::routes())
        .merge(crate::api_docs::routes())
        .merge(crate::api_live::routes())
        .merge(crate::api_deliver::routes())
        .merge(crate::api_multi_asset::routes())
        .merge(crate::sso::routes())
        .layer(middleware::from_fn_with_state(app.clone(), auth))
        .with_state(app)
}

pub async fn serve(bind: &str) -> Result<()> {
    let deps = config::build(&Overrides::default()).await?;
    let orch = Orchestrator::new(deps.clone());
    let (tx, rx) = tokio::sync::watch::channel(false);
    let runner = tokio::spawn(orch.clone().run(rx));
    let app = Arc::new(App {
        deps: deps.clone(),
        orch,
        sso: Arc::new(crate::sso::Sso::from_env()),
    });

    let router = router(app);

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

async fn list_tasks(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    let max = clearance(&app, &h, Some(id)).await;
    Ok(Json(json!(
        app.deps.store.list_tasks(id, None, max, 0).await?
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

async fn events(
    State(app): St,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<EventsQ>,
) -> R<Value> {
    let max = clearance(&app, &h, Some(id)).await;
    let f = EventFilter {
        max_label: Some(max),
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

async fn memory(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    let max = clearance(&app, &h, Some(id)).await;
    Ok(Json(json!(app.deps.store.list_memory(id, max, 100).await?)))
}

async fn messages(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    let max = clearance(&app, &h, Some(id)).await;
    Ok(Json(json!(
        app.deps.store.list_messages(id, None, max, 100).await?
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

async fn get_task(State(app): St, h: HeaderMap, Path(id): Path<Uuid>) -> R<Value> {
    let store = &app.deps.store;
    let task = store.get_task(id).await?;
    if task.classification > clearance(&app, &h, Some(task.project_id)).await {
        return Err(ApiError(anyhow::anyhow!(
            "forbidden: task {id} is above your clearance"
        )));
    }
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
mod http_tests {
    use std::sync::Arc;
    use std::time::Duration;

    use cadre_agent::{Deps, Orchestrator, Settings};
    use cadre_core::{Classification, ModelProvider, NewProject, NewTask, Roles};
    use cadre_gateway::{
        LocalSandbox, MockProvider, ModelGateway, Prices, ToolConfig, ToolGateway, Workspaces,
    };
    use cadre_store::testing::TestDb;
    use serde_json::{json, Value};

    use super::{router, App};

    #[tokio::test]
    async fn operators_roles_clearance_and_wall_crossings_over_http() {
        let db = TestDb::new().await.unwrap();
        let store = db.store.clone();
        let providers: Vec<Arc<dyn ModelProvider>> =
            vec![Arc::new(MockProvider::new(Duration::from_millis(1)))];
        let deps = Arc::new(Deps {
            store: store.clone(),
            models: ModelGateway::new(providers, Prices::defaults()),
            tools: ToolGateway::builtin(),
            sandboxes: Arc::new(LocalSandbox),
            workspaces: Workspaces::new(std::env::temp_dir().join("cadre-http-ws")),
            roles: Roles::defaults(),
            tool_config: ToolConfig::from_env(),
            settings: Settings::default(),
        });
        let orch = Orchestrator::scoped(deps.clone(), []);
        let app = Arc::new(App {
            deps,
            orch,
            sso: Arc::new(crate::sso::Sso::new(None, None)),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router(app)).await.unwrap() });

        let p = store
            .create_project(&NewProject::new("deal", "g"), "t")
            .await
            .unwrap();
        let mut secret = NewTask::new(p.id, "wall-crossed model", "g");
        secret.classification = Classification::Restricted;
        store.create_task(&secret).await.unwrap();
        store
            .create_task(&NewTask::new(p.id, "public work", "g"))
            .await
            .unwrap();

        let http = reqwest::Client::new();
        // Before any operator exists, the legacy mode applies (no token configured: open).
        let r = http
            .get(format!("{base}/api/projects/{}/tasks", p.id))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);

        let (_, ana) = store
            .create_operator("ana", "analyst", Classification::Confidential, "admin")
            .await
            .unwrap();
        let (_, cc) = store
            .create_operator("cc", "compliance", Classification::Restricted, "admin")
            .await
            .unwrap();
        let get = |token: Option<String>, path: String| {
            let http = http.clone();
            let base = base.clone();
            async move {
                let mut rb = http.get(format!("{base}{path}"));
                if let Some(t) = token {
                    rb = rb.bearer_auth(t);
                }
                rb.send().await.unwrap()
            }
        };
        assert_eq!(
            get(None, format!("/api/projects/{}/tasks", p.id))
                .await
                .status(),
            401
        );
        let tasks: Value = get(Some(ana.clone()), format!("/api/projects/{}/tasks", p.id))
            .await
            .json()
            .await
            .unwrap();
        let titles: Vec<&str> = tasks
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["title"].as_str().unwrap())
            .collect();
        assert_eq!(
            titles,
            vec!["public work"],
            "restricted work is hidden from an uncrossed analyst"
        );

        // Analysts cannot approve, change the restricted list or create operators.
        for path in [
            "/api/approvals/00000000-0000-0000-0000-000000000000".to_string(),
            format!("/api/projects/{}/restricted", p.id),
            "/api/operators".to_string(),
        ] {
            let r = http
                .post(format!("{base}{path}"))
                .bearer_auth(&ana)
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 403, "{path}");
        }
        // A spoofed identity header is replaced by the authenticated operator.
        let r = http
            .post(format!("{base}/api/projects/{}/messages", p.id))
            .bearer_auth(&ana)
            .header("x-cadre-user", "ceo")
            .json(&json!({"channel": "project", "body": "hi"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let msgs = store
            .list_messages(p.id, Some("project"), Classification::Restricted, 5)
            .await
            .unwrap();
        assert_eq!(msgs[0].sender, "human:ana");

        // Compliance wall-crosses the analyst; restricted work becomes visible.
        let r = http
            .post(format!("{base}/api/wall-crossings"))
            .bearer_auth(&cc)
            .json(&json!({"operator": "ana", "project_id": p.id, "reason": "deal team"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let tasks: Value = get(Some(ana.clone()), format!("/api/projects/{}/tasks", p.id))
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(tasks.as_array().unwrap().len(), 2);

        let metrics = get(Some(cc.clone()), "/metrics".into())
            .await
            .text()
            .await
            .unwrap();
        assert!(metrics.contains("cadre_tasks{"), "{metrics}");
        let auth: Value = get(Some(ana), "/api/auth".into())
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(auth["mode"], "operators");
        assert_eq!(auth["operator"]["role"], "analyst");
        db.cleanup().await.unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::{allowed, ct_eq};
    use axum::http::Method;

    #[test]
    fn roles_gate_writes() {
        assert!(allowed("viewer", &Method::GET, "/api/projects"));
        assert!(!allowed("viewer", &Method::POST, "/api/projects/x/tasks"));
        assert!(allowed("analyst", &Method::POST, "/api/projects/x/tasks"));
        assert!(!allowed("analyst", &Method::POST, "/api/approvals/x"));
        assert!(!allowed(
            "analyst",
            &Method::POST,
            "/api/projects/x/restricted"
        ));
        assert!(!allowed("analyst", &Method::POST, "/api/projects/x/status"));
        assert!(allowed("pm", &Method::POST, "/api/approvals/x"));
        assert!(allowed("pm", &Method::POST, "/api/books/main/positions"));
        assert!(allowed("pm", &Method::POST, "/api/projects/x/status"));
        assert!(!allowed("pm", &Method::POST, "/api/projects/x/restricted"));
        assert!(!allowed("pm", &Method::POST, "/api/wall-crossings"));
        assert!(allowed(
            "compliance",
            &Method::POST,
            "/api/projects/x/restricted"
        ));
        assert!(allowed("compliance", &Method::POST, "/api/wall-crossings"));
        assert!(allowed(
            "compliance",
            &Method::POST,
            "/api/projects/x/status"
        ));
        assert!(!allowed("compliance", &Method::POST, "/api/approvals/x"));
        assert!(!allowed("pm", &Method::POST, "/api/operators"));
        assert!(allowed("admin", &Method::POST, "/api/operators"));
    }

    #[test]
    fn constant_time_compare() {
        assert!(ct_eq(b"Bearer secret-token", b"Bearer secret-token"));
        assert!(!ct_eq(b"Bearer secret-token", b"Bearer secret-tokeN"));
        assert!(!ct_eq(b"Bearer short", b"Bearer longer-token"));
        assert!(ct_eq(b"", b""));
    }
}
