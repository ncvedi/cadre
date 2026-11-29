//! Phase 7 against a real Postgres: formula-verified workbooks, IC memo
//! exports, factor risk and margin from stored prices, PB reconciliation,
//! delivery adapters (Slack approval cards, SMTP, Linear, Jira, FIX) and the
//! pull-request merge path against a mock GitHub and a local git remote.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cadre_agent::{Deps, Settings};
use cadre_core::{Classification, ModelProvider, NewProject, NewTask, Roles, TaskKind, TaskState};
use cadre_gateway::ingest::{store_document, RawDoc};
use cadre_gateway::{
    AgentCtx, LocalSandbox, MockProvider, ModelGateway, Prices, ToolConfig, ToolCx, ToolGateway,
    Workspaces,
};
use cadre_store::testing::TestDb;
use cadre_store::{
    NewClaim, NewEntity, NewMetricPoint, NewSource, NewThesis, PositionIn, PrSettings, Store,
};
use chrono::{NaiveDate, Utc};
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

async fn project(store: &Store, f: impl FnOnce(&mut NewProject)) -> cadre_core::Project {
    let mut np = NewProject::new("deliverables test", "test goal");
    np.sample_rate = 0.0;
    f(&mut np);
    store.create_project(&np, "test").await.unwrap()
}

