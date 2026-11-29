//! CLI for live data and harness engineering: pollers, ensembles, batches,
//! backtests, the failure taxonomy and A/B comparison of eval reports.

use std::path::PathBuf;

use anyhow::{anyhow, Result};
use cadre_core::{micros_to_usd, usd_to_micros, Classification};
use clap::Subcommand;
use serde_json::Value;
use uuid::Uuid;

use crate::config;

#[derive(Subcommand)]
pub enum LiveCmd {
    /// Run the EDGAR and price pollers once (needs CADRE_SEC_USER_AGENT and/or CADRE_PRICE_FEED_URL).
    Poll,
    /// Best-of-N: N independent members (optionally on different models) and a judge.
    Ensemble {
        project: Uuid,
        title: String,
        goal: String,
        #[arg(long, default_value_t = 3)]
        n: usize,
        /// Models to rotate across members, e.g. --model claude-opus-5-5 --model claude-sonnet-5-5
        #[arg(long)]
        model: Vec<String>,
        #[arg(long, default_value_t = 2.0)]
        budget_usd: f64,
    },
    /// Open red-team runs for confident theses, pending proposals and high-stakes reviews, and score finished ones.
    RedTeam {
        #[arg(long, default_value_t = 0.7)]
        min_confidence: f32,
    },
    /// Extraction sweep over sources through the Message Batches API (half price).
    Sweep {
        project: Uuid,
        name: String,
        /// Source ids (default: every filing visible to the project).
        #[arg(long)]
        source: Vec<Uuid>,
        #[arg(long, required = true)]
        metric: Vec<String>,
        #[arg(long, default_value = "claude-haiku-5-5")]
        model: String,
    },
    /// Advance every active batch job one step (submit, poll, collect).
    BatchAdvance,
    /// Walk-forward backtest from a JSON config (see cadre_agent::backtest::Config).
    Backtest {
        config: PathBuf,
        /// Enqueue fenced agent tasks in this project instead of running the baselines.
        #[arg(long)]
        agents: Option<Uuid>,
    },
    /// Score a finished agent-mode backtest.
    BacktestReport { run: Uuid },
    /// Failure taxonomy for a project's agent sessions.
    Taxonomy { project: Uuid },
    /// Compare two `cadre eval --report` files (A/B harness comparison).
    Compare { a: PathBuf, b: PathBuf },
}

fn me() -> String {
    format!(
        "human:{}",
        std::env::var("USER").unwrap_or_else(|_| "cli".into())
    )
}

