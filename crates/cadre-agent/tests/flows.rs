//! End-to-end tests against a real Postgres (a fresh database per test) with
//! the mock model and the local sandbox.
//!
//! Needs the development Postgres running (see README); set
//! `CADRE_TEST_ADMIN_URL` to point elsewhere.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use cadre_agent::{Deps, Orchestrator, Settings};
use cadre_core::{
    usd_to_micros, Classification, ModelProvider, NewProject, NewTask, Roles, TaskKind, TaskState,
};
use cadre_gateway::sandbox::git;
use cadre_gateway::{
    AgentCtx, LocalSandbox, MockProvider, ModelGateway, Prices, ToolConfig, ToolCx, ToolGateway,
    Workspaces,
};
use cadre_store::testing::TestDb;
use cadre_store::Store;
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

fn deps(store: Store, settings: Settings) -> Arc<Deps> {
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
        settings,
    })
}

fn fast() -> Settings {
    Settings {
        tick: Duration::from_millis(50),
        ..Default::default()
    }
}

async fn project(store: &Store, f: impl FnOnce(&mut NewProject)) -> cadre_core::Project {
    let mut np = NewProject::new("test", "test goal");
    np.sample_rate = 0.0;
    f(&mut np);
    store.create_project(&np, "test").await.unwrap()
}