async fn agent(d: &Deps, p: &cadre_core::Project) -> AgentCtx {
    let mut nt = NewTask::new(p.id, "t", "g");
    nt.kind = TaskKind::Analysis;
    let task = d.store.create_task(&nt).await.unwrap();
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
    AgentCtx {
        agent_id,
        role,
        project: d.store.get_project(p.id).await.unwrap(),
        task,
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

fn first_uuid(s: &str) -> Uuid {
    s.split(|c: char| !(c.is_ascii_hexdigit() || c == '-'))
        .find_map(|w| Uuid::parse_str(w).ok())
        .unwrap_or_else(|| panic!("no id in {s}"))
}

async fn claims(d: &Deps, p: &cadre_core::Project, task: Uuid) -> (Uuid, Uuid) {
    let (sid, _, _) = store_document(
        &d.store,
        d.tool_config.embedder.as_ref(),
        NewSource {
            project_id: Some(p.id),
            kind: "filing".into(),
            title: "Acme 10-Q".into(),
            url: None,
            publisher: None,
            entity_id: None,
            published_at: None,
            content: String::new(),
            classification: Classification::Public,
            tainted: false,
            license: None,
            added_by: "test".into(),
        },
        &RawDoc::Text("Revenue was $1,250 million. Gross profit was $700 million.".into()),
    )
    .await
    .unwrap();
    let mk = |stmt: &str, v: f64, q: &str| NewClaim {
        project_id: p.id,
        task_id: Some(task),
        entity_id: None,
        metric: Some("x".into()),
        statement: stmt.into(),
        value: Some(v),
        unit: Some("USDm".into()),
        period: None,
        period_end: None,
        source_id: Some(sid),
        quote: Some(q.into()),
        formula: None,
        inputs: Default::default(),
        confidence: None,
        classification: Classification::Internal,
        tainted: false,
        author: "test".into(),
    };
    let rev = d
        .store
        .record_claim(&mk("Revenue 1,250", 1250.0, "Revenue was $1,250 million"))
        .await
        .unwrap();
    let gp = d
        .store
        .record_claim(&mk(
            "Gross profit 700",
            700.0,
            "Gross profit was $700 million",
        ))
        .await
        .unwrap();
    assert_eq!(
        (rev.status.as_str(), gp.status.as_str()),
        ("verified", "verified")
    );
    (rev.id, gp.id)
}

#[tokio::test]
async fn workbook_is_verified_written_and_hardcodes_are_refused() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store, |_| {}).await;
    let ctx = agent(&d, &p).await;
    let (rev, gp) = claims(&d, &p, ctx.task.id).await;
    let good = json!({"spec": {"name": "acme_model", "sheets": [{"name": "Model", "cells": {
        "A1": "Revenue", "B1": {"claim": rev}, "A2": "Gross profit", "B2": {"claim": gp},
        "A3": "Gross margin", "B3": "=B2/B1", "A4": "Tax rate", "B4": {"value": 0.21, "input": true, "note": "statutory"},
        "A5": "After-tax gross profit", "B5": "=B2*(1-B4)"}}], "outputs": ["Model!B3", "Model!B5"]}});
    let out = d
        .tools
        .execute(&cx(&d, &ctx), "build_workbook", &good)
        .await;
    assert!(!out.is_error, "{}", out.content);
    assert!(out.content.contains("Model!B3 = 0.56"), "{}", out.content);
    let (meta, bytes) = d
        .store
        .get_artifact(first_uuid(&out.content))
        .await
        .unwrap();
    assert_eq!(meta.kind, "workbook");
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut sheet = String::new();
    z.by_name("xl/worksheets/sheet1.xml")
        .unwrap()
        .read_to_string(&mut sheet)
        .unwrap();
    assert!(sheet.contains("<f>B2/B1</f><v>0.56</v>"), "{sheet}");
    let mut prov = String::new();
    z.by_name("xl/worksheets/sheet2.xml")
        .unwrap()
        .read_to_string(&mut prov)
        .unwrap();
    assert!(prov.contains(&rev.to_string()) && prov.contains("statutory"));

    let bad = json!({"spec": {"name": "bad", "sheets": [{"name": "Model", "cells": {"B1": 1250, "B2": "=B1*0.56", "B3": 700}}], "outputs": ["B2", "B3"]}});
    let out = d.tools.execute(&cx(&d, &ctx), "build_workbook", &bad).await;
    assert!(
        out.is_error && out.content.contains("hardcoded"),
        "{}",
        out.content
    );
    assert_eq!(
        d.store.list_artifacts(p.id).await.unwrap().len(),
        1,
        "failed builds save nothing"
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn memo_exports_carry_clickable_citations() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store, |_| {}).await;
    let ctx = agent(&d, &p).await;
    let (rev, _) = claims(&d, &p, ctx.task.id).await;
    let th = d
        .store
        .create_thesis(p.id, &serde_json::from_value::<NewThesis>(json!({"title": "Acme margin expansion", "statement": "Mix shift lifts gross margin above 55%.", "mechanism": "Data center mix", "positions": ["ACME"], "confidence": 0.6})).unwrap(), "test")
        .await
        .unwrap();
    d.store
        .add_thesis_evidence(
            th.id,
            Some(rev),
            "for",
            1.0,
            "Revenue reached $1,250 million",
            "test",
            false,
        )
        .await
        .unwrap();
    d.store
        .add_thesis_evidence(
            th.id,
            None,
            "against",
            1.0,
            "Competitor capacity is rising",
            "test",
            false,
        )
        .await
        .unwrap();
    let m = cadre_gateway::memo::build(&d.store, th.id, Classification::Restricted)
        .await
        .unwrap();
    assert_eq!(m.cites.len(), 1);
    let html = cadre_gateway::memo::html(&m);
    assert!(html.contains(&format!("#/research?claim={rev}")) && html.contains("Evidence against"));
    let md = cadre_gateway::memo::markdown(&m);
    assert!(md.contains("[[1]]("));
    for fmt in ["docx", "pptx"] {
        let out = d
            .tools
            .execute(
                &cx(&d, &ctx),
                "export_memo",
                &json!({"thesis_id": th.id, "format": fmt}),
            )
            .await;
        assert!(!out.is_error, "{}", out.content);
        let (meta, bytes) = d
            .store
            .get_artifact(first_uuid(&out.content))
            .await
            .unwrap();
        assert!(meta.name.ends_with(fmt));
        let z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        assert!(z.len() >= 5);
    }
    let out = d
        .tools
        .execute(
            &cx(&d, &ctx),
            "export_memo",
            &json!({"thesis_id": th.id, "format": "typ"}),
        )
        .await;
    assert!(!out.is_error, "{}", out.content);
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn factor_risk_margin_and_reconciliation_from_the_store() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let s = &d.store;
    for (t, n) in [("NVDA", "Nvidia"), ("AMD", "AMD"), ("NEE", "NextEra")] {
        s.upsert_entity(
            &NewEntity {
                kind: "issuer".into(),
                name: n.into(),
                ticker: Some(t.into()),
                ..Default::default()
            },
            "test",
        )
        .await
        .unwrap();
    }
    // 120 trading days: NVDA and AMD share a factor, NEE does not.
    let mut seed = 11u64;
    let mut rnd = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 33) as f64 / (1u64 << 31) as f64) - 0.5
    };
    let mut px = [100.0f64, 50.0, 70.0];
    let start = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
    for day in 0..120 {
        let f = rnd() * 0.04;
        let r = [f + rnd() * 0.004, 1.3 * f + rnd() * 0.004, rnd() * 0.01];
        for (i, t) in ["NVDA", "AMD", "NEE"].iter().enumerate() {
            px[i] *= 1.0 + r[i];
            let e = s.resolve_entity(t).await.unwrap().unwrap();
            let pe = start + chrono::Duration::days(day);
            s.add_metric_point(&NewMetricPoint {
                entity_id: Some(e.id),
                metric: "close_price".into(),
                period_end: pe,
                period: None,
                value: px[i],
                unit: None,
                valid_at: pe.and_hms_opt(21, 0, 0).unwrap().and_utc(),
                known_at: None,
                claim_id: None,
                source_id: None,
                classification: Classification::Public,
                author: "test".into(),
            })
            .await
            .unwrap();
        }
    }
    s.upsert_book("main", 10_000_000.0, &json!({}), "test")
        .await
        .unwrap();
    let pos = |i: &str, q: f64, p: f64, themes: &[&str]| -> PositionIn {
        serde_json::from_value(json!({"instrument": i, "quantity": q, "price": p, "adv": 5_000_000.0, "themes": themes})).unwrap()
    };
    s.replace_positions(
        "main",
        &[
            pos("NVDA", 20_000.0, 100.0, &["ai_compute"]),
            pos("AMD", 30_000.0, 50.0, &["ai_compute"]),
            pos("NEE", -10_000.0, 70.0, &["power"]),
        ],
        "test",
    )
    .await
    .unwrap();
    let crowded = [("NVDA".to_string(), 1.0)].into();
    let r = cadre_agent::riskpack::factor_report(s, "main", "close_price", 200, &crowded)
        .await
        .unwrap();
    assert_eq!(r.periods, 119);
    assert_eq!(r.periods_per_year, 252.0);
    assert!(r.var99 > r.var95 && r.sigma > 0.0);
    assert!(r
        .clusters
        .iter()
        .any(|c| c.contains(&"NVDA".to_string()) && c.contains(&"AMD".to_string())));
    assert!(r.crowding.unwrap().gross_share > 0.3);
    let m = cadre_agent::riskpack::margin_profiles(s, "main")
        .await
        .unwrap();
    assert_eq!(m.len(), 2);
    assert!(m.iter().all(|x| x.requirement > 0.0));

    // Reconciliation: one quantity break and one name missing in the book.
    let dir = temp_dir("pb");
    std::fs::write(
        dir.join("positions_20261127.csv"),
        "symbol,qty\nNVDA,20000\nAMD,30000\nNEE,-10000\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("positions_20261128.csv"),
        "symbol,qty,price\nNVDA,20000,100\nAMD,29000,50\nNEE,-10000,70\nTSM,500,150\n",
    )
    .unwrap();
    let (_, n) = cadre_agent::recon::reconcile_drop(s, &dir, "main", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 2);
    assert!(
        cadre_agent::recon::reconcile_drop(s, &dir, "main", None)
            .await
            .unwrap()
            .is_none(),
        "the newest file is reconciled once"
    );
    let runs = s.list_recons("main", 5).await.unwrap();
    assert_eq!(runs[0]["source"], "positions_20261128.csv");
    let kinds: Vec<&str> = runs[0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|b| b["kind"].as_str())
        .collect();
    assert!(
        kinds.contains(&"quantity") && kinds.contains(&"missing_in_book"),
        "{kinds:?}"
    );
    db.cleanup().await.unwrap();
}

