//! The numbers the control room shows: cost per accepted task, confirmed
//! acceptance from human sampling, and spend by role and model.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

use crate::Store;

#[derive(Debug, Clone, Serialize)]
pub struct RoleModelCost {
    pub role: String,
    pub model: String,
    pub calls: i64,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cache_read: i64,
    pub cost_micros: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectMetrics {
    pub project_id: Uuid,
    pub tasks_by_state: BTreeMap<String, i64>,
    pub budget_micros: i64,
    pub spent_micros: i64,
    /// Work tasks (not planning tasks) that reached Done.
    pub accepted: i64,
    pub cost_per_accepted_micros: Option<i64>,
    pub samples_agree: i64,
    pub samples_disagree: i64,
    pub samples_pending: i64,
    pub confirmed_acceptance_rate: Option<f64>,
    pub cost_per_confirmed_accepted_micros: Option<i64>,
    pub avg_review_rounds: f64,
    pub cache_hit_rate: Option<f64>,
    pub by_role_model: Vec<RoleModelCost>,
    pub events: i64,
    pub model_calls: i64,
    pub tool_calls: i64,
}

impl Store {
    pub async fn project_metrics(&self, project_id: Uuid) -> Result<ProjectMetrics> {
        let project = self.get_project(project_id).await?;
        let tasks_by_state: BTreeMap<String, i64> =
            self.count_by_state(project_id).await?.into_iter().collect();

        let row = sqlx::query(
            "SELECT
                count(*) FILTER (WHERE state = 'done' AND kind NOT IN ('goal', 'workstream')) AS accepted,
                coalesce(avg(review_rounds) FILTER (WHERE state = 'done'), 0)::float8 AS avg_rounds
             FROM tasks WHERE project_id = $1",
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await?;
        let accepted: i64 = row.try_get("accepted")?;
        let avg_review_rounds: f64 = row.try_get("avg_rounds")?;

        let row = sqlx::query(
            "SELECT count(*) FILTER (WHERE verdict = 'agree') AS agree,
                    count(*) FILTER (WHERE verdict = 'disagree') AS disagree,
                    count(*) FILTER (WHERE verdict = 'pending') AS pending
             FROM samples WHERE project_id = $1",
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await?;
        let agree: i64 = row.try_get("agree")?;
        let disagree: i64 = row.try_get("disagree")?;
        let pending: i64 = row.try_get("pending")?;
        let confirmed_rate = if agree + disagree > 0 {
            Some(agree as f64 / (agree + disagree) as f64)
        } else {
            None
        };

        let rs = sqlx::query(
            "SELECT a.role, coalesce(s.model, a.model) AS model, count(*) AS calls,
                    sum(s.tokens_in)::bigint AS tin, sum(s.tokens_out)::bigint AS tout,
                    sum(s.cache_read)::bigint AS cread, sum(s.cost_micros)::bigint AS cost
             FROM agent_steps s JOIN agents a ON a.id = s.agent_id
             WHERE a.project_id = $1 AND s.kind = 'model'
             GROUP BY 1, 2 ORDER BY cost DESC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        let by_role_model: Vec<RoleModelCost> = rs
            .iter()
            .map(|r| {
                Ok(RoleModelCost {
                    role: r.try_get("role")?,
                    model: r.try_get("model")?,
                    calls: r.try_get("calls")?,
                    tokens_in: r.try_get::<Option<i64>, _>("tin")?.unwrap_or(0),
                    tokens_out: r.try_get::<Option<i64>, _>("tout")?.unwrap_or(0),
                    cache_read: r.try_get::<Option<i64>, _>("cread")?.unwrap_or(0),
                    cost_micros: r.try_get::<Option<i64>, _>("cost")?.unwrap_or(0),
                })
            })
            .collect::<Result<_>>()?;
        let total_in: i64 = by_role_model
            .iter()
            .map(|r| r.tokens_in + r.cache_read)
            .sum();
        let total_cached: i64 = by_role_model.iter().map(|r| r.cache_read).sum();

        let cost_per_accepted = (accepted > 0).then(|| project.spent_micros / accepted);
        let cost_per_confirmed = match (confirmed_rate, accepted) {
            (Some(rate), n) if n > 0 && rate > 0.0 => {
                Some((project.spent_micros as f64 / (n as f64 * rate)) as i64)
            }
            _ => None,
        };

        Ok(ProjectMetrics {
            project_id,
            tasks_by_state,
            budget_micros: project.budget_micros,
            spent_micros: project.spent_micros,
            accepted,
            cost_per_accepted_micros: cost_per_accepted,
            samples_agree: agree,
            samples_disagree: disagree,
            samples_pending: pending,
            confirmed_acceptance_rate: confirmed_rate,
            cost_per_confirmed_accepted_micros: cost_per_confirmed,
            avg_review_rounds,
            cache_hit_rate: (total_in > 0).then(|| total_cached as f64 / total_in as f64),
            by_role_model,
            events: self.count_events(project_id, None).await?,
            model_calls: self.count_events(project_id, Some("model_call")).await?,
            tool_calls: self.count_events(project_id, Some("tool_call")).await?,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SeriesPoint {
    pub t: chrono::DateTime<chrono::Utc>,
    pub cost_micros: i64,
    pub model_calls: i64,
    pub tokens: i64,
    pub tasks_done: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Series {
    pub bucket_secs: i64,
    pub points: Vec<SeriesPoint>,
}

impl Store {
    /// Spend, model calls, tokens and finished tasks over time, in about 60
    /// evenly sized buckets spanning the project's activity.
    pub async fn project_series(&self, project_id: Uuid) -> Result<Series> {
        let span: Option<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
            "SELECT min(created_at), max(created_at) FROM events WHERE project_id = $1 HAVING count(*) > 0",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some((start, end)) = span else {
            return Ok(Series {
                bucket_secs: 60,
                points: vec![],
            });
        };
        let secs = (end - start).num_seconds().max(1);
        let bucket = (secs / 60).max(1);
        let rs = sqlx::query(
            "WITH steps AS (
                SELECT to_timestamp(floor(extract(epoch FROM s.created_at) / $2) * $2) AS t,
                       sum(s.cost_micros)::bigint AS cost,
                       count(*) FILTER (WHERE s.kind = 'model') AS calls,
                       sum(s.tokens_in + s.tokens_out + s.cache_read + s.cache_write)::bigint AS tokens
                FROM agent_steps s JOIN agents a ON a.id = s.agent_id
                WHERE a.project_id = $1 GROUP BY 1),
             done AS (
                SELECT to_timestamp(floor(extract(epoch FROM created_at) / $2) * $2) AS t, count(*) AS n
                FROM events WHERE project_id = $1 AND kind = 'task_done' GROUP BY 1)
             SELECT coalesce(steps.t, done.t) AS t, coalesce(cost, 0) AS cost, coalesce(calls, 0) AS calls,
                    coalesce(tokens, 0) AS tokens, coalesce(n, 0) AS done
             FROM steps FULL OUTER JOIN done ON done.t = steps.t
             ORDER BY 1",
        )
        .bind(project_id)
        .bind(bucket as f64)
        .fetch_all(&self.pool)
        .await?;
        let points = rs
            .iter()
            .map(|r| {
                Ok(SeriesPoint {
                    t: r.try_get("t")?,
                    cost_micros: r.try_get("cost")?,
                    model_calls: r.try_get("calls")?,
                    tokens: r.try_get("tokens")?,
                    tasks_done: r.try_get("done")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Series {
            bucket_secs: bucket,
            points,
        })
    }
}
