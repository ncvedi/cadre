//! Durable execution. Each model call and each tool call is a recorded step.
//! A restarted agent replays its steps (without re-calling anything) and
//! continues after the last one.

use anyhow::Result;
use cadre_core::Usage;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::events::insert_event;
use crate::{NewEvent, Store};

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub seq: i32,
    pub kind: String,
    pub payload: Value,
}

#[derive(Debug, Clone)]
pub struct StepRecord {
    pub agent_id: Uuid,
    pub task_id: Uuid,
    pub project_id: Uuid,
    pub seq: i32,
    pub kind: String,
    pub payload: Value,
    pub model: Option<String>,
    pub usage: Usage,
    pub cost_micros: i64,
}

impl Store {
    /// Record a step and, in the same transaction, charge its cost to the task,
    /// every ancestor task, and the project.
    pub async fn record_step(&self, s: &StepRecord) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO agent_steps (agent_id, seq, kind, payload, model, tokens_in, tokens_out,
                 cache_read, cache_write, cost_micros)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(s.agent_id)
        .bind(s.seq)
        .bind(&s.kind)
        .bind(&s.payload)
        .bind(&s.model)
        .bind(s.usage.input_tokens as i64)
        .bind(s.usage.output_tokens as i64)
        .bind(s.usage.cache_read_input_tokens as i64)
        .bind(s.usage.cache_creation_input_tokens as i64)
        .bind(s.cost_micros)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE agents SET last_step_at = now() WHERE id = $1")
            .bind(s.agent_id)
            .execute(&mut *tx)
            .await?;
        if s.cost_micros > 0 {
            sqlx::query(
                "WITH RECURSIVE chain AS (
                    SELECT id, parent_id FROM tasks WHERE id = $1
                    UNION ALL SELECT t.id, t.parent_id FROM tasks t JOIN chain c ON t.id = c.parent_id)
                 UPDATE tasks SET spent_micros = spent_micros + $2 WHERE id IN (SELECT id FROM chain)",
            )
            .bind(s.task_id)
            .bind(s.cost_micros)
            .execute(&mut *tx)
            .await?;
            sqlx::query("UPDATE projects SET spent_micros = spent_micros + $2 WHERE id = $1")
                .bind(s.project_id)
                .bind(s.cost_micros)
                .execute(&mut *tx)
                .await?;
        }
        if s.kind == "model" {
            insert_event(
                &mut tx,
                &NewEvent::new("model_call", format!("agent:{}", s.agent_id))
                    .project(s.project_id)
                    .task(s.task_id)
                    .agent(s.agent_id)
                    .payload(json!({
                        "seq": s.seq,
                        "model": s.model,
                        "usage": s.usage,
                        "cost_micros": s.cost_micros,
                        "stop_reason": s.payload.get("stop_reason"),
                    })),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn load_steps(&self, agent_id: Uuid) -> Result<Vec<Step>> {
        let rs = sqlx::query(
            "SELECT seq, kind, payload FROM agent_steps WHERE agent_id = $1 ORDER BY seq",
        )
        .bind(agent_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| {
                Ok(Step {
                    seq: r.try_get("seq")?,
                    kind: r.try_get("kind")?,
                    payload: r.try_get("payload")?,
                })
            })
            .collect()
    }
}