#[derive(Clone, Default)]
struct Hits(Arc<Mutex<Vec<(String, Value)>>>);

async fn mock_hosts(h: Hits) -> String {
    use axum::extract::{Path as P, State};
    use axum::routing::{get, post, put};
    let rec = |path: &'static str| {
        move |State(h): State<Hits>, axum::Json(v): axum::Json<Value>| async move {
            h.0.lock().unwrap().push((path.to_string(), v));
            axum::Json(
                json!({"ok": true, "data": {"issueCreate": {"success": true, "issue": {"id": "1"}}}, "id": "10001", "key": "RES-1"}),
            )
        }
    };
    let app = axum::Router::new()
        .route("/slack/chat.postMessage", post(rec("slack")))
        .route("/linear", post(rec("linear")))
        .route("/jira/rest/api/2/issue", post(rec("jira")))
        // Mock GitHub.
        .route(
            "/gh/repos/{o}/{r}/pulls",
            post(|State(h): State<Hits>, axum::Json(v): axum::Json<Value>| async move {
                h.0.lock().unwrap().push(("gh_open".into(), v));
                axum::Json(json!({"number": 7, "html_url": "https://github.example/acme/app/pull/7", "head": {"sha": "x"}}))
            }),
        )
        .route(
            "/gh/repos/{o}/{r}/pulls/{n}",
            get(|State(h): State<Hits>| async move {
                let merged = h.0.lock().unwrap().iter().any(|(k, _)| k == "gh_merge");
                axum::Json(json!({"state": if merged { "closed" } else { "open" }, "merged": merged, "head": {"sha": "abc"}}))
            }),
        )
        .route("/gh/repos/{o}/{r}/commits/{sha}/check-runs", get(|| async { axum::Json(json!({"check_runs": [{"name": "ci", "status": "completed", "conclusion": "success"}]})) }))
        .route(
            "/gh/repos/{o}/{r}/pulls/{n}/reviews",
            get(|State(h): State<Hits>| async move {
                let phase = h.0.lock().unwrap().iter().filter(|(k, _)| k == "phase").count();
                axum::Json(if phase == 0 {
                    json!([{"id": 101, "state": "CHANGES_REQUESTED", "body": "Please handle the empty input case.", "user": {"login": "lead"}}])
                } else {
                    json!([{"id": 101, "state": "CHANGES_REQUESTED", "body": "Please handle the empty input case.", "user": {"login": "lead"}},
                           {"id": 102, "state": "APPROVED", "body": "LGTM", "user": {"login": "lead"}}])
                })
            }),
        )
        .route("/gh/repos/{o}/{r}/pulls/{n}/comments", get(|| async { axum::Json(json!([{"pull_request_review_id": 101, "path": "app.py", "line": 3, "body": "empty list crashes"}])) }))
        .route(
            "/gh/repos/{o}/{r}/pulls/{n}/merge",
            put(|State(h): State<Hits>, P(_p): P<(String, String, String)>| async move {
                h.0.lock().unwrap().push(("gh_merge".into(), json!({})));
                axum::Json(json!({"merged": true}))
            }),
        )
        .with_state(h);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

