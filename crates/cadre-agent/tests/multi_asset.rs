//! End-to-end Postgres-backed integration tests for Multi-Asset Core Engine,
//! Vertical Packs, Tensor Bitemporal Metrics, Quant Holdout Vault & Trial Registry,
//! Execution Envelopes, Mid-Flight Steering, and TOC/Multi-Asset Gateway Tools.

use cadre_core::multi_asset::ExecutionEnvelope;
use cadre_core::packs::{builtin_packs, find_pack};
use cadre_core::{Classification, NewProject, NewTask, Roles, TaskKind};
use cadre_gateway::{AgentCtx, ToolConfig, ToolCx, ToolGateway};
use cadre_store::testing::TestDb;
use cadre_store::{NewSource, NewTrial};
use chrono::{NaiveDate, Utc};
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
async fn packs_tensor_metrics_trials_holdout_envelopes_and_steering() {
    let db = TestDb::new().await.unwrap();
    let store = &db.store;

    let np = NewProject::new(
        "multi-asset-desk",
        "Run prediction markets, commodities, and credit packs",
    );
    let proj = store.create_project(&np, "test").await.unwrap();

    // 1. Enable Vertical Packs
    assert_eq!(builtin_packs().len(), 11);
    let pm = find_pack("prediction-markets").unwrap();
    let com = find_pack("commodities").unwrap();
    store
        .enable_pack(proj.id, &pm.id, json!({"kelly_multiplier": 0.5}), "pm")
        .await
        .unwrap();
    store
        .enable_pack(proj.id, &com.id, json!({"span_mode": "cme"}), "pm")
        .await
        .unwrap();
    let enabled = store.list_enabled_packs(proj.id).await.unwrap();
    assert_eq!(enabled.len(), 2);

    // 2. Multi-dimensional bitemporal tensor metrics (curves + actual/consensus/house)
    let d = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
    let now = Utc::now();
    store
        .record_tensor_metric(
            None,
            "brent_curve",
            d,
            72.5,
            Some("USD/bbl"),
            "actual",
            json!({"hub": "ICE", "tenor": "M1"}),
            now,
            "poller",
        )
        .await
        .unwrap();
    store
        .record_tensor_metric(
            None,
            "brent_curve",
            d,
            75.8,
            Some("USD/bbl"),
            "actual",
            json!({"hub": "ICE", "tenor": "M6"}),
            now,
            "poller",
        )
        .await
        .unwrap();
    store
        .record_tensor_metric(
            None,
            "brent_curve",
            d,
            74.0,
            Some("USD/bbl"),
            "house",
            json!({"hub": "ICE", "tenor": "M1"}),
            now,
            "analyst",
        )
        .await
        .unwrap();

    let m1_actual = store
        .query_tensor_metrics(
            None,
            "brent_curve",
            Some("actual"),
            Some(json!({"tenor": "M1"})),
            None,
        )
        .await
        .unwrap();
    assert_eq!(m1_actual.len(), 1);
    assert_eq!(m1_actual[0]["value"].as_f64(), Some(72.5));

    // 3. Global Trial Registry + Holdout Data Vault atomic budget
    for i in 0..5 {
        let (_t, rep) = store
            .record_trial(NewTrial {
                project_id: proj.id,
                hypothesis: format!("momentum_variant_{i}"),
                author: "qr".into(),
                git_sha: Some("abc1234".into()),
                data_snapshot_id: Some("snap_2026q4".into()),
                observed_sharpe: 1.4 + (i as f64) * 0.1,
                n_obs: 252,
                skewness: 0.0,
                kurtosis: 3.0,
                p_value: Some(0.02),
                lookahead_clean: true,
                params: json!({"window": 10 + i}),
            })
            .await
            .unwrap();
        assert_eq!(rep.trials, i + 1);
    }

    let v = store
        .configure_holdout_vault(proj.id, "sha256:holdout_2026", 2)
        .await
        .unwrap();
    assert_eq!(v.remaining, 2);
    let q1 = store.consume_holdout_query(proj.id).await.unwrap();
    assert_eq!(q1.remaining, 1);
    let q2 = store.consume_holdout_query(proj.id).await.unwrap();
    assert_eq!(q2.remaining, 0);
    // 3rd query must fail closed!
    assert!(store.consume_holdout_query(proj.id).await.is_err());

    // 4. Policy-bounded Execution Envelope (auto_execute -> cap hit -> tainted denied)
    store
        .upsert_execution_envelope(
            proj.id,
            &ExecutionEnvelope {
                name: "pm_fast".into(),
                asset_class: "prediction_market".into(),
                max_order_usd: 5_000.0,
                max_daily_usd: 8_000.0,
                min_edge_bps: 200.0,
                max_ambiguity_score: 20,
                enabled: true,
                kill_switch: false,
            },
            "pm",
        )
        .await
        .unwrap();
    let d1 = store
        .check_and_charge_envelope(proj.id, "pm_fast", 4_500.0, 350.0, 10, false)
        .await
        .unwrap();
    assert!(d1.auto_execute);
    // Second 4,500 order exceeds 8,000 daily cap -> falls back to awaiting_approval
    let d2 = store
        .check_and_charge_envelope(proj.id, "pm_fast", 4_500.0, 350.0, 10, false)
        .await
        .unwrap();
    assert_eq!(d2.route, "awaiting_approval");
    // Tainted session -> denied outright
    let d3 = store
        .check_and_charge_envelope(proj.id, "pm_fast", 1_000.0, 400.0, 5, true)
        .await
        .unwrap();
    assert_eq!(d3.route, "denied");

    // 5. Catalyst calendar + Prompt canary versioning
    store
        .add_catalyst(
            proj.id,
            "commodity",
            "EIA_CRUDE",
            "EIA Weekly Petroleum Status Report",
            "eia",
            Utc::now(),
            1,
            json!({"consensus_draw_mb": -2.4}),
            "pm",
        )
        .await
        .unwrap();
    assert_eq!(store.list_catalysts(proj.id).await.unwrap().len(), 1);

    let pv = store
        .publish_prompt_version("worker", "v2 superforecaster prompt", 0.10, true, "pm")
        .await
        .unwrap();
    assert_eq!(pv.version, 1);
    assert_eq!(
        store
            .list_prompt_versions(Some("worker"))
            .await
            .unwrap()
            .len(),
        1
    );

    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn toc_navigation_and_multi_asset_tools_run_through_gateway() {
    let db = TestDb::new().await.unwrap();
    let store = &db.store;

    let proj = store
        .create_project(
            &NewProject::new("tool-test", "Verify TOC and multi-asset tools"),
            "test",
        )
        .await
        .unwrap();
    let mut nt = NewTask::new(
        proj.id,
        "Audit filing and rules",
        "Inspect sections and run checks",
    );
    nt.kind = TaskKind::Analysis;
    let task = store.create_task(&nt).await.unwrap();

    let (src_id, _) = store
        .add_source(&NewSource {
            project_id: Some(proj.id),
            kind: "filing".into(),
            title: "Arcadia 10-K".into(),
            url: None,
            publisher: Some("SEC".into()),
            entity_id: None,
            published_at: Some(Utc::now()),
            content: "PART I\nItem 1A. Risk Factors\nSupply concentration in Taiwan poses severe export-control risk.\nItem 7. Management's Discussion and Analysis\nData center revenue grew 85% to $4.2 billion.\n".into(),
            classification: Classification::Public,
            tainted: false,
            license: None,
            added_by: "test".into(),
        })
        .await
        .unwrap();

    let roles = Roles::defaults();
    let worker_role = roles.get("worker").unwrap().clone();
    let agent_id = Uuid::new_v4();
    store
        .insert_agent(
            agent_id,
            proj.id,
            &worker_role.name,
            task.id,
            worker_role.clearance,
            Classification::Public,
            &worker_role.model,
        )
        .await
        .unwrap();

    // Test mid-flight steering push & pop
    store
        .push_agent_steering(agent_id, "nudge", "Exclude SBC from margin calc", "pm")
        .await
        .unwrap();
    let cmds = store.pop_agent_steering(agent_id).await.unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].kind, "nudge");
    assert!(store.pop_agent_steering(agent_id).await.unwrap().is_empty());

    let gw = ToolGateway::builtin();
    let tmp = std::env::temp_dir().join(format!("cadre_ma_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let cfg = ToolConfig::from_env();
    let ctx = AgentCtx {
        agent_id,
        role: worker_role,
        project: proj,
        task,
    };
    let cx = ToolCx {
        store,
        agent: &ctx,
        workspace: Some(&tmp),
        sandbox: None,
        config: &cfg,
    };

    // TOC list_sections -> read_section -> search_within_source
    let secs = gw
        .execute(&cx, "list_sections", &json!({"source_id": src_id}))
        .await;
    assert!(!secs.is_error, "{}", secs.content);
    assert!(secs.content.contains("risk_factors"));

    let mdna = gw
        .execute(
            &cx,
            "read_section",
            &json!({"source_id": src_id, "section_key": "mdna"}),
        )
        .await;
    assert!(!mdna.is_error, "{}", mdna.content);
    assert!(mdna.content.contains("$4.2 billion"));

    let hits = gw
        .execute(
            &cx,
            "search_within_source",
            &json!({"source_id": src_id, "query": "export-control"}),
        )
        .await;
    assert!(!hits.is_error, "{}", hits.content);
    assert!(hits.content.contains("Taiwan"));

    // Multi-asset tools via gateway
    let rule = gw
        .execute(
            &cx,
            "audit_prediction_rule",
            &json!({"rule_text": "Resolves at the sole discretion of widely reported media."}),
        )
        .await;
    assert!(!rule.is_error);
    assert!(rule.content.contains("\"trap\""));

    let cov = gw
        .execute(
            &cx,
            "scan_covenants",
            &json!({"agreement_text": "Permits transfer to Unrestricted Subsidiary and open market purchase."}),
        )
        .await;
    assert!(!cov.is_error);
    assert!(cov.content.contains("j_crew_unsub_leakage"));

    let lint = gw
        .execute(
            &cx,
            "lint_lookahead",
            &json!({"code": "df['x'] = df['close'].shift(-1)"}),
        )
        .await;
    assert!(!lint.is_error);
    assert!(lint.content.contains("negative_shift"));

    let _ = std::fs::remove_dir_all(&tmp);
    db.cleanup().await.unwrap();
}
