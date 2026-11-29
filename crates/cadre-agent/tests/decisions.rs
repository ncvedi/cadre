//! Coverage (triggers, theses, digests, delivery) and decision (forecasts,
//! risk, proposals, routing) tests against a real Postgres.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use cadre_agent::{Deps, Orchestrator, Settings};
use cadre_core::{
    usd_to_micros, Classification, ModelProvider, NewProject, NewTask, Roles, TaskKind, TaskState,
};
use cadre_gateway::{
    AgentCtx, LocalSandbox, MockProvider, ModelGateway, Prices, ToolConfig, ToolCx, ToolGateway,
    Workspaces,
};
use cadre_store::testing::TestDb;
use cadre_store::{
    NewEntity, NewForecast, NewMetricPoint, NewThesis, NewTrigger, PositionIn, Store,
};
use chrono::{NaiveDate, TimeZone, Utc};
use serde_json::json;
use uuid::Uuid;

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "cadre-test-{tag}-{}",
        &Uuid::new_v4().simple().to_string()[..8]
    ));
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn deps(store: Store) -> Arc<Deps> {
    let providers: Vec<Arc<dyn ModelProvider>> =
        vec![Arc::new(MockProvider::new(Duration::from_millis(5)))];
    Arc::new(Deps {
        store,
        models: ModelGateway::new(providers, Prices::defaults())
            .with_retries(0, Duration::from_millis(1)),
        tools: ToolGateway::builtin(),
        sandboxes: Arc::new(LocalSandbox),
        workspaces: Workspaces::new(temp_dir("ws")),
        roles: Roles::defaults(),
        tool_config: ToolConfig::from_env(),
        settings: Settings {
            tick: Duration::from_millis(50),
            ..Default::default()
        },
    })
}

async fn project(store: &Store) -> cadre_core::Project {
    let mut np = NewProject::new("decisions test", "goal");
    np.sample_rate = 0.0;
    np.budget_micros = usd_to_micros(500.0);
    store.create_project(&np, "test").await.unwrap()
}

async fn agent_on(
    d: &Deps,
    p: &cadre_core::Project,
    kind: TaskKind,
    role_name: &str,
    budget: f64,
) -> AgentCtx {
    let mut nt = NewTask::new(p.id, "t", "g");
    nt.kind = kind;
    nt.budget_micros = usd_to_micros(budget);
    let task = d.store.create_task(&nt).await.unwrap();
    let agent_id = Uuid::new_v4();
    let role = d.roles.get(role_name).unwrap().clone();
    let claimed = d
        .store
        .claim_next(Some(p.id), &role.claims, role.clearance, agent_id, 60.0)
        .await
        .unwrap()
        .unwrap_or(task);
    d.store
        .insert_agent(
            agent_id,
            p.id,
            role_name,
            claimed.id,
            role.clearance,
            Classification::Internal,
            "claude-sonnet-5-5",
        )
        .await
        .unwrap();
    AgentCtx {
        agent_id,
        role,
        project: d.store.get_project(p.id).await.unwrap(),
        task: claimed,
    }
}

fn cx<'a>(d: &'a Deps, ctx: &'a AgentCtx) -> ToolCx<'a> {
    ToolCx {
        store: &d.store,
        agent: ctx,
        workspace: None,
        sandbox: None,
        config: &d.tool_config,
    }
}

fn point(entity: Uuid, metric: &str, pe: NaiveDate, v: f64) -> NewMetricPoint {
    NewMetricPoint {
        entity_id: Some(entity),
        metric: metric.into(),
        period_end: pe,
        period: None,
        value: v,
        unit: None,
        valid_at: Utc::now(),
        known_at: None,
        claim_id: None,
        source_id: None,
        classification: Classification::Public,
        author: "test".into(),
    }
}