/// A fake SMTP server that accepts one message and returns it.
async fn fake_smtp() -> (u16, tokio::sync::oneshot::Receiver<String>) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (sock, _) = l.accept().await.unwrap();
        let (r, mut w) = sock.into_split();
        let mut r = BufReader::new(r);
        w.write_all(b"220 fake ESMTP\r\n").await.unwrap();
        let mut data = String::new();
        let mut in_data = false;
        let mut line = String::new();
        loop {
            line.clear();
            if r.read_line(&mut line).await.unwrap() == 0 {
                break;
            }
            if in_data {
                if line == ".\r\n" {
                    in_data = false;
                    w.write_all(b"250 OK\r\n").await.unwrap();
                } else {
                    data.push_str(&line);
                }
                continue;
            }
            let up = line.to_uppercase();
            if up.starts_with("EHLO") || up.starts_with("HELO") {
                w.write_all(b"250-fake\r\n250 8BITMIME\r\n").await.unwrap();
            } else if up.starts_with("DATA") {
                in_data = true;
                w.write_all(b"354 go\r\n").await.unwrap();
            } else if up.starts_with("QUIT") {
                w.write_all(b"221 bye\r\n").await.unwrap();
                break;
            } else {
                w.write_all(b"250 OK\r\n").await.unwrap();
            }
        }
        let _ = tx.send(data);
    });
    (port, rx)
}

