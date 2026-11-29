//! Phase 6 against a real Postgres with the mock model: ensembles with a
//! judge, red-team runs and scoring, point-in-time fencing, the EDGAR and
//! price pollers (against a local mock SEC / feed), batch extraction sweeps,
//! walk-forward backtests and the failure taxonomy.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cadre_agent::{Deps, Orchestrator, Settings};
use cadre_core::{
    usd_to_micros, Classification, ModelProvider, NewProject, NewTask, Roles, TaskKind, TaskState,
};
use cadre_gateway::ingest::{store_document, RawDoc};
use cadre_gateway::{
    AgentCtx, LocalSandbox, MockProvider, ModelGateway, Prices, ToolConfig, ToolCx, ToolGateway,
    Workspaces,
};
use cadre_store::testing::TestDb;
use cadre_store::{NewEntity, NewMetricPoint, NewSource, NewThesis, Store, TaskOptions};
use chrono::{NaiveDate, TimeZone, Utc};
use serde_json::{json, Value};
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
    let mut np = NewProject::new("live test", "test goal");
    np.sample_rate = 0.0;
    np.max_agents = 6;
    store.create_project(&np, "test").await.unwrap()
}

fn meta(p: Option<Uuid>, kind: &str, title: &str, entity: Option<Uuid>) -> NewSource {
    NewSource {
        project_id: p,
        kind: kind.into(),
        title: title.into(),
        url: None,
        publisher: None,
        entity_id: entity,
        published_at: None,
        content: String::new(),
        classification: Classification::Public,
        tainted: false,
        license: None,
        added_by: "test".into(),
    }
}

