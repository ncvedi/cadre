//! Phase 5 document intelligence against a real Postgres with the mock model:
//! layout ingestion with cell-level citations, hybrid retrieval (pgvector and
//! the exact fallback), filing redlines that raise signals, transcripts, and
//! research matrices fanned out to agents.

use std::path::PathBuf;
use std::sync::Arc;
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
use cadre_store::{NewEntity, NewMatrixColumn, NewMatrixRow, NewSource, NewTrigger, Store};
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
    let mut np = NewProject::new("documents test", "test goal");
    np.sample_rate = 0.0;
    store.create_project(&np, "test").await.unwrap()
}

async fn agent_on(d: &Deps, p: &cadre_core::Project, role_name: &str) -> AgentCtx {
    let mut nt = NewTask::new(p.id, "t", "g");
    nt.kind = TaskKind::Analysis;
    let task = d.store.create_task(&nt).await.unwrap();
    let agent_id = Uuid::new_v4();
    let role = d.roles.get(role_name).unwrap().clone();
    d.store
        .insert_agent(
            agent_id,
            p.id,
            role_name,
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

fn first_uuid(s: &str) -> Uuid {
    s.split(|c: char| !(c.is_ascii_hexdigit() || c == '-'))
        .find_map(|w| Uuid::parse_str(w).ok())
        .unwrap_or_else(|| panic!("no id in {s}"))
}

#[tokio::test]
async fn pdf_claims_cite_page_and_table_cell() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    let e = d.tool_config.embedder.as_ref();
    let pdf = cadre_gateway::pdf::sample_pdf();
    let (sid, new, doc) = store_document(
        &d.store,
        e,
        meta(Some(p.id), "filing", "Acme annual report", None),
        &RawDoc::Pdf(pdf),
    )
    .await
    .unwrap();
    assert!(new);
    assert_eq!(doc.pages, 2);
    let src = d.store.get_source(sid).await.unwrap();
    assert!(src.content.contains("Data center | 1,250 | 890"));
    assert!(!d
        .store
        .source_segments(sid, Some(2))
        .await
        .unwrap()
        .is_empty());

    let ctx = agent_on(&d, &p, "worker").await;
    let c = cx(&d, &ctx);
    let out = d
        .tools
        .execute(&c, "record_claim", &json!({"statement": "FY2026 data center revenue was 1,250", "metric": "segment_revenue",
            "value": 1250, "source_id": sid, "quote": "Data center | 1,250"}))
        .await;
    assert!(!out.is_error, "{}", out.content);
    let claim = d.store.get_claim(first_uuid(&out.content)).await.unwrap();
    assert_eq!(claim.page, Some(2));
    let seg = d
        .store
        .get_segment(claim.segment_id.unwrap())
        .await
        .unwrap();
    assert_eq!(seg.kind, "table_cell");
    assert_eq!((seg.table_no, seg.row_no), (Some(1), Some(1)));
    assert!(seg.bbox.is_some(), "PDF cells carry bounding boxes");

    // The reader's payload highlights the exact original text.
    let cit = d.store.claim_citation(claim.id, 200).await.unwrap();
    let text = cit["text"].as_str().unwrap();
    let h = cit["highlight"].as_array().unwrap();
    let (a, b) = (
        h[0].as_u64().unwrap() as usize,
        h[1].as_u64().unwrap() as usize,
    );
    let shown: String = text.chars().skip(a).take(b - a).collect();
    assert_eq!(shown, "Data center | 1,250");
    assert_eq!(cit["segment"]["page"], 2);
    assert!(!cit["page_segments"].as_array().unwrap().is_empty());

    // read_table lists the table with coordinates.
    let out = d
        .tools
        .execute(&c, "read_table", &json!({"source_id": sid, "table": 1}))
        .await;
    assert!(
        out.content.contains("r1: [c0] Data center | [c1] 1,250"),
        "{}",
        out.content
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn hybrid_search_finds_synonyms_with_and_without_pgvector() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    let e = d.tool_config.embedder.as_ref();
    let capex = "Liquidity. Purchases of property and equipment were $3.1 billion, primarily for new fabrication capacity.";
    let other = "Legal proceedings. The company is party to ordinary-course litigation and does not expect material losses.";
    let lit = "Capital expenditures in the industry are discussed by analysts but this note concerns litigation reserves.";
    for (t, body) in [
        ("Acme 10-K liquidity", capex),
        ("Acme 10-K legal", other),
        ("Industry note", lit),
    ] {
        store_document(
            &d.store,
            e,
            meta(Some(p.id), "filing", t, None),
            &RawDoc::Text(body.into()),
        )
        .await
        .unwrap();
    }
    let q = "capex on property and equipment";
    let qv = cadre_gateway::ingest::embed_query(e, q).await.unwrap();
    for pass in ["pgvector", "exact"] {
        if pass == "exact" {
            sqlx::query("DROP EXTENSION IF EXISTS vector CASCADE")
                .execute(&d.store.pool)
                .await
                .unwrap();
            assert!(!d.store.has_pgvector().await.unwrap());
        } else if !d.store.has_pgvector().await.unwrap() {
            eprintln!("pgvector not installed; skipping the ANN pass");
            continue;
        }
        let hits = d
            .store
            .hybrid_search_sources(p.id, q, e.model(), &qv, Classification::Restricted, None, 5)
            .await
            .unwrap();
        assert_eq!(
            hits[0].title,
            "Acme 10-K liquidity",
            "{pass}: {:?}",
            hits.iter()
                .map(|h| (&h.title, h.fts_rank, h.vector_rank))
                .collect::<Vec<_>>()
        );
        assert!(hits[0].vector_rank.is_some());
    }
    // Through the tool: match provenance is shown.
    let ctx = agent_on(&d, &p, "worker").await;
    let out = d
        .tools
        .execute(
            &cx(&d, &ctx),
            "search_sources",
            &json!({"query": "capital expenditures"}),
        )
        .await;
    assert!(
        out.content.contains("Acme 10-K liquidity") && out.content.contains("match="),
        "{}",
        out.content
    );
    db.cleanup().await.unwrap();
}

const Q2: &str = "<html><body><p>ITEM 1A. RISK FACTORS</p><p>We depend on a single foundry for wafers. Our largest customer accounted for 12% of revenue in fiscal 2025.</p>\
<p>ITEM 9A. CONTROLS AND PROCEDURES</p><p>Our disclosure controls and procedures were effective.</p></body></html>";
const Q3: &str = "<html><body><p>ITEM 1A. RISK FACTORS</p><p>We depend on a single foundry for wafers. Our largest customer accounted for 21% of revenue in fiscal 2026. \
New export control rules could restrict our shipments.</p><p>ITEM 9A. CONTROLS AND PROCEDURES</p><p>We identified a material weakness in our internal control over financial reporting.</p></body></html>";

#[tokio::test]
async fn redline_raises_signal_that_fires_a_trigger() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    let ent = d
        .store
        .upsert_entity(
            &NewEntity {
                kind: "issuer".into(),
                name: "Acme Semi".into(),
                ticker: Some("ACME".into()),
                ..Default::default()
            },
            "test",
        )
        .await
        .unwrap();
    d.store
        .create_trigger(
            p.id,
            &NewTrigger {
                name: "Redline review".into(),
                signal_kind: Some("filing_redline".into()),
                filter: json!({}),
                template: serde_json::from_value(json!({"title": "Review material filing changes", "goal": "Assess the redline.", "kind": "analysis"})).unwrap(),
                cooldown_secs: 0.0,
                schedule_secs: None,
            },
            "test",
        )
        .await
        .unwrap();
    let e = d.tool_config.embedder.as_ref();
    let mut m2 = meta(None, "filing", "10-Q 2026-05-01", Some(ent.id));
    m2.published_at = Some(chrono::Utc::now() - chrono::Duration::days(90));
    let (a, _, _) = store_document(&d.store, e, m2, &RawDoc::Html(Q2.into()))
        .await
        .unwrap();
    let mut m3 = meta(None, "filing", "10-Q 2026-08-01", Some(ent.id));
    m3.published_at = Some(chrono::Utc::now());
    let (b, _, _) = store_document(&d.store, e, m3, &RawDoc::Html(Q3.into()))
        .await
        .unwrap();
    assert_eq!(d.store.previous_filing(b).await.unwrap(), Some(a));

    let ctx = agent_on(&d, &p, "worker").await;
    let out = d
        .tools
        .execute(&cx(&d, &ctx), "compare_filings", &json!({"current": b}))
        .await;
    assert!(!out.is_error, "{}", out.content);
    assert!(out.content.contains("material weakness"), "{}", out.content);
    assert!(out.content.contains("[-12%-] {+21%+}"), "{}", out.content);
    assert!(out.content.contains("Signal"), "{}", out.content);
    let reds = d.store.list_redlines(Some(ent.id), 10).await.unwrap();
    assert_eq!(reds.len(), 1);
    assert!(reds[0]["material"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m == "controls"));
    let tasks = d
        .store
        .list_tasks(p.id, None, Classification::Restricted, 100)
        .await
        .unwrap();
    assert!(
        tasks
            .iter()
            .any(|t| t.title == "Review material filing changes"),
        "trigger fired a task"
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn transcript_claims_know_the_speaker() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    let ctx = agent_on(&d, &p, "worker").await;
    let c = cx(&d, &ctx);
    let call = "Corporate Participants\nRaj Patel -- Chief Financial Officer\n\nConference Call Participants\nTom Lee -- Morgan Stanley -- Analyst\n\n\
Prepared Remarks\nRaj Patel\nRevenue was $1,250 million in the quarter.\n\nQuestion-and-Answer Session\nTom Lee\nWhat drove the upside?\n";
    let out = d
        .tools
        .execute(
            &c,
            "add_source",
            &json!({"kind": "transcript", "title": "Acme Q3 call", "content": call}),
        )
        .await;
    assert!(!out.is_error, "{}", out.content);
    let sid = first_uuid(&out.content);
    let out = d
        .tools
        .execute(&c, "record_claim", &json!({"statement": "CFO said revenue was $1,250 million", "metric": "revenue", "value": 1250,
            "unit": "USDm", "source_id": sid, "quote": "Revenue was $1,250 million in the quarter"}))
        .await;
    assert!(!out.is_error, "{}", out.content);
    let claim = d.store.get_claim(first_uuid(&out.content)).await.unwrap();
    let seg = d
        .store
        .get_segment(claim.segment_id.unwrap())
        .await
        .unwrap();
    assert_eq!(seg.kind, "turn");
    assert_eq!(seg.attrs["speaker"], "Raj Patel");
    assert_eq!(seg.attrs["role"], "executive");
    assert_eq!(seg.attrs["section"], "prepared_remarks");
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn matrix_fans_out_and_every_cell_is_a_verified_claim() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone());
    let p = project(&d.store).await;
    let e = d.tool_config.embedder.as_ref();
    let mut rows = vec![];
    for (name, rev, gp) in [("Acme", "1,250", "700"), ("Globex", "980", "410")] {
        let body = format!(
            "{name} third quarter. Revenue of ${rev} million. Gross profit of ${gp} million."
        );
        let (sid, _, _) = store_document(
            &d.store,
            e,
            meta(Some(p.id), "filing", &format!("{name} Q3"), None),
            &RawDoc::Text(body),
        )
        .await
        .unwrap();
        rows.push(NewMatrixRow {
            label: name.into(),
            entity_id: None,
            source_id: Some(sid),
        });
    }
    let cols = vec![
        NewMatrixColumn {
            question: "Quarterly revenue".into(),
            metric: Some("revenue".into()),
            unit: Some("USDm".into()),
            period: None,
        },
        NewMatrixColumn {
            question: "Gross profit".into(),
            metric: Some("gross_profit".into()),
            unit: Some("USDm".into()),
            period: None,
        },
        NewMatrixColumn {
            question: "Employee count".into(),
            metric: Some("headcount".into()),
            unit: None,
            period: None,
        },
    ];
    let m = d
        .store
        .create_matrix(
            p.id,
            "Q3 comps",
            "",
            &rows,
            &cols,
            usd_to_micros(1.0),
            Classification::Internal,
            "test",
        )
        .await
        .unwrap();
    let tasks = d.store.run_matrix(m, false, "test").await.unwrap();
    assert_eq!(tasks.len(), 6);
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    assert!(orch.run_until_idle(Duration::from_secs(90)).await.unwrap());
    for t in &tasks {
        let t = d.store.get_task(*t).await.unwrap();
        assert_eq!(t.state, TaskState::Done, "{}: {}", t.title, t.review_notes);
    }
    let view = d.store.get_matrix(m).await.unwrap();
    let cells = d.store.matrix_cells(m).await.unwrap();
    let filled: Vec<_> = cells.iter().filter(|c| c.status == "filled").collect();
    assert_eq!(filled.len(), 4, "{:#?}", cells);
    assert!(filled
        .iter()
        .all(|c| c.claim_status.as_deref() == Some("verified")));
    let mut values: Vec<f64> = filled.iter().filter_map(|c| c.value).collect();
    values.sort_by(|a, b| a.total_cmp(b));
    assert_eq!(values, vec![410.0, 700.0, 980.0, 1250.0]);
    assert_eq!(cells.iter().filter(|c| c.status == "not_found").count(), 2);
    assert_eq!(view["columns"].as_array().unwrap().len(), 3);
    // Re-running only touches empty or failed cells.
    assert!(d
        .store
        .run_matrix(m, false, "test")
        .await
        .unwrap()
        .is_empty());
    db.cleanup().await.unwrap();
}