#[tokio::test]
async fn signals_fire_matching_triggers_with_cooldown_and_schedules_fire_once() {
    let db = TestDb::new().await.unwrap();
    let s = db.store.clone();
    let p = project(&s).await;
    let nvda = s
        .upsert_entity(
            &NewEntity {
                name: "NVIDIA".into(),
                ticker: Some("NVDA".into()),
                ..Default::default()
            },
            "t",
        )
        .await
        .unwrap();
    let amd = s
        .upsert_entity(
            &NewEntity {
                name: "AMD".into(),
                ticker: Some("AMD".into()),
                ..Default::default()
            },
            "t",
        )
        .await
        .unwrap();
    let tr: NewTrigger = serde_json::from_value(json!({
        "name": "10-Q delta", "signal_kind": "filing",
        "filter": {"tickers": ["NVDA", "TSM"], "form": ["10-Q", "10-K"]},
        "template": {"title": "{{payload.form}} delta: {{entity}}", "goal": "Read {{payload.url}} and compare with the thesis.", "kind": "analysis", "budget_usd": 3},
        "cooldown_secs": 3600
    })).unwrap();
    s.create_trigger(p.id, &tr, "test").await.unwrap();

    let r = s
        .ingest_signal(
            "filing",
            Some(nvda.id),
            &json!({"form": "10-Q", "url": "https://sec.gov/x"}),
            "edgar-rss",
        )
        .await
        .unwrap();
    assert_eq!(r.tasks.len(), 1);
    let t = s.get_task(r.tasks[0]).await.unwrap();
    assert_eq!(t.title, "10-Q delta: NVIDIA");
    assert!(t.goal.contains("https://sec.gov/x"));
    assert_eq!(t.kind, TaskKind::Analysis);
    // Cooldown, wrong ticker, wrong form: nothing fires.
    assert!(s
        .ingest_signal("filing", Some(nvda.id), &json!({"form": "10-Q"}), "x")
        .await
        .unwrap()
        .tasks
        .is_empty());
    assert!(s
        .ingest_signal("filing", Some(amd.id), &json!({"form": "10-Q"}), "x")
        .await
        .unwrap()
        .tasks
        .is_empty());

    let sched: NewTrigger = serde_json::from_value(json!({
        "name": "morning brief", "schedule_secs": 86400,
        "template": {"title": "Morning brief {{date}}", "goal": "Summarize what changed.", "kind": "document"}
    })).unwrap();
    s.create_trigger(p.id, &sched, "test").await.unwrap();
    assert_eq!(s.fire_due_schedules().await.unwrap().len(), 1);
    assert_eq!(
        s.fire_due_schedules().await.unwrap().len(),
        0,
        "not due again for a day"
    );
    assert!(s
        .create_trigger(
            p.id,
            &serde_json::from_value(json!({"name": "x", "template": {"title": "t", "goal": "g"}}))
                .unwrap(),
            "t"
        )
        .await
        .is_err());
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn kill_criterion_breach_pages_the_team_and_opens_a_review() {
    let db = TestDb::new().await.unwrap();
    let s = db.store.clone();
    let p = project(&s).await;
    let mu = s
        .upsert_entity(
            &NewEntity {
                name: "Micron".into(),
                ticker: Some("MU".into()),
                ..Default::default()
            },
            "t",
        )
        .await
        .unwrap();
    let pe1 = NaiveDate::from_ymd_opt(2026, 6, 30).unwrap();
    s.add_metric_point(&point(mu.id, "hbm_price_yoy", pe1, 0.25))
        .await
        .unwrap();
    let thesis: NewThesis = serde_json::from_value(json!({
        "title": "HBM tightness", "statement": "HBM stays supply-constrained through 2027",
        "positions": ["MU long"], "confidence": 0.7,
        "criteria": [
            {"kind": "kill", "description": "HBM prices fall year over year", "entity": "MU", "metric": "hbm_price_yoy", "op": "<", "threshold": 0.0, "warn_margin": 0.05},
            {"kind": "kpi", "description": "HBM price growth above 10%", "entity": "MU", "metric": "hbm_price_yoy", "op": "<", "threshold": 0.10}
        ]
    })).unwrap();
    let t = s.create_thesis(p.id, &thesis, "test").await.unwrap();
    assert!(
        t.criteria.iter().all(|c| c.state == "ok"),
        "{:?}",
        t.criteria
    );

    let pe2 = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();
    s.add_metric_point(&point(mu.id, "hbm_price_yoy", pe2, -0.04))
        .await
        .unwrap();
    let changes = s
        .evaluate_criteria(None, Some(mu.id), Some("hbm_price_yoy"))
        .await
        .unwrap();
    let kill = changes
        .iter()
        .find(|c| c.kind == "kill")
        .expect("kill criterion changed");
    assert_eq!(kill.to, "breached");
    let review = s.get_task(kill.review_task.unwrap()).await.unwrap();
    assert!(review.high_stakes && review.priority == 100 && review.state == TaskState::Ready);
    assert_eq!(s.get_thesis(t.id).await.unwrap().status, "at_risk");
    let outbox = s.list_outbox(p.id, 10).await.unwrap();
    assert!(outbox.iter().any(|o| o.destination == "alerts"));
    let msgs = s
        .list_messages(p.id, Some("managers"), Classification::Restricted, 10)
        .await
        .unwrap();
    assert!(msgs.iter().any(|m| m.body.contains("BREACHED")));
    // Evaluating again changes nothing.
    assert!(s
        .evaluate_criteria(Some(t.id), None, None)
        .await
        .unwrap()
        .is_empty());

    let digest = s
        .changes_since(
            p.id,
            Utc::now() - chrono::Duration::hours(1),
            Classification::Restricted,
        )
        .await
        .unwrap();
    assert!(digest["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["kind"] == "criterion_breached"));
    assert_eq!(digest["theses"][0]["status"], "at_risk");
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn forecasts_resolve_against_the_metric_store_and_roll_up_into_calibration() {
    let db = TestDb::new().await.unwrap();
    let s = db.store.clone();
    let p = project(&s).await;
    let e = s
        .upsert_entity(
            &NewEntity {
                name: "TSMC".into(),
                ticker: Some("TSM".into()),
                ..Default::default()
            },
            "t",
        )
        .await
        .unwrap();
    let pe = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();
    let base = NewForecast {
        project_id: p.id,
        author: "agent:x".into(),
        role: "worker".into(),
        model: "claude-sonnet-5-5".into(),
        question: "TSMC Q3 revenue".into(),
        entity_id: Some(e.id),
        metric: "revenue".into(),
        period_end: pe,
        ..Default::default()
    };
    s.make_forecast(&NewForecast {
        point: Some(30.0),
        p10: Some(28.0),
        p90: Some(33.0),
        ..base.clone()
    })
    .await
    .unwrap();
    s.make_forecast(&NewForecast {
        probability: Some(0.9),
        op: Some(">".into()),
        threshold: Some(29.0),
        ..base.clone()
    })
    .await
    .unwrap();
    s.make_forecast(&NewForecast {
        probability: Some(0.7),
        op: Some(">".into()),
        threshold: Some(35.0),
        ..base.clone()
    })
    .await
    .unwrap();
    assert!(s
        .make_forecast(&NewForecast {
            probability: Some(1.5),
            op: Some(">".into()),
            threshold: Some(1.0),
            ..base.clone()
        })
        .await
        .is_err());
    assert!(
        s.make_forecast(&base).await.is_err(),
        "neither numeric nor binary"
    );
    assert!(
        s.resolve_forecasts().await.unwrap().is_empty(),
        "nothing published yet"
    );

    s.add_metric_point(&point(e.id, "revenue", pe, 31.5))
        .await
        .unwrap();
    let resolved = s.resolve_forecasts().await.unwrap();
    assert_eq!(resolved.len(), 3);
    let numeric = resolved.iter().find(|f| f.kind == "numeric").unwrap();
    assert_eq!(numeric.in_interval, Some(true));
    assert!((numeric.abs_pct_error.unwrap() - 1.5 / 31.5).abs() < 1e-9);
    let cal = s.calibration(Some(p.id)).await.unwrap();
    assert_eq!(cal.len(), 1);
    assert_eq!(cal[0].resolved, 3);
    assert_eq!(cal[0].binary, 2);
    // Brier: (0.9-1)^2 = 0.01 and (0.7-0)^2 = 0.49 -> mean 0.25
    assert!((cal[0].mean_brier.unwrap() - 0.25).abs() < 1e-9);
    assert_eq!(cal[0].interval_coverage, Some(1.0));
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn risk_pack_and_position_proposals_with_compliance_flags() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let s = &d.store;
    let p = project(s).await;
    let mu = s
        .upsert_entity(
            &NewEntity {
                name: "Micron".into(),
                ticker: Some("MU".into()),
                ..Default::default()
            },
            "t",
        )
        .await
        .unwrap();
    s.add_metric_point(&point(
        mu.id,
        "shares_outstanding",
        NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
        1_000_000.0,
    ))
    .await
    .unwrap();
    s.upsert_book(
        "main",
        1_000_000.0,
        &json!({"max_gross_leverage": 2.5, "max_position_pct": 0.5}),
        "risk",
    )
    .await
    .unwrap();
    let positions: Vec<PositionIn> = serde_json::from_value(json!([
        {"instrument": "MU", "quantity": 10000, "price": 100, "beta": 1.4, "adv": 20000, "themes": ["memory", "ai_compute"]},
        {"instrument": "VST", "quantity": 5000, "price": 150, "beta": 1.1, "adv": 50000, "themes": ["power"]},
        {"instrument": "SMH", "quantity": -2000, "price": 250, "beta": 1.2, "adv": 500000, "themes": ["ai_compute"]}
    ])).unwrap();
    assert_eq!(
        s.replace_positions("main", &positions, "pb-file")
            .await
            .unwrap(),
        3
    );

    let ctx = agent_on(&d, &p, TaskKind::Analysis, "worker", 5.0).await;
    let out = d
        .tools
        .execute(&cx(&d, &ctx), "risk_report", &json!({"book": "main"}))
        .await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        out.content.contains("AI capex pause") && out.content.contains("margin call"),
        "{}",
        out.content
    );

    // Buying 45,000 more MU would take ownership past 5% and blow the leverage limit.
    let out = d.tools.execute(&cx(&d, &ctx), "propose_position", &json!({
        "instrument": "MU", "side": "buy", "quantity": 45000, "price": 100, "book": "main", "rationale": "HBM tightness"
    })).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        out.content.contains("13D") && out.content.contains("gross leverage"),
        "{}",
        out.content
    );
    let pending = s.pending_approvals(Some(p.id)).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].tool, "execute_position");
    assert!(pending[0].args["compliance_flags"]
        .to_string()
        .contains("13D"));
    assert_eq!(
        s.get_task(ctx.task.id).await.unwrap().state,
        TaskState::AwaitingApproval
    );

    let result = cadre_agent::approvals::decide(&d, pending[0].id, true, "pm")
        .await
        .unwrap();
    assert!(result.contains("OMS"), "{result}");
    let outbox = s.list_outbox(p.id, 10).await.unwrap();
    assert!(outbox
        .iter()
        .any(|o| o.destination == "oms" && o.body.contains("HBM tightness")));

    // Restricted names block proposals outright.
    let mut np = NewProject::new("walled", "g");
    np.restricted_names = vec!["Micron".into()];
    let walled = s.create_project(&np, "t").await.unwrap();
    let ctx2 = agent_on(&d, &walled, TaskKind::Analysis, "worker", 5.0).await;
    let out = d
        .tools
        .execute(
            &cx(&d, &ctx2),
            "propose_position",
            &json!({
                "instrument": "MU", "side": "buy", "quantity": 1, "price": 100, "rationale": "x"
            }),
        )
        .await;
    assert!(
        out.is_error && out.content.contains("restricted"),
        "{}",
        out.content
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn fan_out_respects_the_parent_budget() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    let ctx = agent_on(&d, &p, TaskKind::Goal, "manager", 10.0).await;
    let out = d.tools.execute(&cx(&d, &ctx), "create_subtasks", &json!({
        "template": {"title": "Earnings delta: {{item.ticker}}", "goal": "Compare {{item.name}} results with the model.", "budget_usd": 2},
        "items": [{"ticker": "NVDA", "name": "NVIDIA"}, {"ticker": "MU", "name": "Micron"}, {"ticker": "TSM", "name": "TSMC"}]
    })).await;
    assert!(!out.is_error, "{}", out.content);
    let kids = d.store.children(ctx.task.id).await.unwrap();
    assert_eq!(kids.len(), 3);
    assert!(kids
        .iter()
        .any(|k| k.title == "Earnings delta: MU" && k.goal.contains("Micron")));
    let out = d
        .tools
        .execute(
            &cx(&d, &ctx),
            "create_subtasks",
            &json!({
                "template": {"title": "{{item}}", "goal": "x", "budget_usd": 5},
                "items": ["a", "b", "c"]
            }),
        )
        .await;
    assert!(
        out.is_error && out.content.contains("left"),
        "{}",
        out.content
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn model_routes_and_high_stakes_pick_the_session_model() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    d.store
        .set_model_route(
            "worker",
            "analysis",
            "claude-haiku-5-5",
            "calibrated as well as sonnet on extraction",
            "pm",
        )
        .await
        .unwrap();
    let mut routine = NewTask::new(p.id, "routine", "Summarize. MOCK:research");
    routine.kind = TaskKind::Analysis;
    let routine = d.store.create_task(&routine).await.unwrap();
    let mut big = NewTask::new(p.id, "big", "Summarize. MOCK:research");
    big.kind = TaskKind::Analysis;
    big.high_stakes = true;
    let big = d.store.create_task(&big).await.unwrap();
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    assert!(orch.run_until_idle(Duration::from_secs(60)).await.unwrap());
    let model_for = |task: Uuid| {
        let pool = d.store.pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT DISTINCT s.model FROM agent_steps s JOIN agents a ON a.id = s.agent_id
                 WHERE a.task_id = $1 AND a.role = 'worker' AND s.kind = 'model'",
            )
            .bind(task)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(
        model_for(routine.id).await,
        vec!["claude-haiku-5-5".to_string()]
    );
    assert_eq!(model_for(big.id).await, vec!["claude-opus-5-5".to_string()]);
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn outbox_delivery_posts_to_webhooks_and_holds_sensitive_items() {
    use axum::{routing::post, Json, Router};
    let db = TestDb::new().await.unwrap();
    let s = db.store.clone();
    let p = project(&s).await;
    let received = Arc::new(tokio::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    let r2 = received.clone();
    let app = Router::new().route(
        "/hook",
        post(move |Json(v): Json<serde_json::Value>| {
            let r = r2.clone();
            async move {
                r.lock().await.push(v);
                "ok"
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    s.add_outbox(p.id, None, "alerts", "kill criterion breached")
        .await
        .unwrap();
    let restricted = s
        .add_outbox(p.id, None, "alerts", "expert call says...")
        .await
        .unwrap();
    s.set_outbox_label(restricted, Classification::Restricted)
        .await
        .unwrap();
    s.add_outbox(p.id, None, "oms", "BUY 100 MU").await.unwrap();
    let url = format!("http://{addr}/hook");
    let delivery = cadre_agent::delivery::Delivery::new(
        [(
            "*".to_string(),
            cadre_agent::delivery::Route::Webhook { url },
        )]
        .into(),
        Classification::Confidential,
    );
    let (ok, failed) = delivery.run_once(&s).await.unwrap();
    assert_eq!((ok, failed), (1, 0));
    let got = received.lock().await;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0]["text"], "kill criterion breached");
    let out = s.list_outbox(p.id, 10).await.unwrap();
    assert_eq!(out.iter().filter(|o| o.delivered_at.is_some()).count(), 1);
    let _ = Utc.timestamp_opt(0, 0);
    db.cleanup().await.unwrap();
}