#[tokio::test]
async fn delivery_adapters_slack_cards_email_tickets_and_fix() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store, |_| {}).await;
    let s = &d.store;
    let hits = Hits::default();
    let base = mock_hosts(hits.clone()).await;
    let (smtp_port, smtp_rx) = fake_smtp().await;
    let fix_dir = temp_dir("fix");
    std::env::set_var("TEST_SLACK_TOKEN", "xoxb-test");
    std::env::set_var("TEST_LINEAR_KEY", "lin");
    std::env::set_var("TEST_JIRA_TOKEN", "jt");
    let routes = cadre_agent::delivery::Delivery::parse_routes(&json!({
        "approvals": {"type": "slack", "token_env": "TEST_SLACK_TOKEN", "channel": "C1", "api": format!("{base}/slack")},
        "brief": {"type": "smtp", "host": "127.0.0.1", "port": smtp_port, "tls": "none", "from": "cadre@firm.test", "to": ["pm@firm.test"]},
        "tickets": {"type": "linear", "api_key_env": "TEST_LINEAR_KEY", "team_id": "T1", "api": format!("{base}/linear")},
        "jira": {"type": "jira", "base": format!("{base}/jira"), "project": "RES", "user": "bot@firm.test", "token_env": "TEST_JIRA_TOKEN"},
        "oms": {"type": "fix", "dir": fix_dir.to_str().unwrap(), "sender": "CADRE", "target": "OMS"}
    }))
    .unwrap();
    let delivery = cadre_agent::delivery::Delivery::new(routes, Classification::Confidential);
    // A pending approval becomes a Slack card with buttons.
    let task = s.create_task(&NewTask::new(p.id, "t", "g")).await.unwrap();
    let appr = s
        .hold_for_approval(
            p.id,
            task.id,
            Uuid::new_v4(),
            "post_external_message",
            &json!({"destination": "client", "body": "hi"}),
            "sends data outside the platform",
            3600.0,
        )
        .await
        .unwrap();
    s.add_outbox(p.id, None, "brief", "Morning brief\nAll theses on track.")
        .await
        .unwrap();
    s.add_outbox(
        p.id,
        None,
        "tickets",
        "{\"title\": \"Investigate MU guidance\", \"text\": \"Guidance cut flagged\"}",
    )
    .await
    .unwrap();
    s.add_outbox(p.id, None, "jira", "Refresh the HBM model")
        .await
        .unwrap();
    s.add_outbox(p.id, Some(task.id), "oms", &json!({"trade": {"instrument": "MU", "side": "buy", "quantity": 1000.0, "price": 90.0, "book": "main"}}).to_string()).await.unwrap();
    let (ok, failed) = delivery.run_once(s).await.unwrap();
    assert_eq!((ok, failed), (5, 0));
    let h = hits.0.lock().unwrap().clone();
    let slack = h
        .iter()
        .find(|(k, _)| k == "slack")
        .expect("slack card")
        .1
        .clone();
    assert_eq!(slack["channel"], "C1");
    let actions = slack["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["type"] == "actions")
        .unwrap();
    assert_eq!(actions["elements"][0]["value"], appr.id.to_string());
    assert_eq!(
        h.iter().find(|(k, _)| k == "linear").unwrap().1["variables"]["input"]["title"],
        "Investigate MU guidance"
    );
    assert_eq!(
        h.iter().find(|(k, _)| k == "jira").unwrap().1["fields"]["project"]["key"],
        "RES"
    );
    let mail = tokio::time::timeout(Duration::from_secs(5), smtp_rx)
        .await
        .unwrap()
        .unwrap();
    assert!(
        mail.contains("Subject: [cadre] Morning brief") && mail.contains("All theses on track."),
        "{mail}"
    );
    let fix: Vec<_> = std::fs::read_dir(&fix_dir).unwrap().collect();
    assert_eq!(fix.len(), 1);
    let msg = std::fs::read_to_string(fix[0].as_ref().unwrap().path()).unwrap();
    assert!(
        msg.starts_with("8=FIX.4.4\u{1}")
            && msg.contains("\u{1}55=MU\u{1}")
            && msg.contains("\u{1}38=1000\u{1}")
    );
    // Announced once only.
    assert_eq!(delivery.announce_approvals(s).await.unwrap(), 0);
    db.cleanup().await.unwrap();
}