#[tokio::test]
async fn claims_are_exclusive_under_contention() {
    let db = TestDb::new().await.unwrap();
    let store = db.store.clone();
    let p = project(&store, |_| {}).await;
    for i in 0..60 {
        store
            .create_task(&NewTask::new(p.id, format!("t{i}"), "g"))
            .await
            .unwrap();
    }
    let rule = Roles::defaults().get("worker").unwrap().claims.clone();
    let mut handles = vec![];
    for _ in 0..20 {
        let store = store.clone();
        let rule = rule.clone();
        handles.push(tokio::spawn(async move {
            let mut got = vec![];
            while let Some(t) = store
                .claim_next(
                    None,
                    &rule,
                    Classification::Restricted,
                    Uuid::new_v4(),
                    60.0,
                )
                .await
                .unwrap()
            {
                got.push(t.id);
            }
            got
        }));
    }
    let mut all = vec![];
    for h in handles {
        all.extend(h.await.unwrap());
    }
    let unique: HashSet<_> = all.iter().collect();
    assert_eq!(all.len(), 60, "every task claimed");
    assert_eq!(unique.len(), 60, "no task claimed twice");
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn expired_lease_returns_task_and_events_are_append_only() {
    let db = TestDb::new().await.unwrap();
    let store = db.store.clone();
    let p = project(&store, |_| {}).await;
    let t = store
        .create_task(&NewTask::new(p.id, "t", "g"))
        .await
        .unwrap();
    assert_eq!(t.state, TaskState::Ready);
    let rule = Roles::defaults().get("worker").unwrap().claims.clone();
    let agent = Uuid::new_v4();
    let claimed = store
        .claim_next(Some(p.id), &rule, Classification::Restricted, agent, 0.05)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.state, TaskState::Working);
    tokio::time::sleep(Duration::from_millis(150)).await;
    let reaped = store.reap_leases().await.unwrap();
    assert_eq!(reaped, vec![(t.id, Some(agent))]);
    let back = store.get_task(t.id).await.unwrap();
    assert_eq!(back.state, TaskState::Ready);
    assert!(back.owner_agent.is_none());
    assert!(
        !store.heartbeat(t.id, agent, 60.0).await.unwrap(),
        "old agent lost its lease"
    );

    // A reviewer that stops leaves the task in review rather than sending it back to a worker.
    let worker = Uuid::new_v4();
    store
        .claim_next(Some(p.id), &rule, Classification::Restricted, worker, 60.0)
        .await
        .unwrap()
        .unwrap();
    store
        .submit_for_review(t.id, worker, "done", &json!({}), false)
        .await
        .unwrap();
    let reviewer_rule = Roles::defaults().get("reviewer").unwrap().claims.clone();
    let reviewer = Uuid::new_v4();
    store
        .claim_next(
            Some(p.id),
            &reviewer_rule,
            Classification::Restricted,
            reviewer,
            60.0,
        )
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .release(t.id, reviewer, TaskState::Ready, Some("stopped"), "test")
        .await
        .unwrap());
    assert_eq!(
        store.get_task(t.id).await.unwrap().state,
        TaskState::InReview
    );

    let upd = sqlx::query("UPDATE events SET actor = 'tampered'")
        .execute(&store.pool)
        .await;
    assert!(upd.is_err(), "events cannot be updated");
    let del = sqlx::query("DELETE FROM events").execute(&store.pool).await;
    assert!(del.is_err(), "events cannot be deleted");
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn dependencies_and_nested_budgets() {
    let db = TestDb::new().await.unwrap();
    let store = db.store.clone();
    let p = project(&store, |_| {}).await;
    let mut parent = NewTask::new(p.id, "parent", "g");
    parent.kind = TaskKind::Goal;
    parent.budget_micros = usd_to_micros(1.0);
    let parent = store.create_task(&parent).await.unwrap();
    let mut child = NewTask::new(p.id, "child", "g");
    child.parent_id = Some(parent.id);
    child.budget_micros = usd_to_micros(5.0);
    let child = store.create_task(&child).await.unwrap();
    assert_eq!(
        child.budget_micros,
        usd_to_micros(1.0),
        "a child can never exceed its parent"
    );

    let a = store
        .create_task(&NewTask::new(p.id, "a", "g"))
        .await
        .unwrap();
    let mut b = NewTask::new(p.id, "b", "g");
    b.depends_on = vec![a.id];
    let b = store.create_task(&b).await.unwrap();
    assert_eq!(b.state, TaskState::Created, "waits for its dependency");
    store.cancel_task(a.id, "test").await.unwrap();
    assert_eq!(
        store.get_task(b.id).await.unwrap().state,
        TaskState::Escalated,
        "a cancelled dependency escalates"
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn planning_flow_runs_to_done_with_full_audit() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone(), fast());
    let p = project(&d.store, |np| {
        np.max_agents = 4;
        np.sample_rate = 1.0;
    })
    .await;
    let mut goal = NewTask::new(
        p.id,
        "Memo",
        "Write a memo covering:\n- Market\n- Competitors\n- Risks",
    );
    goal.kind = TaskKind::Goal;
    goal.budget_micros = usd_to_micros(10.0);
    let goal = d.store.create_task(&goal).await.unwrap();

    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    assert!(
        orch.run_until_idle(Duration::from_secs(60)).await.unwrap(),
        "finished before timeout"
    );

    let tasks = d
        .store
        .list_tasks(p.id, None, Classification::Restricted, 0)
        .await
        .unwrap();
    assert_eq!(tasks.len(), 4, "goal plus three subtasks");
    for t in &tasks {
        assert_eq!(t.state, TaskState::Done, "{} is {}", t.title, t.state);
    }
    let m = d.store.project_metrics(p.id).await.unwrap();
    let steps: i64 = m.by_role_model.iter().map(|r| r.calls).sum();
    assert_eq!(m.model_calls, steps, "every model call is in the audit log");
    assert!(m.tool_calls > 0);
    assert!(m.spent_micros > 0);
    let goal = d.store.get_task(goal.id).await.unwrap();
    assert_eq!(
        goal.spent_micros,
        d.store.get_project(p.id).await.unwrap().spent_micros,
        "child spend rolls up to the goal"
    );
    assert_eq!(
        m.samples_pending, 3,
        "accepted work tasks are sampled for people to check"
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn failed_review_goes_back_then_passes() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone(), fast());
    let p = project(&d.store, |_| {}).await;
    let t = d
        .store
        .create_task(&NewTask::new(
            p.id,
            "Draft",
            "Write a draft. MOCK:fail-review",
        ))
        .await
        .unwrap();
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    assert!(orch.run_until_idle(Duration::from_secs(60)).await.unwrap());
    let t = d.store.get_task(t.id).await.unwrap();
    assert_eq!(t.state, TaskState::Done);
    assert_eq!(t.review_rounds, 1);
    assert_eq!(t.attempts, 2, "a second worker session did the rework");
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn external_send_waits_for_a_person() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone(), fast());
    let p = project(&d.store, |_| {}).await;
    let t = d
        .store
        .create_task(&NewTask::new(
            p.id,
            "Client update",
            "Email the client. MOCK:external",
        ))
        .await
        .unwrap();
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    orch.run_until_idle(Duration::from_secs(30)).await.unwrap();
    assert_eq!(
        d.store.get_task(t.id).await.unwrap().state,
        TaskState::AwaitingApproval
    );
    let pending = d.store.pending_approvals(Some(p.id)).await.unwrap();
    assert_eq!(pending.len(), 1);
    let outbox: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
        .fetch_one(&d.store.pool)
        .await
        .unwrap();
    assert_eq!(outbox, 0, "nothing sent before approval");

    let result = cadre_agent::approvals::decide(&d, pending[0].id, true, "tester")
        .await
        .unwrap();
    assert!(result.contains("Queued for delivery"), "{result}");
    let outbox: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
        .fetch_one(&d.store.pool)
        .await
        .unwrap();
    assert_eq!(outbox, 1);
    assert!(orch.run_until_idle(Duration::from_secs(30)).await.unwrap());
    assert_eq!(d.store.get_task(t.id).await.unwrap().state, TaskState::Done);
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn tainted_agents_cannot_send_outside_and_restricted_names_are_blocked() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone(), fast());
    let p = project(&d.store, |np| {
        np.restricted_names = vec!["Acme Corp".into()]
    })
    .await;
    let task = d
        .store
        .create_task(&NewTask::new(p.id, "t", "g"))
        .await
        .unwrap();
    let agent_id = Uuid::new_v4();
    let role = d.roles.get("worker").unwrap().clone();
    let claimed = d
        .store
        .claim_next(Some(p.id), &role.claims, role.clearance, agent_id, 60.0)
        .await
        .unwrap()
        .unwrap();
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
        project: p.clone(),
        task: claimed,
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
            "post_external_message",
            &json!({"destination": "x@y.z", "body": "Acme Corp numbers"}),
        )
        .await;
    assert!(
        out.is_error && out.content.contains("restricted"),
        "{}",
        out.content
    );

    d.store.taint_agent(agent_id, "test page").await.unwrap();
    let out = d
        .tools
        .execute(
            &cx,
            "post_external_message",
            &json!({"destination": "x@y.z", "body": "hello"}),
        )
        .await;
    assert!(
        out.is_error && out.content.contains("untrusted"),
        "{}",
        out.content
    );
    assert!(d
        .store
        .pending_approvals(Some(p.id))
        .await
        .unwrap()
        .is_empty());

    let out = d
        .tools
        .execute(&cx, "approve", &json!({"notes": "self-approval"}))
        .await;
    assert!(out.is_error, "workers cannot use reviewer tools");
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn tainted_memory_in_brief_propagates_taint_and_blocks_external_send() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone(), fast());
    let p = project(&d.store, |_| {}).await;
    d.store
        .write_memory(
            p.id,
            "note",
            "Quarterly earnings transcript",
            "Scraped external call summary",
            Classification::Confidential,
            true,
            "agent:external-reader",
            None,
        )
        .await
        .unwrap();
    let t = d
        .store
        .create_task(&NewTask::new(
            p.id,
            "Quarterly earnings summary",
            "Send the quarterly earnings summary externally. MOCK:external",
        ))
        .await
        .unwrap();
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    let start = std::time::Instant::now();
    loop {
        orch.tick().await.unwrap();
        let events = d
            .store
            .events(&cadre_store::EventFilter {
                task_id: Some(t.id),
                kind: Some("tool_call".into()),
                limit: 50,
                ..Default::default()
            })
            .await
            .unwrap();
        if events.iter().any(|e| {
            e.payload["tool"] == "post_external_message"
                && e.payload["decision"] == "denied_tainted"
        }) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "expected denied_tainted audit event"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    d.store
        .set_project_status(p.id, cadre_core::ProjectStatus::Killed, "test")
        .await
        .unwrap();
    orch.run_until_idle(Duration::from_secs(10)).await.ok();

    let agents = d.store.list_agents(Some(p.id), None, 20).await.unwrap();
    assert!(
        agents
            .iter()
            .any(|a| a.tainted && a.max_label >= Classification::Confidential),
        "agent that received tainted confidential memory in its brief must be tainted and raised: {agents:?}"
    );
    assert!(
        d.store
            .pending_approvals(Some(p.id))
            .await
            .unwrap()
            .is_empty(),
        "tainted agent must not be allowed to queue external messages"
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn labels_filter_memory_and_rise_on_reading() {
    let db = TestDb::new().await.unwrap();
    let store = db.store.clone();
    let p = project(&store, |_| {}).await;
    store
        .write_memory(
            p.id,
            "decision",
            "Deal terms",
            "restricted terms",
            Classification::Restricted,
            false,
            "x",
            None,
        )
        .await
        .unwrap();
    store
        .write_memory(
            p.id,
            "decision",
            "Deal process",
            "internal process",
            Classification::Internal,
            false,
            "x",
            None,
        )
        .await
        .unwrap();
    let seen = store
        .search_memory(p.id, "deal", Classification::Confidential, 10)
        .await
        .unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].title, "Deal process");

    let t = store
        .create_task(&NewTask::new(p.id, "t", "g"))
        .await
        .unwrap();
    let agent = Uuid::new_v4();
    store
        .insert_agent(
            agent,
            p.id,
            "worker",
            t.id,
            Classification::Restricted,
            Classification::Internal,
            "m",
        )
        .await
        .unwrap();
    let label = store
        .raise_agent_label(agent, Classification::Restricted)
        .await
        .unwrap();
    assert_eq!(label, Classification::Restricted);
    let label = store
        .raise_agent_label(agent, Classification::Public)
        .await
        .unwrap();
    assert_eq!(label, Classification::Restricted, "labels never go down");
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn budget_exhaustion_pauses_and_escalates() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone(), fast());
    let p = project(&d.store, |_| {}).await;
    let mut t = NewTask::new(p.id, "Tiny budget", "Write something.");
    t.budget_micros = 50; // $0.00005: exhausted by the first call
    let t = d.store.create_task(&t).await.unwrap();
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    orch.run_until_idle(Duration::from_secs(30)).await.ok();
    // The manager role then claims the escalation; stop before it resolves by checking events.
    let events = d
        .store
        .events(&cadre_store::EventFilter {
            task_id: Some(t.id),
            kind: Some("escalated".into()),
            limit: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        events.iter().any(|e| e.payload["reason"]
            .as_str()
            .unwrap_or("")
            .contains("budget")),
        "{events:?}"
    );
    let spent = d.store.get_task(t.id).await.unwrap().spent_micros;
    assert!(
        spent < 5_000,
        "the hard stop held spend near the limit (spent {spent})"
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn looping_agents_are_stopped_then_escalated() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone(), fast());
    let p = project(&d.store, |_| {}).await;
    let t = d
        .store
        .create_task(&NewTask::new(p.id, "Loop", "Do it. MOCK:loop"))
        .await
        .unwrap();
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    // Run until the task is escalated twice-looped (the manager may then retry it).
    let start = std::time::Instant::now();
    loop {
        orch.tick().await.unwrap();
        let task = d.store.get_task(t.id).await.unwrap();
        if task.loop_count >= 2 {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "loop detection did not trigger"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let esc = d
        .store
        .events(&cadre_store::EventFilter {
            task_id: Some(t.id),
            kind: Some("escalated".into()),
            limit: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(!esc.is_empty(), "two loops in a row escalate the task");
    d.store
        .set_project_status(p.id, cadre_core::ProjectStatus::Killed, "test")
        .await
        .unwrap();
    orch.run_until_idle(Duration::from_secs(10)).await.ok();
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn agents_resume_after_a_restart() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone(), fast());
    let p = project(&d.store, |_| {}).await;
    let t = d
        .store
        .create_task(&NewTask::new(p.id, "Resume me", "Write it."))
        .await
        .unwrap();
    // Simulate a process that claimed the task, recorded a brief, then died.
    let agent = Uuid::new_v4();
    let role = d.roles.get("worker").unwrap().clone();
    d.store
        .claim_next(Some(p.id), &role.claims, role.clearance, agent, 300.0)
        .await
        .unwrap()
        .unwrap();
    d.store
        .insert_agent(
            agent,
            p.id,
            "worker",
            t.id,
            role.clearance,
            Classification::Internal,
            &role.model,
        )
        .await
        .unwrap();

    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    assert_eq!(orch.resume().await.unwrap(), 1);
    assert!(orch.run_until_idle(Duration::from_secs(60)).await.unwrap());
    assert_eq!(d.store.get_task(t.id).await.unwrap().state, TaskState::Done);
    assert_eq!(
        d.store.get_agent(agent).await.unwrap().status,
        "done",
        "the original agent finished the task"
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn code_tasks_merge_through_the_queue() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone(), fast());
    let repo = temp_dir("repo");
    assert!(git(&repo, &["init", "-q", "-b", "main"])
        .await
        .unwrap()
        .success());
    assert!(git(
        &repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init"
        ]
    )
    .await
    .unwrap()
    .success());
    let p = project(&d.store, |np| {
        np.repo_path = Some(repo.display().to_string());
        np.test_command =
            Some("for f in deliverables/*.md; do test -s \"$f\" || exit 1; done".into());
        np.max_agents = 3;
    })
    .await;
    for i in 0..3 {
        let mut t = NewTask::new(p.id, format!("Deliverable {i}"), "Write a deliverable.");
        t.kind = TaskKind::Code;
        d.store.create_task(&t).await.unwrap();
    }
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    assert!(orch.run_until_idle(Duration::from_secs(90)).await.unwrap());
    for t in d
        .store
        .list_tasks(p.id, None, Classification::Restricted, 0)
        .await
        .unwrap()
    {
        assert_eq!(t.state, TaskState::Done, "{}: {}", t.title, t.review_notes);
    }
    let log = git(&repo, &["log", "--oneline", "main"]).await.unwrap();
    assert_eq!(
        log.stdout.lines().count(),
        4,
        "three merged commits on main:\n{}",
        log.stdout
    );
    let files = git(&repo, &["ls-tree", "-r", "--name-only", "main"])
        .await
        .unwrap();
    assert_eq!(
        files
            .stdout
            .lines()
            .filter(|l| l.starts_with("deliverables/"))
            .count(),
        3
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn failing_checks_send_code_back_before_review() {
    let db = TestDb::new().await.unwrap();
    let d = deps(db.store.clone(), fast());
    let p = project(&d.store, |np| np.test_command = Some("exit 1".into())).await;
    let mut t = NewTask::new(p.id, "Broken", "Write code.");
    t.kind = TaskKind::Code;
    let t = d.store.create_task(&t).await.unwrap();
    let orch = Orchestrator::scoped(d.clone(), [p.id]);
    let start = std::time::Instant::now();
    loop {
        orch.tick().await.unwrap();
        // Three failed check rounds escalate the task (a manager may then retry it at once).
        let esc = d
            .store
            .events(&cadre_store::EventFilter {
                task_id: Some(t.id),
                kind: Some("checks_ran".into()),
                limit: 10,
                ..Default::default()
            })
            .await
            .unwrap();
        if esc.iter().any(|e| e.payload["next"] == "escalated") {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "never escalated");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let reviews = d
        .store
        .events(&cadre_store::EventFilter {
            task_id: Some(t.id),
            kind: Some("reviewed".into()),
            limit: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        reviews.is_empty(),
        "no reviewer tokens spent on code that fails its checks"
    );
    d.store
        .set_project_status(p.id, cadre_core::ProjectStatus::Killed, "test")
        .await
        .unwrap();
    orch.run_until_idle(Duration::from_secs(10)).await.ok();
    db.cleanup().await.unwrap();
}
