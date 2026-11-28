//! `cadre demo`: run a project end to end and check the Phase 0 gate items:
//! every task done through review, every model and tool call in the audit log,
//! spend charged to tasks and project.
//!
//! Two scenarios:
//! - planning (default): a manager splits a goal into subtasks, workers do them,
//!   reviewers check them, the manager closes the goal.
//! - `--code`: code tasks in a fresh git repository go through automated checks,
//!   review and the merge queue onto `main`.

use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use cadre_agent::{Orchestrator, Settings};
use cadre_core::{micros_to_usd, usd_to_micros, NewProject, NewTask, TaskKind};
use cadre_gateway::sandbox::git;
use clap::Args;

use crate::config::{self, Overrides};

#[derive(Args)]
pub struct DemoArgs {
    /// Number of concurrent agents.
    #[arg(long, default_value_t = 5)]
    agents: i32,
    /// Number of subtasks (planning) or code tasks (--code).
    #[arg(long, default_value_t = 4)]
    items: usize,
    /// Run the code scenario: git worktrees, tests and the merge queue.
    #[arg(long)]
    code: bool,
    /// Use the real Claude API instead of the mock model (spends tokens).
    #[arg(long)]
    real: bool,
    #[arg(long, default_value_t = 300)]
    timeout_secs: u64,
}

pub async fn run(a: DemoArgs) -> Result<()> {
    let settings = Settings {
        tick: Duration::from_millis(200),
        ..Default::default()
    };
    let deps = config::build(&Overrides {
        model: Some(if a.real {
            "anthropic".into()
        } else {
            "mock".into()
        }),
        settings: Some(settings),
        ..Default::default()
    })
    .await?;
    let store = &deps.store;
    println!(
        "model: {}   sandbox: {}",
        deps.models.provider_names().join(","),
        deps.sandboxes.name()
    );

    let (project, root_ids) = if a.code {
        let repo = config::data_dir().canonicalize()?.join(format!(
            "demo-repo-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        tokio::fs::create_dir_all(&repo).await?;
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec![
                "-c",
                "user.name=cadre",
                "-c",
                "user.email=cadre@localhost",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "init",
            ],
        ] {
            let out = git(&repo, &args).await?;
            if !out.success() {
                bail!("git failed: {}", out.render(1000));
            }
        }
        let mut np = NewProject::new(
            "Demo: code through the merge queue",
            "Add one deliverable file per task.",
        );
        np.max_agents = a.agents;
        np.repo_path = Some(repo.display().to_string());
        np.test_command =
            Some("for f in deliverables/*.md; do test -s \"$f\" || exit 1; done".into());
        np.sample_rate = 1.0;
        let project = store.create_project(&np, "demo").await?;
        let mut ids = vec![];
        for i in 0..a.items {
            let mut t = NewTask::new(
                project.id,
                format!("Deliverable {}", i + 1),
                format!("Write deliverable number {}.", i + 1),
            );
            t.kind = TaskKind::Code;
            t.acceptance = "A non-empty markdown file under deliverables/.".into();
            ids.push(store.create_task(&t).await?.id);
        }
        (project, ids)
    } else {
        let mut np = NewProject::new("Demo: research memo", "Produce a short research memo.");
        np.max_agents = a.agents;
        np.sample_rate = 1.0;
        let project = store.create_project(&np, "demo").await?;
        let items: Vec<String> = [
            "Market size",
            "Competitors",
            "Pricing",
            "Risks",
            "Regulation",
            "Customers",
            "Channels",
            "Costs",
        ]
        .iter()
        .cycle()
        .take(a.items)
        .enumerate()
        .map(|(i, s)| format!("- {s} ({})", i + 1))
        .collect();
        let mut goal = NewTask::new(
            project.id,
            "Research memo",
            format!("Write a memo covering:\n{}", items.join("\n")),
        );
        goal.kind = TaskKind::Goal;
        goal.budget_micros = usd_to_micros(10.0);
        (project.clone(), vec![store.create_task(&goal).await?.id])
    };

    println!("project {} — running…", project.id);
    let orch = Orchestrator::scoped(deps.clone(), [project.id]);
    let start = Instant::now();
    let idle = orch
        .run_until_idle(Duration::from_secs(a.timeout_secs))
        .await?;
    let elapsed = start.elapsed();

    let m = store.project_metrics(project.id).await?;
    let steps_model: i64 = m.by_role_model.iter().map(|r| r.calls).sum();
    println!(
        "\nfinished in {} ({})",
        crate::fmt_secs(elapsed),
        if idle { "idle" } else { "TIMED OUT" }
    );
    println!("tasks by state: {:?}", m.tasks_by_state);
    println!(
        "agents started: {}   model calls: {} (steps {})   tool calls: {}   events: {}",
        orch.started_total
            .load(std::sync::atomic::Ordering::Relaxed),
        m.model_calls,
        steps_model,
        m.tool_calls,
        m.events
    );
    println!(
        "spend: ${:.4} of ${:.2}   accepted: {}   cost per accepted: {}   cache hit rate: {}",
        micros_to_usd(m.spent_micros),
        micros_to_usd(m.budget_micros),
        m.accepted,
        m.cost_per_accepted_micros
            .map(|c| format!("${:.4}", micros_to_usd(c)))
            .unwrap_or("-".into()),
        m.cache_hit_rate
            .map(|r| format!("{:.0}%", r * 100.0))
            .unwrap_or("-".into()),
    );
    for r in &m.by_role_model {
        println!(
            "  {:<9} {:<18} calls {:>4}  ${:.4}",
            r.role,
            r.model,
            r.calls,
            micros_to_usd(r.cost_micros)
        );
    }

    let all_done = !root_ids.is_empty() && m.tasks_by_state.keys().all(|s| s == "done");
    let audited = m.model_calls == steps_model;
    println!("\ngate checks:");
    println!(
        "  every task done through review ........ {}",
        if all_done { "yes" } else { "NO" }
    );
    println!(
        "  every model call in the audit log ..... {}",
        if audited { "yes" } else { "NO" }
    );
    println!(
        "  spend charged to the project .......... {}",
        if m.spent_micros > 0 { "yes" } else { "NO" }
    );
    if a.code {
        let repo = project.repo_path.clone().unwrap_or_default();
        let log = git(std::path::Path::new(&repo), &["log", "--oneline", "main"]).await?;
        println!(
            "  merged commits on main ................ {}",
            log.stdout.lines().count().saturating_sub(1)
        );
        println!("\nrepository: {repo}");
    }
    println!(
        "\nInspect: cadre task list {}   |   cadre events {}",
        project.id, project.id
    );
    if !(all_done && audited && idle) {
        bail!("demo did not pass its checks");
    }
    Ok(())
}
