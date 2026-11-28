//! `cadre loadtest`: exercise the plumbing (claims, leases, steps, events,
//! scheduling) with many mock agents and a no-op sandbox. It measures the
//! platform, not the model: tokens cost nothing here.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use async_trait::async_trait;
use cadre_agent::{Deps, Orchestrator, Settings};
use cadre_core::{usd_to_micros, NewProject, NewTask};
use cadre_gateway::{ExecOutput, Sandbox, SandboxProvider};
use clap::Args;

use crate::config::{self, Overrides};

#[derive(Args)]
pub struct LoadArgs {
    /// Concurrent agents.
    #[arg(long, default_value_t = 200)]
    agents: usize,
    /// Tasks to create.
    #[arg(long, default_value_t = 1000)]
    tasks: usize,
    /// Mock model latency per call.
    #[arg(long, default_value_t = 200)]
    latency_ms: u64,
    #[arg(long, default_value_t = 600)]
    timeout_secs: u64,
    /// Database connections for this process.
    #[arg(long, default_value_t = 60)]
    pool: u32,
}

struct NullSandbox;
struct NullSession;

#[async_trait]
impl SandboxProvider for NullSandbox {
    fn name(&self) -> &str {
        "null"
    }
    async fn open(&self, _workspace: &Path) -> Result<Box<dyn Sandbox>> {
        Ok(Box::new(NullSession))
    }
}

#[async_trait]
impl Sandbox for NullSession {
    async fn exec(&self, _command: &str, _timeout: Duration) -> Result<ExecOutput> {
        Ok(ExecOutput {
            status: 0,
            stdout: "ok\n".into(),
            stderr: String::new(),
            timed_out: false,
        })
    }
    async fn close(&self) -> Result<()> {
        Ok(())
    }
}

pub async fn run(a: LoadArgs) -> Result<()> {
    let settings = Settings {
        tick: Duration::from_millis(100),
        global_max_agents: a.agents,
        ..Default::default()
    };
    let base = config::build(&Overrides {
        model: Some("mock".into()),
        sandbox: Some("local".into()),
        mock_latency: Some(Duration::from_millis(a.latency_ms)),
        settings: Some(settings.clone()),
        pool_size: Some(a.pool),
    })
    .await?;
    let base = Arc::try_unwrap(base).map_err(|_| anyhow::anyhow!("deps still shared"))?;
    let deps = Arc::new(Deps {
        sandboxes: Arc::new(NullSandbox),
        ..base
    });
    let store = &deps.store;

    let mut np = NewProject::new(format!("Load test {} agents", a.agents), "load test");
    np.max_agents = a.agents as i32;
    np.max_agents_cap = a.agents as i32;
    np.budget_micros = usd_to_micros(1_000_000.0);
    np.sample_rate = 0.0;
    let project = store.create_project(&np, "loadtest").await?;

    let t0 = Instant::now();
    for i in 0..a.tasks {
        let mut t = NewTask::new(project.id, format!("Load task {i}"), "Write a deliverable.");
        t.budget_micros = usd_to_micros(10.0);
        store.create_task(&t).await?;
    }
    println!(
        "created {} tasks in {}",
        a.tasks,
        crate::fmt_secs(t0.elapsed())
    );

    let orch = Orchestrator::scoped(deps.clone(), [project.id]);
    let start = Instant::now();
    let mut peak = 0usize;
    let mut last_print = Instant::now();
    loop {
        let r = orch.tick().await?;
        peak = peak.max(r.running);
        if last_print.elapsed() > Duration::from_secs(5) {
            let counts = store.count_by_state(project.id).await?;
            println!(
                "{:>6.1}s running {:>5}  {:?}",
                start.elapsed().as_secs_f64(),
                r.running,
                counts
            );
            last_print = Instant::now();
        }
        if !orch.has_active_work().await? || start.elapsed() > Duration::from_secs(a.timeout_secs) {
            break;
        }
        tokio::time::sleep(settings.tick).await;
    }
    let elapsed = start.elapsed();
    let m = store.project_metrics(project.id).await?;
    let done = m.tasks_by_state.get("done").copied().unwrap_or(0);
    println!("\nagents (peak concurrent): {peak}");
    println!(
        "tasks done: {done} / {}   in {}   → {:.1} tasks/s",
        a.tasks,
        crate::fmt_secs(elapsed),
        done as f64 / elapsed.as_secs_f64()
    );
    println!(
        "model calls: {}   tool calls: {}   events: {}",
        m.model_calls, m.tool_calls, m.events
    );
    println!(
        "{:.0} model calls/s, {:.0} events/s",
        m.model_calls as f64 / elapsed.as_secs_f64(),
        m.events as f64 / elapsed.as_secs_f64()
    );
    println!("states: {:?}", m.tasks_by_state);
    Ok(())
}
