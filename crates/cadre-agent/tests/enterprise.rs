//! Phase 8 against a real Postgres: pod isolation enforced by row-level
//! security (through a non-superuser role), the external policy engine on the
//! tool path, and the cloud WORM exporter.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cadre_core::{Classification, NewProject, NewTask};
use cadre_store::testing::{TestDb, DEFAULT_ADMIN_URL};
use cadre_store::Store;
use serde_json::{json, Value};
use uuid::Uuid;

fn db_url(name: &str) -> String {
    let admin =
        std::env::var("CADRE_TEST_ADMIN_URL").unwrap_or_else(|_| DEFAULT_ADMIN_URL.to_string());
    let i = admin.rfind('/').unwrap();
    format!("{}/{name}", &admin[..i])
}

#[tokio::test]
async fn pods_are_isolated_by_row_level_security() {
    let db = TestDb::new().await.unwrap();
    let s = &db.store;
    let role = format!("cadre_app_{}", &Uuid::new_v4().simple().to_string()[..8]);
    for q in [
        format!("CREATE ROLE {role} NOLOGIN"),
        format!("GRANT USAGE ON SCHEMA public TO {role}"),
        format!("GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO {role}"),
        format!("GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO {role}"),
        format!("GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA public TO {role}"),
    ] {
        sqlx::query(&q).execute(&s.pool).await.unwrap();
    }
    s.create_pod("alpha", 3, "Semis pod", "test").await.unwrap();
    s.create_pod("beta", 5, "Power pod", "test").await.unwrap();
    let mk = |name: &str| {
        let mut np = NewProject::new(name, "g");
        np.sample_rate = 0.0;
        np
    };
    let a = s.create_project(&mk("alpha desk"), "test").await.unwrap();
    let b = s.create_project(&mk("beta desk"), "test").await.unwrap();
    let _f = s.create_project(&mk("firm-wide"), "test").await.unwrap();
    s.set_project_pod(a.id, Some("alpha"), "test")
        .await
        .unwrap();
    s.set_project_pod(b.id, Some("beta"), "test").await.unwrap();
    let ta = s
        .create_task(&NewTask::new(a.id, "alpha task", "g"))
        .await
        .unwrap();
    let tb = s
        .create_task(&NewTask::new(b.id, "beta secret", "g"))
        .await
        .unwrap();

    let url = db_url(&db.name);
    let alpha = Store::connect_pod(&url, 2, Some("alpha"), Some(&role))
        .await
        .unwrap();
    assert_eq!(alpha.current_pod().await.unwrap().as_deref(), Some("alpha"));
    let names: Vec<String> = alpha
        .list_projects()
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert!(names.contains(&"alpha desk".to_string()) && names.contains(&"firm-wide".to_string()));
    assert!(
        !names.contains(&"beta desk".to_string()),
        "the database hides other pods' projects: {names:?}"
    );
    assert!(alpha.get_task(tb.id).await.is_err(), "and their tasks");
    assert!(alpha.get_task(ta.id).await.is_ok());
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE project_id = $1")
        .bind(b.id)
        .fetch_one(&alpha.pool)
        .await
        .unwrap();
    assert_eq!(n, 0, "and their audit events");
    // Writing into another pod's project is refused by the policy's WITH CHECK.
    assert!(alpha
        .create_task(&NewTask::new(b.id, "smuggled", "g"))
        .await
        .is_err());
    // Nor can a pod move a project into itself or out of the barrier.
    let moved = sqlx::query("UPDATE projects SET pod = 'alpha' WHERE id = $1")
        .bind(b.id)
        .execute(&alpha.pool)
        .await
        .unwrap();
    assert_eq!(moved.rows_affected(), 0);
    let beta = Store::connect_pod(&url, 2, Some("beta"), Some(&role))
        .await
        .unwrap();
    assert!(beta.get_task(tb.id).await.is_ok() && beta.get_task(ta.id).await.is_err());
    // Unscoped (the firm admin) still sees everything through the same role.
    let admin = Store::connect_pod(&url, 1, None, Some(&role))
        .await
        .unwrap();
    assert_eq!(admin.list_projects().await.unwrap().len(), 3);
    // Fair share.
    assert_eq!(s.pod_free_slots("alpha").await.unwrap(), Some(3));
    alpha.pool.close().await;
    beta.pool.close().await;
    admin.pool.close().await;
    db.cleanup().await.unwrap();
    let root = Store::connect(
        &std::env::var("CADRE_TEST_ADMIN_URL").unwrap_or_else(|_| DEFAULT_ADMIN_URL.to_string()),
        1,
    )
    .await
    .unwrap();
    sqlx::query(&format!("DROP ROLE IF EXISTS {role}"))
        .execute(&root.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn policy_engine_denies_and_logs_with_version() {
    use cadre_gateway::policy::{LocalRules, Opa, PolicyEngine, RuleSet};
    // A mock OPA server.
    let seen: Arc<Mutex<Vec<Value>>> = Default::default();
    let s2 = seen.clone();
    let app = axum::Router::new().route(
        "/v1/data/cadre/tools",
        axum::routing::post(move |axum::Json(v): axum::Json<Value>| {
            let s2 = s2.clone();
            async move {
                let deny = v["input"]["tool"] == "fetch_url" && v["input"]["agent"]["role"] == "worker";
                s2.lock().unwrap().push(v);
                axum::Json(json!({"result": {"allow": !deny, "reason": "workers may not browse", "version": "opa-v7"}}))
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let opa: Arc<dyn PolicyEngine> =
        Arc::new(Opa::new(format!("http://{addr}"), "cadre/tools".into()));

    let db = TestDb::new().await.unwrap();
    let store = db.store.clone();
    let mut cfg = cadre_gateway::ToolConfig::from_env();
    cfg.policy = Some((opa, true));
    let tools = cadre_gateway::ToolGateway::builtin();
    let mut np = NewProject::new("policy", "g");
    np.sample_rate = 0.0;
    let p = store.create_project(&np, "t").await.unwrap();
    let task = store
        .create_task(&NewTask::new(p.id, "t", "g"))
        .await
        .unwrap();
    let roles = cadre_core::Roles::defaults();
    let role = roles.get("worker").unwrap().clone();
    let agent_id = Uuid::new_v4();
    store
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
    let ctx = cadre_gateway::AgentCtx {
        agent_id,
        role,
        project: p.clone(),
        task,
    };
    let cx = cadre_gateway::ToolCx {
        store: &store,
        agent: &ctx,
        workspace: None,
        sandbox: None,
        config: &cfg,
    };
    let out = tools
        .execute(&cx, "fetch_url", &json!({"url": "https://example.com"}))
        .await;
    assert!(
        out.is_error
            && out
                .content
                .contains("Blocked by firm policy (version opa-v7): workers may not browse"),
        "{}",
        out.content
    );
    let out = tools
        .execute(&cx, "find_entity", &json!({"query": "x"}))
        .await;
    assert!(!out.is_error, "{}", out.content);
    let input = seen.lock().unwrap()[0].clone();
    assert_eq!(input["input"]["agent"]["role"], "worker");
    assert_eq!(input["input"]["project"]["id"], json!(p.id));
    let evs: Vec<Value> =
        sqlx::query_scalar("SELECT payload FROM events WHERE kind = 'policy_decision' ORDER BY id")
            .fetch_all(&store.pool)
            .await
            .unwrap();
    assert_eq!(evs.len(), 2);
    assert_eq!(evs[0]["allow"], false);
    assert_eq!(evs[0]["version"], "opa-v7");

    // Fail closed when the engine is down.
    let dead: Arc<dyn PolicyEngine> = Arc::new(Opa::new("http://127.0.0.1:1".into(), "x".into()));
    cfg.policy = Some((dead, true));
    let cx = cadre_gateway::ToolCx {
        store: &store,
        agent: &ctx,
        workspace: None,
        sandbox: None,
        config: &cfg,
    };
    let out = tools
        .execute(&cx, "find_entity", &json!({"query": "x"}))
        .await;
    assert!(
        out.is_error && out.content.contains("could not be reached"),
        "{}",
        out.content
    );
    // Local rules engine.
    let rules: RuleSet = serde_json::from_value(json!({"version": "r1", "rules": [{"effect": "deny", "tools": ["find_*"], "reason": "no lookups today"}]})).unwrap();
    cfg.policy = Some((Arc::new(LocalRules::new(rules)), true));
    let cx = cadre_gateway::ToolCx {
        store: &store,
        agent: &ctx,
        workspace: None,
        sandbox: None,
        config: &cfg,
    };
    let out = tools
        .execute(&cx, "find_entity", &json!({"query": "x"}))
        .await;
    assert!(
        out.is_error && out.content.contains("(version r1): no lookups today"),
        "{}",
        out.content
    );
    let _ = Duration::from_secs(0);
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn sealed_audit_batches_go_to_object_lock_with_a_timestamp() {
    use axum::body::Bytes;
    use axum::http::HeaderMap;
    let puts: Arc<Mutex<Vec<(String, HeaderMap, Bytes)>>> = Default::default();
    let p2 = puts.clone();
    let app = axum::Router::new()
        .route(
            "/{*key}",
            axum::routing::put(
                move |axum::extract::Path(key): axum::extract::Path<String>,
                      h: HeaderMap,
                      body: Bytes| {
                    let p2 = p2.clone();
                    async move {
                        p2.lock().unwrap().push((key, h, body));
                        "ok"
                    }
                },
            ),
        )
        .route(
            "/tsa",
            axum::routing::post(|body: Bytes| async move {
                assert_eq!(body[0], 0x30, "a DER TimeStampReq");
                // TimeStampResp { status: granted } (token omitted in this mock).
                vec![0x30u8, 0x05, 0x30, 0x03, 0x02, 0x01, 0x00]
            }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });

    let db = TestDb::new().await.unwrap();
    let s = &db.store;
    let mut np = NewProject::new("audit", "g");
    np.sample_rate = 0.0;
    let p = s.create_project(&np, "t").await.unwrap();
    for i in 0..5 {
        s.create_task(&NewTask::new(p.id, format!("t{i}"), "g"))
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    let sealed = s.seal_events(0.0, 5000, None).await.unwrap();
    assert!(sealed >= 6, "{sealed}");
    let ex = cadre_agent::worm::Exporter::new(
        cadre_agent::worm::Backend::S3 {
            endpoint: format!("http://{addr}"),
            bucket: "audit-bucket".into(),
            region: "us-east-1".into(),
            access_key: "AKIDEXAMPLE".into(),
            secret_key: "secret".into(),
            session_token: None,
            mode: "COMPLIANCE".into(),
            path_style: true,
        },
        "cadre/".into(),
        2192,
        Some(format!("http://{addr}/tsa")),
    );
    assert_eq!(ex.export_pending(s).await.unwrap(), 1);
    assert_eq!(
        ex.export_pending(s).await.unwrap(),
        0,
        "nothing new to export"
    );
    let got = puts.lock().unwrap().clone();
    assert_eq!(got.len(), 2, "the batch and its timestamp token");
    let (key, h, body) = &got[0];
    assert!(
        key.starts_with("audit-bucket/cadre/audit/") && key.ends_with(".jsonl"),
        "{key}"
    );
    assert_eq!(h["x-amz-object-lock-mode"], "COMPLIANCE");
    let until = h["x-amz-object-lock-retain-until-date"].to_str().unwrap();
    assert!(
        until.starts_with(
            &(chrono::Utc::now() + chrono::Duration::days(2192))
                .format("%Y-")
                .to_string()
        ),
        "{until}"
    );
    assert!(h["authorization"]
        .to_str()
        .unwrap()
        .starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"));
    assert!(h.contains_key("content-md5") && h.contains_key("x-amz-content-sha256"));
    let lines: Vec<Value> = std::str::from_utf8(body)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), sealed);
    // The archive alone re-verifies the chain: each line's prev_hash is the previous line's hash.
    for w in lines.windows(2) {
        assert_eq!(w[1]["prev_hash"], w[0]["hash"]);
    }
    assert!(got[1].0.ends_with(".jsonl.tsr"));
    let exports = s.list_worm_exports(5).await.unwrap();
    assert_eq!(exports[0]["status"], "uploaded");
    assert_eq!(exports[0]["timestamped"], true);
    db.cleanup().await.unwrap();
}
