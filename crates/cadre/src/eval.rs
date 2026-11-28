//! `cadre eval`: run a fixed task set with known answers and report how much
//! work was accepted, how much was actually correct (by each task's check
//! command), and the cost per correct task. Run it on every change to a model,
//! role prompt or routing rule.
//!
//! Suite file:
//! ```json
//! {"name": "smoke", "tasks": [
//!   {"title": "Fizzbuzz", "goal": "Write fizzbuzz.py ...", "acceptance": "...",
//!    "kind": "code", "check": "python3 fizzbuzz.py | head -3 | tr '\n' ' ' | grep -q '1 2 Fizz'"}
//! ]}
//! ```

use std::time::Duration;

use anyhow::{anyhow, Result};
use cadre_agent::{Orchestrator, Settings};
use cadre_core::{micros_to_usd, usd_to_micros, NewProject, NewTask, TaskKind, TaskState};
use clap::Args;
use serde::Deserialize;

use crate::config::{self, Overrides};

#[derive(Args)]
pub struct EvalArgs {
    /// Path to the suite JSON file.
    #[arg(long)]
    suite: String,
    /// anthropic or mock
    #[arg(long, default_value = "mock")]
    model: String,
    #[arg(long, default_value_t = 4)]
    agents: i32,
    #[arg(long, default_value_t = 1800)]
    timeout_secs: u64,
    /// Write a JSON report (per-task outcome, cost, model calls, timing) here.
    /// Commit reports from live runs under `bench/` so results are on record.
    #[arg(long)]
    report: Option<String>,
}

#[derive(Deserialize)]
struct Suite {
    name: String,
    tasks: Vec<EvalTask>,
}

#[derive(Deserialize)]
struct EvalTask {
    title: String,
    goal: String,
    #[serde(default)]
    acceptance: String,
    #[serde(default)]
    kind: Option<String>,
    /// Shell command run in the task's workspace after it finishes; exit 0 means correct.
    check: String,
    #[serde(default)]
    budget_usd: Option<f64>,
}

pub async fn run(a: EvalArgs) -> Result<()> {
    let suite: Suite = serde_json::from_str(&std::fs::read_to_string(&a.suite)?)?;
    let deps = config::build(&Overrides {
        model: Some(a.model.clone()),
        settings: Some(Settings {
            tick: Duration::from_millis(250),
            ..Default::default()
        }),
        ..Default::default()
    })
    .await?;
    let store = &deps.store;
    let mut np = NewProject::new(format!("Eval: {} ({})", suite.name, a.model), "eval run");
    np.max_agents = a.agents;
    np.sample_rate = 0.0;
    let project = store.create_project(&np, "eval").await?;

    let mut ids = vec![];
    for t in &suite.tasks {
        let mut nt = NewTask::new(project.id, &t.title, &t.goal);
        nt.acceptance = t.acceptance.clone();
        nt.kind = match &t.kind {
            Some(k) => TaskKind::parse(k).ok_or_else(|| anyhow!("unknown kind {k}"))?,
            None => TaskKind::Document,
        };
        nt.budget_micros = usd_to_micros(t.budget_usd.unwrap_or(2.0));
        ids.push(store.create_task(&nt).await?.id);
    }

    let started = std::time::Instant::now();
    let started_at = chrono::Utc::now();
    let orch = Orchestrator::scoped(deps.clone(), [project.id]);
    let idle = orch
        .run_until_idle(Duration::from_secs(a.timeout_secs))
        .await?;

    let mut accepted = 0;
    let mut correct = 0;
    let mut rows = vec![];
    println!(
        "{:<40} {:<16} {:<8} {:>10}",
        "task", "state", "correct", "cost"
    );
    for (id, spec) in ids.iter().zip(&suite.tasks) {
        let task = store.get_task(*id).await?;
        let ok = if task.state == TaskState::Done {
            accepted += 1;
            let ws = deps.workspaces.path(&task);
            let sb = deps.sandboxes.open(&ws).await?;
            let out = sb.exec(&spec.check, Duration::from_secs(120)).await?;
            let _ = sb.close().await;
            out.success()
        } else {
            false
        };
        if ok {
            correct += 1;
        }
        rows.push(serde_json::json!({
            "title": spec.title,
            "task_id": task.id,
            "state": task.state.as_str(),
            "correct": ok,
            "attempts": task.attempts,
            "review_rounds": task.review_rounds,
            "cost_usd": micros_to_usd(task.spent_micros),
        }));
        println!(
            "{:<40} {:<16} {:<8} {:>10}",
            spec.title,
            task.state,
            if ok { "yes" } else { "no" },
            format!("${:.4}", micros_to_usd(task.spent_micros))
        );
    }
    let m = store.project_metrics(project.id).await?;
    let n = suite.tasks.len().max(1);
    if let Some(path) = &a.report {
        let report = serde_json::json!({
            "suite": suite.name,
            "model": a.model,
            "agents": a.agents,
            "started_at": started_at,
            "elapsed_secs": started.elapsed().as_secs_f64(),
            "finished": idle,
            "project_id": project.id,
            "tasks": rows,
            "accepted": accepted,
            "correct": correct,
            "total": suite.tasks.len(),
            "total_cost_usd": micros_to_usd(m.spent_micros),
            "cost_per_correct_usd": if correct > 0 { Some(micros_to_usd(m.spent_micros / correct)) } else { None },
            "reviewer_precision": if accepted > 0 { Some(correct as f64 / accepted as f64) } else { None },
            "metrics": m,
        });
        if let Some(dir) = std::path::Path::new(path).parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        std::fs::write(path, serde_json::to_string_pretty(&report)?)?;
        println!("report written to {path}");
    }
    println!(
        "\nsuite: {}   model: {}   {}",
        suite.name,
        a.model,
        if idle { "" } else { "(timed out)" }
    );
    println!(
        "accepted: {accepted}/{n} ({:.0}%)   correct: {correct}/{n} ({:.0}%)",
        100.0 * accepted as f64 / n as f64,
        100.0 * correct as f64 / n as f64
    );
    println!(
        "total cost: ${:.4}   cost per correct task: {}",
        micros_to_usd(m.spent_micros),
        if correct > 0 {
            format!("${:.4}", micros_to_usd(m.spent_micros / correct))
        } else {
            "-".into()
        }
    );
    println!(
        "reviewer precision (accepted that were correct): {}",
        if accepted > 0 {
            format!("{:.0}%", 100.0 * correct as f64 / accepted as f64)
        } else {
            "-".into()
        }
    );
    Ok(())
}