pub async fn run(c: LiveCmd) -> Result<()> {
    if let LiveCmd::Compare { a, b } = &c {
        return compare(a, b);
    }
    let store = config::connect(4).await?;
    match c {
        LiveCmd::Poll => {
            let p = cadre_agent::pollers::Pollers::from_env()
                .ok_or_else(|| anyhow!("set CADRE_SEC_USER_AGENT and/or CADRE_PRICE_FEED_URL"))?;
            let e = cadre_gateway::ingest::embedder_from_env();
            let r = p.run_once(&store, e.as_ref()).await;
            println!("{}", serde_json::to_string_pretty(&r)?);
        }
        LiveCmd::Ensemble {
            project,
            title,
            goal,
            n,
            model,
            budget_usd,
        } => {
            let (e, members, judge) = store
                .create_ensemble(
                    project,
                    &title,
                    &goal,
                    "",
                    n,
                    &model,
                    &[],
                    usd_to_micros(budget_usd),
                    Classification::Internal,
                    0.02,
                    &me(),
                )
                .await?;
            println!("ensemble {e}\nmembers {members:?}\njudge {judge}");
        }
        LiveCmd::RedTeam { min_confidence } => {
            let opened = store.spawn_red_teams(min_confidence).await?;
            let scored = store.score_red_teams().await?;
            println!(
                "opened {} red-team tasks; scored {}",
                opened.len(),
                scored.len()
            );
            for s in scored {
                println!(
                    "  {} {} score {}",
                    s["target_kind"], s["target_id"], s["score"]
                );
            }
        }
        LiveCmd::Sweep {
            project,
            name,
            source,
            metric,
            model,
        } => {
            let ids = if source.is_empty() {
                store
                    .search_sources(project, "", Classification::Restricted, None, 500)
                    .await?
                    .into_iter()
                    .filter(|s| s.kind == "filing")
                    .map(|s| s.id)
                    .collect()
            } else {
                source
            };
            let job = cadre_agent::batches::create_sweep(
                &store,
                project,
                &name,
                &model,
                &ids,
                &metric,
                "Extract the requested figures from the document.",
                &me(),
            )
            .await?;
            println!("batch job {job} with {} requests (runs at half price; the orchestrator advances it)", ids.len());
        }
        LiveCmd::BatchAdvance => {
            let provider = cadre_agent::batches::provider_from_env();
            let ended = cadre_agent::batches::advance(
                &store,
                provider.as_ref(),
                &cadre_gateway::Prices::defaults(),
            )
            .await?;
            println!("{ended} jobs ended");
            for j in store.list_batch_jobs(10).await? {
                println!(
                    "  {} {} {} {}/{} ok  ${:.4}",
                    j["id"],
                    j["name"],
                    j["status"],
                    j["succeeded"],
                    j["request_count"],
                    micros_to_usd(j["cost_micros"].as_i64().unwrap_or(0))
                );
            }
        }
        LiveCmd::Backtest { config, agents } => {
            let cfg: cadre_agent::backtest::Config =
                serde_json::from_str(&std::fs::read_to_string(config)?)?;
            match agents {
                Some(p) => {
                    let (id, tasks) = cadre_agent::backtest::enqueue_agents(
                        &store,
                        p,
                        &cfg,
                        usd_to_micros(1.0),
                        &me(),
                    )
                    .await?;
                    println!("backtest {id}: {} fenced agent tasks queued; score with `cadre live backtest-report {id}` when they finish", tasks.len());
                }
                None => {
                    let (id, report) = cadre_agent::backtest::run(&store, &cfg, &me()).await?;
                    print_summaries(&id.to_string(), &report);
                }
            }
        }
        LiveCmd::BacktestReport { run } => {
            let report = cadre_agent::backtest::score_agents(&store, run).await?;
            print_summaries(&run.to_string(), &report);
        }
        LiveCmd::Taxonomy { project } => {
            let t = store.failure_taxonomy(project).await?;
            println!(
                "{:<20} {:<10} {:>8} {:>12} {:>10}",
                "tag", "role", "sessions", "tokens", "cost"
            );
            for r in t["by_tag"].as_array().into_iter().flatten() {
                println!(
                    "{:<20} {:<10} {:>8} {:>12} {:>10}",
                    r["tag"].as_str().unwrap_or(""),
                    r["role"].as_str().unwrap_or(""),
                    r["sessions"],
                    r["tokens"],
                    format!(
                        "${:.4}",
                        micros_to_usd(r["cost_micros"].as_i64().unwrap_or(0))
                    )
                );
            }
            println!("\nmost erroring tools:");
            for r in t["erroring_tools"].as_array().into_iter().flatten() {
                println!("  {:<24} {}", r["tool"].as_str().unwrap_or(""), r["errors"]);
            }
        }
        LiveCmd::Compare { .. } => unreachable!(),
    }
    Ok(())
}

fn print_summaries(id: &str, report: &Value) {
    println!("backtest {id}");
    println!(
        "{:<10} {:>4} {:>8} {:>8} {:>8} {:>8} {:>9} {:>7}",
        "strategy", "n", "MAPE", "cover80", "Brier", "hit", "cum ret", "Sharpe"
    );
    for s in report["summaries"].as_array().into_iter().flatten() {
        let f = |k: &str| {
            s[k].as_f64()
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "-".into())
        };
        println!(
            "{:<10} {:>4} {:>8} {:>8} {:>8} {:>8} {:>9} {:>7}",
            s["strategy"].as_str().unwrap_or(""),
            s["n"],
            f("mean_abs_pct_error"),
            f("interval_coverage"),
            f("mean_brier"),
            f("hit_rate"),
            f("cumulative_return"),
            f("sharpe")
        );
    }
}

