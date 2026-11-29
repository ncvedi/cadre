//! `cadre`: run the platform (`cadre serve`), and operate it from the terminal.

mod api;
mod api_deliver;
mod api_docs;
mod api_live;
mod api_multi_asset;
mod config;
mod deliver_cli;
mod demo;
mod docs_cli;
mod enterprise_cli;
mod eval;
mod live_cli;
mod loadtest;
mod ops;
mod server;
mod sso;

use std::time::Duration;

use anyhow::{anyhow, Result};
use cadre_core::{
    micros_to_usd, usd_to_micros, Classification, NewProject, NewTask, ProjectStatus, Roles,
    TaskKind, TaskState,
};
use cadre_store::{EventFilter, Store};
use clap::{Args, Parser, Subcommand};
use uuid::Uuid;

#[derive(Parser)]
#[command(
    name = "cadre",
    version,
    about = "Run and operate a swarm of Claude agents"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create or upgrade the database schema.
    Migrate,
    /// Run the orchestrator and the control room (web UI and API).
    Serve {
        #[arg(long, env = "CADRE_BIND", default_value = "127.0.0.1:7878")]
        bind: String,
    },
    /// Create, list, pause, resume or kill projects.
    #[command(subcommand)]
    Project(ProjectCmd),
    /// Add, list, show, decide, resolve or cancel tasks.
    #[command(subcommand)]
    Task(TaskCmd),
    /// List, approve or reject tool calls held for a person.
    #[command(subcommand)]
    Approvals(ApprovalCmd),
    /// Human spot checks of accepted work.
    #[command(subcommand)]
    Samples(SampleCmd),
    /// Cost per accepted task, confirmed acceptance, spend by role and model.
    Metrics { project: Uuid },
    /// The audit log, newest first.
    Events {
        project: Uuid,
        #[arg(long, default_value_t = 50)]
        limit: i64,
    },
    /// Print the role configuration in use (built-in defaults or CADRE_ROLES).
    Roles,
    /// Run a project end to end with the mock model and print the result.
    Demo(demo::DemoArgs),
    /// Load test the plumbing with many mock agents.
    Loadtest(loadtest::LoadArgs),
    /// Run an eval suite and report accepted and correct rates and cost per correct task.
    Eval(eval::EvalArgs),
    /// Manage operators (per-person tokens, roles, clearances).
    #[command(subcommand)]
    Operator(ops::OperatorCmd),
    /// Wall-cross operators onto projects, end crossings, list them.
    #[command(subcommand)]
    Wall(ops::WallCmd),
    /// Verify or seal the hash-chained audit log.
    #[command(subcommand)]
    Audit(ops::AuditCmd),
    /// Send a signal (filing, transcript, price_move ...) to fire matching triggers.
    Signal {
        kind: String,
        #[arg(long)]
        entity: Option<String>,
        /// JSON payload, e.g. '{"form": "10-Q", "url": "https://..."}'
        #[arg(long)]
        payload: Option<String>,
    },
    /// The morning brief: thesis status, alerts, new verified figures, and what waits on people.
    Brief {
        project: Uuid,
        #[arg(long, default_value_t = 24.0)]
        since_hours: f64,
    },
    /// The risk pack for a book: exposures, margin headroom, liquidity, scenarios, breaches.
    Risk {
        #[arg(default_value = "main")]
        book: String,
    },
    /// Forecast calibration by role and model.
    Calibration {
        #[arg(long)]
        project: Option<Uuid>,
    },
    /// Load SEC XBRL facts for tickers into the metric store (needs CADRE_SEC_USER_AGENT).
    EdgarBackfill {
        /// Tickers, e.g. NVDA MU TSM
        tickers: Vec<String>,
        /// us-gaap concepts (default: revenue, margins, income, EPS, R&D, capex, inventory, cash)
        #[arg(long)]
        concept: Vec<String>,
    },
    /// Document intelligence: ingest, hybrid search, redlines, research matrices.
    #[command(subcommand)]
    Docs(docs_cli::DocCmd),
    /// Live data and harness engineering: pollers, ensembles, red team, batches, backtests, taxonomy, A/B compare.
    #[command(subcommand)]
    Live(live_cli::LiveCmd),
    /// Deliverables and book operations: workbooks, memos, what-if, factor risk, margin, recon, PR settings.
    #[command(subcommand)]
    Deliver(deliver_cli::DeliverCmd),
    /// Pods: separate teams on one cluster, isolated by row-level security.
    #[command(subcommand)]
    Pod(enterprise_cli::PodCmd),
    /// Export the sealed audit chain to write-once storage (S3 Object Lock, GCS, directory).
    #[command(subcommand)]
    Worm(enterprise_cli::WormCmd),
    /// Manage multi-asset Vertical Packs (prediction markets, commodities, credit, quant, etc.).
    #[command(subcommand)]
    Pack(api_multi_asset::PackCmd),
    /// Quant & multi-asset deterministic checkers (lookahead linter, DSR/PBO, rule forensics, covenants).
    #[command(subcommand)]
    Quant(api_multi_asset::QuantCmd),
}