async fn git(dir: &Path, args: &[&str]) {
    let out = tokio::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn merge_queue_opens_a_pr_reclaims_on_review_and_merges_when_green() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let s = &d.store;
    let hits = Hits::default();
    let base = mock_hosts(hits.clone()).await;
    // A repository with a bare remote.
    let repo = temp_dir("repo");
    let remote = temp_dir("remote");
    git(&remote, &["init", "-q", "--bare"]).await;
    git(&repo, &["init", "-q", "-b", "main"]).await;
    std::fs::write(repo.join("app.py"), "def f(xs):\n    return xs[0]\n").unwrap();
    git(&repo, &["add", "."]).await;
    git(
        &repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "-m",
            "init",
        ],
    )
    .await;
    git(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    )
    .await;
    git(&repo, &["push", "-q", "origin", "main"]).await;
    let p = project(s, |np| np.repo_path = Some(repo.display().to_string())).await;
    s.set_pr_settings(
        p.id,
        &PrSettings {
            provider: Some("github".into()),
            repo: Some("acme/app".into()),
            remote: Some("origin".into()),
            auto_merge: true,
        },
        "test",
    )
    .await
    .unwrap();
    let mut nt = NewTask::new(
        p.id,
        "Handle empty input",
        "Make f() safe on an empty list.",
    );
    nt.kind = TaskKind::Code;
    let task = s.create_task(&nt).await.unwrap();
    let ws = d.workspaces.prepare(s, &p, &task).await.unwrap();
    std::fs::write(
        ws.join("app.py"),
        "def f(xs):\n    return xs[0] if xs else None\n",
    )
    .unwrap();
    sqlx::query("UPDATE tasks SET state = 'merge_queue', progress_note = 'Guarded empty input.' WHERE id = $1").bind(task.id).execute(&s.pool).await.unwrap();
    let task = s.get_task(task.id).await.unwrap();
    let host = cadre_agent::codehost::GitHub::new(format!("{base}/gh"), "t".into());

    // 1. The queue pushes the branch and opens a PR with the evidence.
    cadre_agent::verify::process_prs(&d, &p, &host)
        .await
        .unwrap();
    let pr = s.get_pr(task.id).await.unwrap().expect("PR recorded");
    assert_eq!(pr.number, 7);
    let opened = hits
        .0
        .lock()
        .unwrap()
        .iter()
        .find(|(k, _)| k == "gh_open")
        .unwrap()
        .1
        .clone();
    assert_eq!(opened["base"], "main");
    assert!(opened["body"]
        .as_str()
        .unwrap()
        .contains("Guarded empty input."));
    let pushed = tokio::process::Command::new("git")
        .current_dir(&remote)
        .args(["branch", "--list", pr.branch.as_str()])
        .output()
        .await
        .unwrap();
    assert!(
        String::from_utf8_lossy(&pushed.stdout).contains(&pr.branch),
        "branch pushed to the remote"
    );

    // 2. Changes requested: the task goes back to a worker with the review comments.
    cadre_agent::verify::process_prs(&d, &p, &host)
        .await
        .unwrap();
    let t = s.get_task(task.id).await.unwrap();
    assert_eq!(t.state, TaskState::ChangesNeeded, "{}", t.review_notes);
    assert!(
        t.review_notes
            .contains("Please handle the empty input case.")
            && t.review_notes.contains("app.py:3 empty list crashes"),
        "{}",
        t.review_notes
    );

    // 3. Reworked and approved again: green checks and an approval merge it.
    std::fs::write(
        ws.join("app.py"),
        "def f(xs):\n    if not xs:\n        return None\n    return xs[0]\n",
    )
    .unwrap();
    hits.0.lock().unwrap().push(("phase".into(), json!(1)));
    sqlx::query("UPDATE tasks SET state = 'merge_queue' WHERE id = $1")
        .bind(task.id)
        .execute(&s.pool)
        .await
        .unwrap();
    cadre_agent::verify::process_prs(&d, &p, &host)
        .await
        .unwrap(); // pushes the new commit
    cadre_agent::verify::process_prs(&d, &p, &host)
        .await
        .unwrap(); // approved + green -> merge
    let t = s.get_task(task.id).await.unwrap();
    assert_eq!(t.state, TaskState::Done, "{}", t.review_notes);
    assert!(hits.0.lock().unwrap().iter().any(|(k, _)| k == "gh_merge"));
    assert_eq!(s.get_pr(task.id).await.unwrap().unwrap().state, "merged");
    let _ = Utc::now();
    db.cleanup().await.unwrap();
}
