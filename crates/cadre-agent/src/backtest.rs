//! Walk-forward backtests over the bitemporal metric store.
//!
//! At each quarter end T the runner reads every entity's metric history *as
//! it was knowable at T* (valid_at <= T and known_at <= T, so later
//! restatements are invisible), asks each strategy for the next period, and
//! scores it against the value eventually published. With a price metric, a
//! long (p_up >= 0.5) or short position is held from T to the publication of
//! the forecast period and its return is recorded.
//!
//! Agent mode enqueues one fenced task per (entity, step): the task's tools
//! only see sources published and metrics known by T, and live-data tools are
//! refused. Their `make_forecast` records are scored the same way afterwards.

use anyhow::{anyhow, Result};
use cadre_core::backtest::{self, Obs, Outcome, Prediction};
use cadre_core::{Classification, NewTask, TaskKind};
use cadre_store::{Store, TaskOptions};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub name: String,
    /// Entity ids.
    pub entities: Vec<Uuid>,
    pub metric: String,
    #[serde(default)]
    pub price_metric: Option<String>,
    pub start: NaiveDate,
    pub end: NaiveDate,
    #[serde(default = "default_strategies")]
    pub strategies: Vec<String>,
    /// Minimum history length before a step is scored.
    #[serde(default = "four")]
    pub min_history: usize,
}

fn default_strategies() -> Vec<String> {
    vec!["naive".into(), "trend".into(), "seasonal".into()]
}
fn four() -> usize {
    4
}

fn eod(d: NaiveDate) -> DateTime<Utc> {
    d.and_hms_opt(23, 59, 59).unwrap_or_default().and_utc()
}

/// Point-in-time history (oldest first) and the next period's eventual value
/// with its publication time.
async fn step_data(
    store: &Store,
    entity: Uuid,
    metric: &str,
    t: DateTime<Utc>,
) -> Result<Option<(Vec<Obs>, Obs, DateTime<Utc>)>> {
    let mut hist = store
        .metric_series(
            Some(entity),
            metric,
            Some(t),
            Classification::Restricted,
            200,
        )
        .await?;
    hist.reverse();
    let Some(last) = hist.last() else {
        return Ok(None);
    };
    let last_period = last.period_end;
    // The next period as finally known (today), and when it became public.
    let all = store
        .metric_series(Some(entity), metric, None, Classification::Restricted, 200)
        .await?;
    let Some(next) = all
        .iter()
        .filter(|p| p.period_end > last_period)
        .min_by_key(|p| p.period_end)
    else {
        return Ok(None);
    };
    // It must not have been knowable at t (the fence guarantees this unless data is inconsistent).
    if next.valid_at <= t && next.known_at <= t {
        return Ok(None);
    }
    // Score against the first print (as published), not a later restatement.
    let first = store
        .metric_series(
            Some(entity),
            metric,
            Some(next.valid_at),
            Classification::Restricted,
            200,
        )
        .await?
        .into_iter()
        .find(|p| p.period_end == next.period_end)
        .map(|p| p.value)
        .unwrap_or(next.value);
    let obs: Vec<Obs> = hist
        .iter()
        .map(|p| Obs {
            period_end: p.period_end,
            value: p.value,
        })
        .collect();
    Ok(Some((
        obs,
        Obs {
            period_end: next.period_end,
            value: first,
        },
        next.valid_at,
    )))
}

async fn price_at(
    store: &Store,
    entity: Uuid,
    metric: &str,
    t: DateTime<Utc>,
) -> Result<Option<f64>> {
    Ok(store
        .metric_series(Some(entity), metric, Some(t), Classification::Restricted, 1)
        .await?
        .first()
        .map(|p| p.value))
}

/// Run baseline strategies. Returns (run id, report).
pub async fn run(store: &Store, cfg: &Config, actor: &str) -> Result<(Uuid, Value)> {
    let strategies: Vec<Box<dyn backtest::Strategy>> = cfg
        .strategies
        .iter()
        .filter(|s| s.as_str() != "agents")
        .map(|s| {
            backtest::by_name(s)
                .ok_or_else(|| anyhow!("unknown strategy {s} (naive, trend, seasonal, agents)"))
        })
        .collect::<Result<_>>()?;
    let id = store
        .create_backtest(&cfg.name, &serde_json::to_value(cfg)?, actor)
        .await?;
    let mut outcomes: Vec<Outcome> = vec![];
    let mut names = std::collections::HashMap::new();
    for e in &cfg.entities {
        names.insert(
            *e,
            store
                .get_entity(*e)
                .await
                .map(|x| x.ticker.unwrap_or(x.name))
                .unwrap_or_else(|_| e.to_string()),
        );
    }
    for q in backtest::quarter_ends(cfg.start, cfg.end) {
        let t = eod(q);
        for e in &cfg.entities {
            let Some((hist, target, published)) = step_data(store, *e, &cfg.metric, t).await?
            else {
                continue;
            };
            if hist.len() < cfg.min_history {
                continue;
            }
            let last = hist.last().map(|o| o.value).unwrap_or(0.0);
            let prices = match &cfg.price_metric {
                Some(pm) => match (
                    price_at(store, *e, pm, t).await?,
                    price_at(store, *e, pm, published).await?,
                ) {
                    (Some(a), Some(b)) => Some((a, b)),
                    _ => None,
                },
                None => None,
            };
            for s in &strategies {
                if let Some(p) = s.predict(&hist) {
                    outcomes.push(backtest::score(
                        s.name(),
                        &names[e],
                        q,
                        target,
                        last,
                        p,
                        prices,
                    ));
                }
            }
        }
    }
    let report = report_from(&outcomes);
    store.finish_backtest(id, &report).await?;
    Ok((id, report))
}