#[derive(Subcommand)]
enum ProjectCmd {
    Create(CreateProject),
    List,
    Pause {
        id: Uuid,
    },
    Resume {
        id: Uuid,
    },
    /// Kill switch: every agent stops at its next step and none start.
    Kill {
        id: Uuid,
    },
}

#[derive(Args)]
struct CreateProject {
    #[arg(long)]
    name: String,
    #[arg(long, default_value = "")]
    goal: String,
    #[arg(long, default_value = "")]
    spec: String,
    #[arg(long, default_value_t = 20.0)]
    budget_usd: f64,
    #[arg(long, default_value_t = 5)]
    max_agents: i32,
    #[arg(long, default_value_t = 20)]
    max_agents_cap: i32,
    /// A git repository; code tasks get worktrees and go through the merge queue.
    #[arg(long)]
    repo: Option<String>,
    #[arg(long, default_value = "main")]
    base: String,
    /// Command that must pass before review and before merge.
    #[arg(long)]
    test_cmd: Option<String>,
    #[arg(long, default_value_t = 0.1)]
    sample_rate: f32,
    /// Names on the restricted list (repeatable).
    #[arg(long)]
    restricted: Vec<String>,
}

#[derive(Subcommand)]
enum TaskCmd {
    Add(AddTask),
    List {
        project: Uuid,
        #[arg(long)]
        state: Option<String>,
    },
    Show {
        id: Uuid,
    },
    /// Decide a task waiting for a person (high-stakes work or a disagreement).
    Decide {
        id: Uuid,
        #[arg(long, conflicts_with = "reject")]
        approve: bool,
        #[arg(long)]
        reject: bool,
        #[arg(long, default_value = "")]
        notes: String,
    },
    /// Resolve an escalated task.
    Resolve {
        id: Uuid,
        #[arg(long, conflicts_with = "cancel")]
        retry: bool,
        #[arg(long)]
        cancel: bool,
        #[arg(long, default_value = "")]
        note: String,
    },
    Cancel {
        id: Uuid,
    },
}

#[derive(Args)]
struct AddTask {
    #[arg(long)]
    project: Uuid,
    #[arg(long)]
    title: String,
    #[arg(long)]
    goal: String,
    #[arg(long, default_value = "")]
    acceptance: String,
    /// goal, workstream, code, analysis, document, action
    #[arg(long, default_value = "document")]
    kind: String,
    #[arg(long, default_value_t = 0)]
    priority: i32,
    #[arg(long, default_value_t = 2.0)]
    budget_usd: f64,
    #[arg(long)]
    parent: Option<Uuid>,
    #[arg(long)]
    depends_on: Vec<Uuid>,
    #[arg(long)]
    high_stakes: bool,
    /// public, internal, confidential, restricted
    #[arg(long, default_value = "internal")]
    classification: String,
}

#[derive(Subcommand)]
enum ApprovalCmd {
    List,
    Approve { id: Uuid },
    Reject { id: Uuid },
}

#[derive(Subcommand)]
enum SampleCmd {
    List,
    Decide {
        task: Uuid,
        #[arg(long, conflicts_with = "disagree")]
        agree: bool,
        #[arg(long)]
        disagree: bool,
        #[arg(long, default_value = "")]
        notes: String,
    },
}