async fn entity(store: &Store, name: &str, ticker: &str, cik: Option<&str>) -> Uuid {
    store
        .upsert_entity(
            &NewEntity {
                kind: "issuer".into(),
                name: name.into(),
                ticker: Some(ticker.into()),
                cik: cik.map(String::from),
                attrs: Some(json!({"track": "true"})),
                ..Default::default()
            },
            "test",
        )
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn ensemble_members_run_on_their_models_and_the_judge_reconciles() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    let models = vec![
        "claude-sonnet-5-5".to_string(),
        "claude-opus-5-5".to_string(),
        "claude-haiku-5-5".to_string(),
    ];
    let (eid, members, judge) = d
        .store
        .create_ensemble(
            p.id,
            "Acme Q3",
            "Summarize Acme Q3. MOCK:research",
            "Cite every figure.",
            3,
            &models,
            &[],
            usd_to_micros(3.0),
            Classification::Internal,
            0.02,
            "test",
        )
        .await
        .unwrap();
    assert_eq!(members.len(), 3);
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    assert!(orch.run_until_idle(Duration::from_secs(90)).await.unwrap());
    for m in &members {
        assert_eq!(d.store.get_task(*m).await.unwrap().state, TaskState::Done);
    }
    let j = d.store.get_task(judge).await.unwrap();
    assert_eq!(j.state, TaskState::Done, "{}", j.review_notes);
    // Each member ran on its own model.
    let agents = d.store.list_agents(Some(p.id), None, 500).await.unwrap();
    for (i, m) in members.iter().enumerate() {
        let a = agents
            .iter()
            .find(|a| a.task_id == Some(*m) && a.role == "worker")
            .expect("member agent");
        assert_eq!(a.model, models[i], "member {i}");
    }
    let (meta, _) = d.store.ensemble_members(eid).await.unwrap();
    let report = &meta["report"];
    assert_eq!(report["members_done"], 3);
    assert!(
        report["agreements"].as_array().unwrap().len() >= 2,
        "{report}"
    );
    assert!(report["disagreements"].as_array().unwrap().is_empty());
    // The judge carried a member's verified claim forward.
    let jc = d.store.claims_for_task(judge).await.unwrap();
    assert!(jc
        .iter()
        .any(|c| c.status == "verified" && c.formula.as_deref() == Some("x")));
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn red_team_opens_on_confident_thesis_and_is_scored() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    let th = d
        .store
        .create_thesis(
            p.id,
            &NewThesis {
                title: "HBM pricing stays tight".into(),
                statement: "Memory makers keep pricing power through 2027.".into(),
                confidence: Some(0.85),
                ..serde_json::from_value(json!({"title": "x", "statement": "y"})).unwrap()
            },
            "test",
        )
        .await
        .unwrap();
    let opened = d.store.spawn_red_teams(0.7).await.unwrap();
    assert_eq!(opened.len(), 1);
    assert!(
        d.store.spawn_red_teams(0.7).await.unwrap().is_empty(),
        "one run per target"
    );
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    let idle = orch.run_until_idle(Duration::from_secs(60)).await.unwrap();
    assert!(idle);
    let t = d.store.get_task(opened[0]).await.unwrap();
    assert_eq!(t.kind, TaskKind::RedTeam);
    assert_eq!(t.state, TaskState::Done, "{}", t.review_notes);
    let scored = d.store.score_red_teams().await.unwrap();
    assert_eq!(scored.len(), 1);
    assert_eq!(scored[0]["verified_against"], 1);
    assert!(scored[0]["score"].as_f64().unwrap() >= 3.0, "{}", scored[0]);
    let thesis = d.store.get_thesis(th.id).await.unwrap();
    assert!(thesis.evidence.iter().any(|e| e.direction == "against"));
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn fenced_tasks_cannot_see_the_future() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    let e = entity(&d.store, "Acme", "ACME", None).await;
    let old = Utc.with_ymd_and_hms(2025, 6, 1, 0, 0, 0).unwrap();
    let new = Utc.with_ymd_and_hms(2026, 6, 1, 0, 0, 0).unwrap();
    for (pe, v, at) in [("2025-03-31", 100.0, old), ("2026-03-31", 180.0, new)] {
        d.store
            .add_metric_point(&NewMetricPoint {
                entity_id: Some(e),
                metric: "revenue".into(),
                period_end: NaiveDate::parse_from_str(pe, "%Y-%m-%d").unwrap(),
                period: None,
                value: v,
                unit: None,
                valid_at: at,
                known_at: Some(at),
                claim_id: None,
                source_id: None,
                classification: Classification::Public,
                author: "test".into(),
            })
            .await
            .unwrap();
    }
    let mut m = meta(Some(p.id), "note", "Future note", Some(e));
    m.published_at = Some(new);
    let (future_src, _, _) = store_document(
        &d.store,
        d.tool_config.embedder.as_ref(),
        m,
        &RawDoc::Text("Revenue reached 180 in the latest year.".into()),
    )
    .await
    .unwrap();

    let task = d
        .store
        .create_task(&NewTask::new(p.id, "fenced", "g"))
        .await
        .unwrap();
    d.store
        .set_task_options(
            task.id,
            &TaskOptions {
                as_of: Some(Utc.with_ymd_and_hms(2025, 12, 31, 0, 0, 0).unwrap()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let agent_id = Uuid::new_v4();
    let role = d.roles.get("worker").unwrap().clone();
    d.store
        .insert_agent(
            agent_id,
            p.id,
            "worker",
            task.id,
            role.clearance,
            Classification::Internal,
            "m",
        )
        .await
        .unwrap();
    let ctx = AgentCtx {
        agent_id,
        role,
        project: d.store.get_project(p.id).await.unwrap(),
        task,
    };
    let cx = ToolCx {
        store: &d.store,
        agent: &ctx,
        workspace: None,
        sandbox: None,
        config: &d.tool_config,
    };
    let out = d
        .tools
        .execute(
            &cx,
            "query_metric",
            &json!({"entity": "ACME", "metric": "revenue"}),
        )
        .await;
    assert!(
        out.content.contains("100") && !out.content.contains("180"),
        "{}",
        out.content
    );
    let out = d
        .tools
        .execute(&cx, "read_source", &json!({"id": future_src}))
        .await;
    assert!(
        out.is_error && out.content.contains("not public as of 2025-12-31"),
        "{}",
        out.content
    );
    let out = d
        .tools
        .execute(
            &cx,
            "search_sources",
            &json!({"query": "revenue latest year"}),
        )
        .await;
    assert!(!out.content.contains("Future note"), "{}", out.content);
    let out = d
        .tools
        .execute(&cx, "edgar_lookup", &json!({"query": "ACME"}))
        .await;
    assert!(
        out.is_error && out.content.contains("fenced"),
        "{}",
        out.content
    );
    db.cleanup().await.unwrap();
}

/// A mock SEC + price feed. The submissions index and prices can be changed between polls.
/// form, filed, accession, primary document
type FilingRow = (String, String, String, String);

#[derive(Clone, Default)]
struct Mock {
    filings: Arc<Mutex<Vec<FilingRow>>>,
    prices: Arc<Mutex<Value>>,
}

async fn serve_mock(m: Mock) -> String {
    use axum::extract::{Path, State};
    use axum::routing::get;
    let app = axum::Router::new()
        .route(
            "/submissions/{file}",
            get(|State(m): State<Mock>, Path(_f): Path<String>| async move {
                let f = m.filings.lock().unwrap().clone();
                axum::Json(json!({"filings": {"recent": {
                    "form": f.iter().map(|x| x.0.clone()).collect::<Vec<_>>(),
                    "filingDate": f.iter().map(|x| x.1.clone()).collect::<Vec<_>>(),
                    "reportDate": f.iter().map(|_| "").collect::<Vec<_>>(),
                    "accessionNumber": f.iter().map(|x| x.2.clone()).collect::<Vec<_>>(),
                    "primaryDocument": f.iter().map(|x| x.3.clone()).collect::<Vec<_>>(),
                }}}))
            }),
        )
        .route(
            "/Archives/edgar/data/{cik}/{acc}/{doc}",
            get(|| async {
                axum::response::Html("<html><body><p>ITEM 1A. RISK FACTORS</p><p>We rely on one foundry. New export control rules could restrict our shipments.</p><p>ITEM 9A. CONTROLS AND PROCEDURES</p><p>We identified a material weakness in internal control.</p></body></html>")
            }),
        )
        .route("/prices", get(|State(m): State<Mock>| async move { axum::Json(m.prices.lock().unwrap().clone()) }))
        .with_state(m);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

#[tokio::test]
async fn pollers_baseline_then_signal_new_filings_and_price_moves() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let e = entity(&d.store, "Acme Semi", "ACME", Some("123")).await;
    let mock = Mock::default();
    mock.filings.lock().unwrap().push((
        "10-Q".into(),
        "2026-05-01".into(),
        "0000000123-26-000001".into(),
        "q1.htm".into(),
    ));
    *mock.prices.lock().unwrap() = json!([{"ticker": "ACME", "price": 100.0, "volume": 1000, "as_of": "2026-11-01T20:00:00Z"}]);
    let base = serve_mock(mock.clone()).await;
    // The previous 10-Q is already stored, so the new one can be redlined.
    let mut prev = meta(None, "filing", "10-Q 2026-05-01", Some(e));
    prev.published_at = Some(Utc.with_ymd_and_hms(2026, 5, 1, 0, 0, 0).unwrap());
    store_document(&d.store, d.tool_config.embedder.as_ref(), prev, &RawDoc::Html("<p>ITEM 1A. RISK FACTORS</p><p>We rely on one foundry.</p><p>ITEM 9A. CONTROLS AND PROCEDURES</p><p>Our controls were effective.</p>".into())).await.unwrap();

    let pollers = cadre_agent::pollers::Pollers {
        sec: Some(reqwest::Client::new()),
        sec_data_base: base.clone(),
        sec_archive_base: base.clone(),
        autofetch: true,
        price_feed: Some(format!("{base}/prices")),
        price_move_pct: 5.0,
        http: reqwest::Client::new(),
        every: Duration::from_secs(60),
        pb_drop: None,
        pb_book: "main".into(),
    };
    let r1 = pollers
        .run_once(&d.store, d.tool_config.embedder.as_ref())
        .await;
    assert!(r1.errors.is_empty(), "{:?}", r1.errors);
    assert_eq!(
        (r1.entities, r1.signals, r1.prices),
        (1, 0, 1),
        "first sight is a baseline: {r1:?}"
    );

    {
        let mut f = mock.filings.lock().unwrap();
        f.insert(
            0,
            (
                "10-Q".into(),
                "2026-08-01".into(),
                "0000000123-26-000002".into(),
                "q2.htm".into(),
            ),
        );
        f.insert(
            0,
            (
                "4".into(),
                "2026-08-03".into(),
                "0000000123-26-000003".into(),
                "form4.xml".into(),
            ),
        );
    }
    *mock.prices.lock().unwrap() =
        json!({"ACME": {"price": 111.0, "volume": 5000, "as_of": "2026-11-02T20:00:00Z"}});
    let r2 = pollers
        .run_once(&d.store, d.tool_config.embedder.as_ref())
        .await;
    assert!(r2.errors.is_empty(), "{:?}", r2.errors);
    assert_eq!(r2.new_filings, 2, "{r2:?}");
    assert_eq!(
        r2.signals, 3,
        "10-Q filing + Form 4 filing + insider_trade: {r2:?}"
    );
    assert_eq!(r2.fetched, 1);
    assert_eq!(r2.price_signals, 2, "price move and volume spike: {r2:?}");
    let kinds: Vec<String> = sqlx::query_scalar("SELECT kind FROM signals ORDER BY id")
        .fetch_all(&d.store.pool)
        .await
        .unwrap();
    for k in [
        "filing",
        "insider_trade",
        "filing_redline",
        "price_move",
        "volume_spike",
    ] {
        assert!(kinds.iter().any(|x| x == k), "missing {k}: {kinds:?}");
    }
    // A third poll with nothing new raises nothing.
    let r3 = pollers
        .run_once(&d.store, d.tool_config.embedder.as_ref())
        .await;
    assert_eq!((r3.signals, r3.price_signals), (0, 0));
    assert_eq!(d.store.poller_states().await.unwrap().len(), 2);
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn batch_sweep_records_only_verified_claims_at_half_price() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    let mut srcs = vec![];
    for (n, rev) in [("Acme", "1,250"), ("Globex", "980")] {
        let (s, _, _) = store_document(
            &d.store,
            d.tool_config.embedder.as_ref(),
            meta(Some(p.id), "filing", &format!("{n} Q3"), None),
            &RawDoc::Text(format!(
                "{n} results. Revenue of ${rev} million for the quarter."
            )),
        )
        .await
        .unwrap();
        srcs.push(s);
    }
    let job = cadre_agent::batches::create_sweep(
        &d.store,
        p.id,
        "q3",
        "claude-haiku-5-5",
        &srcs,
        &["revenue".into(), "headcount".into()],
        "Extract the figures.",
        "test",
    )
    .await
    .unwrap();
    let provider = cadre_gateway::model::batch::MockBatches::default();
    // pending -> submitted -> ended (two advances).
    cadre_agent::batches::advance(&d.store, &provider, d.models.prices())
        .await
        .unwrap();
    assert_eq!(
        cadre_agent::batches::advance(&d.store, &provider, d.models.prices())
            .await
            .unwrap(),
        1
    );
    let j = d.store.batch_job(job).await.unwrap();
    assert_eq!(j["status"], "ended");
    assert_eq!(j["succeeded"], 2);
    let cost = j["cost_micros"].as_i64().unwrap();
    assert!(cost > 0);
    let claims = d
        .store
        .search_claims(
            p.id,
            None,
            Some("revenue"),
            None,
            Classification::Restricted,
            10,
        )
        .await
        .unwrap();
    let mut vals: Vec<f64> = claims
        .iter()
        .filter(|c| c.status == "verified")
        .filter_map(|c| c.value)
        .collect();
    vals.sort_by(|a, b| a.total_cmp(b));
    assert_eq!(vals, vec![980.0, 1250.0]);
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn backtest_is_point_in_time_and_scores_strategies() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let e = entity(&d.store, "Acme", "ACME", None).await;
    // Ten quarters of 10% growth, each published 30 days after quarter end.
    let qs = cadre_core::backtest::quarter_ends(
        NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
        NaiveDate::from_ymd_opt(2026, 6, 30).unwrap(),
    );
    let mut v = 100.0;
    for q in &qs {
        let at = (*q + chrono::Duration::days(30))
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc();
        for (metric, value) in [("revenue", v), ("close_price", v / 10.0)] {
            d.store
                .add_metric_point(&NewMetricPoint {
                    entity_id: Some(e),
                    metric: metric.into(),
                    period_end: *q,
                    period: None,
                    value,
                    unit: None,
                    valid_at: at,
                    known_at: Some(at),
                    claim_id: None,
                    source_id: None,
                    classification: Classification::Public,
                    author: "test".into(),
                })
                .await
                .unwrap();
        }
        v *= 1.1;
    }
    // A restatement of Q2 2025, learned in 2026: must not leak into earlier steps.
    let q2 = NaiveDate::from_ymd_opt(2025, 6, 30).unwrap();
    let late = Utc.with_ymd_and_hms(2026, 9, 1, 0, 0, 0).unwrap();
    d.store
        .add_metric_point(&NewMetricPoint {
            entity_id: Some(e),
            metric: "revenue".into(),
            period_end: q2,
            period: None,
            value: 999.0,
            unit: None,
            valid_at: (q2 + chrono::Duration::days(30))
                .and_hms_opt(12, 0, 0)
                .unwrap()
                .and_utc(),
            known_at: Some(late),
            claim_id: None,
            source_id: None,
            classification: Classification::Public,
            author: "test".into(),
        })
        .await
        .unwrap();
    let cfg = cadre_agent::backtest::Config {
        name: "acme".into(),
        entities: vec![e],
        metric: "revenue".into(),
        price_metric: Some("close_price".into()),
        start: NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
        end: NaiveDate::from_ymd_opt(2026, 3, 31).unwrap(),
        strategies: vec!["naive".into(), "trend".into(), "seasonal".into()],
        min_history: 4,
    };
    let (_, report) = cadre_agent::backtest::run(&d.store, &cfg, "test")
        .await
        .unwrap();
    let sums = report["summaries"].as_array().unwrap();
    assert_eq!(sums.len(), 3);
    let get = |s: &str| sums.iter().find(|x| x["strategy"] == s).unwrap().clone();
    assert!(
        get("trend")["mean_abs_pct_error"].as_f64().unwrap()
            < get("naive")["mean_abs_pct_error"].as_f64().unwrap()
    );
    assert!(get("trend")["hit_rate"].as_f64().unwrap() >= 0.8);
    assert!(get("trend")["cumulative_return"].as_f64().unwrap() > 0.0);
    // At the step where Q2 2025 is the target, the actual is the original value, not the restatement.
    let outs = report["outcomes"].as_array().unwrap();
    assert!(
        outs.iter()
            .all(|o| o["actual"].as_f64().unwrap() < 900.0 && o["last"].as_f64().unwrap() < 900.0),
        "restatement leaked"
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn failure_taxonomy_tags_looping_sessions() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    let looped = d
        .store
        .create_task(&NewTask::new(p.id, "Loop", "Do it. MOCK:loop"))
        .await
        .unwrap();
    d.store
        .create_task(&NewTask::new(p.id, "Fine", "Write it up."))
        .await
        .unwrap();
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    let start = std::time::Instant::now();
    while d.store.get_task(looped.id).await.unwrap().loop_count < 1 {
        orch.tick().await.unwrap();
        assert!(start.elapsed() < Duration::from_secs(30));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for _ in 0..40 {
        orch.tick().await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let tax = d.store.failure_taxonomy(p.id).await.unwrap();
    let tags: Vec<&str> = tax["by_tag"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["tag"].as_str())
        .collect();
    assert!(tags.contains(&"looped"), "{tax}");
    assert!(tags.contains(&"clean"), "{tax}");
    assert!(tax["by_tag"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["tag"] == "looped" && t["tokens"].as_i64().unwrap() > 0));
    db.cleanup().await.unwrap();
}