/// A/B comparison of two eval reports: accepted rate, correctness, reviewer
/// precision, cost per correct task, loop and review behaviour.
fn compare(a: &PathBuf, b: &PathBuf) -> Result<()> {
    let ra: Value = serde_json::from_str(&std::fs::read_to_string(a)?)?;
    let rb: Value = serde_json::from_str(&std::fs::read_to_string(b)?)?;
    let rate = |r: &Value, k: &str| {
        r[k].as_f64().unwrap_or(0.0) / r["total"].as_f64().unwrap_or(1.0).max(1.0)
    };
    let mean_task = |r: &Value, k: &str| {
        let ts = r["tasks"].as_array().cloned().unwrap_or_default();
        ts.iter().filter_map(|t| t[k].as_f64()).sum::<f64>() / (ts.len().max(1) as f64)
    };
    let rows: Vec<(&str, f64, f64, bool)> = vec![
        (
            "accepted rate",
            rate(&ra, "accepted"),
            rate(&rb, "accepted"),
            true,
        ),
        (
            "correct rate",
            rate(&ra, "correct"),
            rate(&rb, "correct"),
            true,
        ),
        (
            "reviewer precision",
            ra["reviewer_precision"].as_f64().unwrap_or(0.0),
            rb["reviewer_precision"].as_f64().unwrap_or(0.0),
            true,
        ),
        (
            "total cost USD",
            ra["total_cost_usd"].as_f64().unwrap_or(0.0),
            rb["total_cost_usd"].as_f64().unwrap_or(0.0),
            false,
        ),
        (
            "cost per correct USD",
            ra["cost_per_correct_usd"].as_f64().unwrap_or(f64::NAN),
            rb["cost_per_correct_usd"].as_f64().unwrap_or(f64::NAN),
            false,
        ),
        (
            "mean attempts / task",
            mean_task(&ra, "attempts"),
            mean_task(&rb, "attempts"),
            false,
        ),
        (
            "mean review rounds",
            mean_task(&ra, "review_rounds"),
            mean_task(&rb, "review_rounds"),
            false,
        ),
        (
            "elapsed secs",
            ra["elapsed_secs"].as_f64().unwrap_or(0.0),
            rb["elapsed_secs"].as_f64().unwrap_or(0.0),
            false,
        ),
    ];
    println!(
        "A: {} ({})\nB: {} ({})\n",
        a.display(),
        ra["model"].as_str().unwrap_or(""),
        b.display(),
        rb["model"].as_str().unwrap_or("")
    );
    println!(
        "{:<24} {:>12} {:>12} {:>10}  better",
        "metric", "A", "B", "delta"
    );
    for (k, va, vb, higher_better) in rows {
        let d = vb - va;
        let better = if d.abs() < 1e-12 || d.is_nan() {
            "="
        } else if (d > 0.0) == higher_better {
            "B"
        } else {
            "A"
        };
        println!("{k:<24} {va:>12.4} {vb:>12.4} {d:>+10.4}  {better}");
    }
    // Per-task flips: correct in one and not the other.
    let ta = ra["tasks"].as_array().cloned().unwrap_or_default();
    let tb = rb["tasks"].as_array().cloned().unwrap_or_default();
    for t in &ta {
        if let Some(u) = tb.iter().find(|x| x["title"] == t["title"]) {
            if t["correct"] != u["correct"] {
                println!(
                    "flip: {} ({} -> {})",
                    t["title"].as_str().unwrap_or(""),
                    t["correct"],
                    u["correct"]
                );
            }
        }
    }
    Ok(())
}