fn operator() -> String {
    std::env::var("CADRE_OPERATOR")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "operator".into())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "cadre=info,cadre_agent=info,warn".into()),
        )
        .with_target(false)
        .init();
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Migrate => {
            config::connect(2).await?;
            println!("Database is up to date.");
        }
        Cmd::Serve { bind } => server::serve(&bind).await?,
        Cmd::Project(c) => project(c).await?,
        Cmd::Task(c) => task(c).await?,
        Cmd::Approvals(c) => approvals(c).await?,
        Cmd::Samples(c) => samples(c).await?,
        Cmd::Metrics { project } => {
            let store = config::connect(4).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&store.project_metrics(project).await?)?
            );
        }
        Cmd::Events { project, limit } => {
            let store = config::connect(4).await?;
            let events = store
                .events(&EventFilter {
                    project_id: Some(project),
                    limit,
                    ..Default::default()
                })
                .await?;
            for e in events.iter().rev() {
                println!(
                    "{} #{:<6} {:<22} {:<46} {}",
                    e.created_at.format("%H:%M:%S"),
                    e.id,
                    e.kind,
                    e.actor,
                    e.payload
                );
            }
        }
        Cmd::Roles => {
            let roles = match std::env::var("CADRE_ROLES") {
                Ok(p) => Roles::from_json_file(p.as_ref()).map_err(|e| anyhow!(e))?,
                Err(_) => Roles::defaults(),
            };
            println!("{}", serde_json::to_string_pretty(&roles)?);
        }
        Cmd::Demo(a) => demo::run(a).await?,
        Cmd::Loadtest(a) => loadtest::run(a).await?,
        Cmd::Eval(a) => eval::run(a).await?,
        Cmd::Operator(c) => ops::operators(c).await?,
        Cmd::Wall(c) => ops::wall(c).await?,
        Cmd::Audit(c) => ops::audit(c).await?,
        Cmd::Signal {
            kind,
            entity,
            payload,
        } => ops::signal(kind, entity, payload).await?,
        Cmd::Brief {
            project,
            since_hours,
        } => ops::brief(project, since_hours).await?,
        Cmd::Risk { book } => ops::risk_pack(book).await?,
        Cmd::Calibration { project } => ops::calibration(project).await?,
        Cmd::EdgarBackfill { tickers, concept } => ops::edgar_backfill(tickers, concept).await?,
        Cmd::Docs(c) => docs_cli::run(c).await?,
        Cmd::Live(c) => live_cli::run(c).await?,
        Cmd::Deliver(c) => deliver_cli::run(c).await?,
        Cmd::Pod(c) => enterprise_cli::pod(c).await?,
        Cmd::Worm(c) => enterprise_cli::worm(c).await?,
        Cmd::Pack(c) => api_multi_asset::run_pack_cmd(c).await?,
        Cmd::Quant(c) => api_multi_asset::run_quant_cmd(c).await?,
    }
    Ok(())
}

async fn project(c: ProjectCmd) -> Result<()> {
    let store = config::connect(4).await?;
    let me = operator();
    match c {
        ProjectCmd::Create(p) => {
            let created = store
                .create_project(
                    &NewProject {
                        name: p.name,
                        goal: p.goal,
                        spec: p.spec,
                        budget_micros: usd_to_micros(p.budget_usd),
                        max_agents: p.max_agents,
                        max_agents_cap: p.max_agents_cap,
                        repo_path: p.repo.map(|r| {
                            std::fs::canonicalize(&r)
                                .map(|p| p.display().to_string())
                                .unwrap_or(r)
                        }),
                        base_branch: p.base,
                        test_command: p.test_cmd,
                        sample_rate: p.sample_rate,
                        restricted_names: p.restricted,
                    },
                    &format!("human:{me}"),
                )
                .await?;
            println!("{}", created.id);
        }
        ProjectCmd::List => {
            for p in store.list_projects().await? {
                println!(
                    "{}  {:<8} ${:>8.2} / ${:<8.2} agents≤{:<3} {}",
                    p.id,
                    p.status,
                    micros_to_usd(p.spent_micros),
                    micros_to_usd(p.budget_micros),
                    p.max_agents,
                    p.name
                );
            }
        }
        ProjectCmd::Pause { id } => {
            store
                .set_project_status(id, ProjectStatus::Paused, &format!("human:{me}"))
                .await?
        }
        ProjectCmd::Resume { id } => {
            store
                .set_project_status(id, ProjectStatus::Active, &format!("human:{me}"))
                .await?
        }
        ProjectCmd::Kill { id } => {
            store
                .set_project_status(id, ProjectStatus::Killed, &format!("human:{me}"))
                .await?
        }
    }
    Ok(())
}