fn report_from(outcomes: &[Outcome]) -> Value {
    let mut by: std::collections::BTreeMap<String, Vec<&Outcome>> = Default::default();
    for o in outcomes {
        by.entry(o.strategy.clone()).or_default().push(o);
    }
    let summaries: Vec<_> = by.iter().map(|(k, v)| backtest::summarize(k, v)).collect();
    json!({"summaries": summaries, "outcomes": outcomes})
}

/// Agent mode: one fenced forecasting task per (entity, quarter end).
/// Returns the task ids (stored on the run's config for scoring later).
pub async fn enqueue_agents(
    store: &Store,
    project_id: Uuid,
    cfg: &Config,
    budget_micros: i64,
    actor: &str,
) -> Result<(Uuid, Vec<Uuid>)> {
    let id = store
        .create_backtest(
            &format!("{} (agents)", cfg.name),
            &serde_json::to_value(cfg)?,
            actor,
        )
        .await?;
    let mut tasks = vec![];
    for q in backtest::quarter_ends(cfg.start, cfg.end) {
        for e in &cfg.entities {
            let ent = store.get_entity(*e).await?;
            let mut t = NewTask::new(
                project_id,
                format!("Backtest {}: {} {} as of {q}", cfg.name, ent.ticker.clone().unwrap_or(ent.name.clone()), cfg.metric),
                format!(
                    "It is {q}. Forecast {} for {} ({}) for its next reporting period.\nAs of: {q}\nEntity: {e}\nMetric: {}\n\
                     Your tools only show what was public on {q}: query_metric returns the history known then, and documents \
                     published later are invisible. Call make_forecast (numeric, with an 80% interval) for the next period end, \
                     then submit your reasoning.",
                    cfg.metric, ent.name, e, cfg.metric
                ),
            );
            t.kind = TaskKind::Analysis;
            t.budget_micros = budget_micros;
            t.created_by = actor.to_string();
            let task = store.create_task(&t).await?;
            store
                .set_task_options(
                    task.id,
                    &TaskOptions {
                        as_of: Some(eod(q)),
                        ..Default::default()
                    },
                )
                .await?;
            tasks.push(task.id);
        }
    }
    let mut c = serde_json::to_value(cfg)?;
    c["agent_tasks"] = json!(tasks);
    c["project_id"] = json!(project_id);
    sqlx::query("UPDATE backtest_runs SET config = $2 WHERE id = $1")
        .bind(id)
        .bind(&c)
        .execute(&store.pool)
        .await?;
    Ok((id, tasks))
}

/// Score an agent-mode run from the forecasts its tasks made.
pub async fn score_agents(store: &Store, run_id: Uuid) -> Result<Value> {
    let run = store.get_backtest(run_id).await?;
    let cfg: Config = serde_json::from_value(run["config"].clone())?;
    let tasks: Vec<Uuid> =
        serde_json::from_value(run["config"]["agent_tasks"].clone()).unwrap_or_default();
    let project: Uuid = serde_json::from_value(run["config"]["project_id"].clone())?;
    let forecasts = store.list_forecasts(project, None, 100_000).await?;
    let mut outcomes = vec![];
    for t in tasks {
        let opts = store.task_options(t).await?;
        let Some(as_of) = opts.as_of else { continue };
        for f in forecasts
            .iter()
            .filter(|f| f.task_id == Some(t) && f.metric == cfg.metric && f.kind == "numeric")
        {
            let Some(e) = f.entity_id else { continue };
            let Some((hist, target, published)) = step_data(store, e, &cfg.metric, as_of).await?
            else {
                continue;
            };
            let last = hist.last().map(|o| o.value).unwrap_or(0.0);
            let point = f.point.unwrap_or(last);
            let p = Prediction {
                point,
                p10: f.p10.unwrap_or(point),
                p90: f.p90.unwrap_or(point),
                p_up: if point > last { 0.75 } else { 0.25 },
            };
            let prices = match &cfg.price_metric {
                Some(pm) => match (
                    price_at(store, e, pm, as_of).await?,
                    price_at(store, e, pm, published).await?,
                ) {
                    (Some(a), Some(b)) => Some((a, b)),
                    _ => None,
                },
                None => None,
            };
            let name = store
                .get_entity(e)
                .await
                .map(|x| x.ticker.unwrap_or(x.name))
                .unwrap_or_default();
            outcomes.push(backtest::score(
                "agents",
                &name,
                as_of.date_naive(),
                target,
                last,
                p,
                prices,
            ));
        }
    }
    let report = report_from(&outcomes);
    store.finish_backtest(run_id, &report).await?;
    Ok(report)
}