async fn task(c: TaskCmd) -> Result<()> {
    let store = config::connect(4).await?;
    let me = format!("human:{}", operator());
    match c {
        TaskCmd::Add(t) => {
            let kind =
                TaskKind::parse(&t.kind).ok_or_else(|| anyhow!("unknown kind {}", t.kind))?;
            let classification = Classification::parse(&t.classification)
                .ok_or_else(|| anyhow!("unknown classification {}", t.classification))?;
            let created = store
                .create_task(&NewTask {
                    project_id: t.project,
                    parent_id: t.parent,
                    title: t.title,
                    goal: t.goal,
                    acceptance: t.acceptance,
                    kind,
                    priority: t.priority,
                    classification,
                    high_stakes: t.high_stakes,
                    budget_micros: usd_to_micros(t.budget_usd),
                    depends_on: t.depends_on,
                    created_by: me,
                })
                .await?;
            println!("{}", created.id);
        }
        TaskCmd::List { project, state } => {
            let state = state
                .map(|s| TaskState::parse(&s).ok_or_else(|| anyhow!("unknown state {s}")))
                .transpose()?;
            for t in store
                .list_tasks(project, state, Classification::Restricted, 0)
                .await?
            {
                println!(
                    "{}  {:<17} {:<10} ${:>6.3}  {}",
                    t.id,
                    t.state,
                    t.kind,
                    micros_to_usd(t.spent_micros),
                    t.title
                );
            }
        }
        TaskCmd::Show { id } => show_task(&store, id).await?,
        TaskCmd::Decide {
            id,
            approve,
            reject,
            notes,
        } => {
            if approve == reject {
                return Err(anyhow!("pass --approve or --reject"));
            }
            let t = store.get_task(id).await?;
            let p = store.get_project(t.project_id).await?;
            let next = store
                .human_decide(id, approve, &operator(), &notes, p.repo_path.is_some())
                .await?;
            println!("Task is now {next}.");
        }
        TaskCmd::Resolve {
            id,
            retry,
            cancel,
            note,
        } => {
            if retry == cancel {
                return Err(anyhow!("pass --retry or --cancel"));
            }
            let next = store
                .resolve_escalation(id, None, retry, &note, &me)
                .await?;
            println!("Task is now {next}.");
        }
        TaskCmd::Cancel { id } => store.cancel_task(id, &me).await?,
    }
    Ok(())
}

async fn show_task(store: &Store, id: Uuid) -> Result<()> {
    let t = store.get_task(id).await?;
    println!("{}", serde_json::to_string_pretty(&t)?);
    let children = store.children(id).await?;
    if !children.is_empty() {
        println!("\nSubtasks:");
        for c in children {
            println!("  {}  {:<17} {}", c.id, c.state, c.title);
        }
    }
    println!("\nHistory:");
    let events = store
        .events(&EventFilter {
            task_id: Some(id),
            limit: 100,
            ..Default::default()
        })
        .await?;
    for e in events.iter().rev() {
        println!(
            "  {} {:<22} {:<46} {}",
            e.created_at.format("%H:%M:%S"),
            e.kind,
            e.actor,
            e.payload
        );
    }
    Ok(())
}

async fn approvals(c: ApprovalCmd) -> Result<()> {
    match c {
        ApprovalCmd::List => {
            let store = config::connect(4).await?;
            for a in store.pending_approvals(None).await? {
                println!(
                    "{}  task {}  {}  {}  expires {}",
                    a.id,
                    a.task_id,
                    a.tool,
                    a.args,
                    a.expires_at.format("%Y-%m-%d %H:%M")
                );
            }
        }
        ApprovalCmd::Approve { id } | ApprovalCmd::Reject { id } => {
            let approve = matches!(c, ApprovalCmd::Approve { .. });
            let deps = config::build(&config::Overrides {
                pool_size: Some(4),
                ..Default::default()
            })
            .await?;
            let result = cadre_agent::approvals::decide(&deps, id, approve, &operator()).await?;
            println!(
                "{}",
                if approve {
                    format!("Approved and executed: {result}")
                } else {
                    "Rejected.".into()
                }
            );
        }
    }
    Ok(())
}

async fn samples(c: SampleCmd) -> Result<()> {
    let store = config::connect(4).await?;
    match c {
        SampleCmd::List => {
            for s in store.pending_samples(None).await? {
                println!("{}  {}", s.task_id, s.title);
            }
        }
        SampleCmd::Decide {
            task,
            agree,
            disagree,
            notes,
        } => {
            if agree == disagree {
                return Err(anyhow!("pass --agree or --disagree"));
            }
            store
                .decide_sample(task, agree, &operator(), &notes)
                .await?;
        }
    }
    Ok(())
}

pub fn fmt_secs(d: Duration) -> String {
    format!("{:.1}s", d.as_secs_f64())
}
