use anyhow::{anyhow, Result};
use cadre_core::Classification;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

#[derive(Debug, Clone, Serialize)]
pub struct AgentRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub role: String,
    pub task_id: Option<Uuid>,
    pub status: String,
    pub clearance: Classification,
    pub max_label: Classification,
    pub tainted: bool,
    pub model: String,
    pub started_at: DateTime<Utc>,
    pub last_step_at: DateTime<Utc>,
    pub stopped_reason: Option<String>,
}

fn agent(r: &PgRow) -> Result<AgentRow> {
    Ok(AgentRow {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        role: r.try_get("role")?,
        task_id: r.try_get("task_id")?,
        status: r.try_get("status")?,
        clearance: Classification::from_i16(r.try_get("clearance")?),
        max_label: Classification::from_i16(r.try_get("max_label")?),
        tainted: r.try_get("tainted")?,
        model: r.try_get("model")?,
        started_at: r.try_get("started_at")?,
        last_step_at: r.try_get("last_step_at")?,
        stopped_reason: r.try_get("stopped_reason")?,
    })
}

impl Store {
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_agent(
        &self,
        id: Uuid,
        project_id: Uuid,
        role: &str,
        task_id: Uuid,
        clearance: Classification,
        initial_label: Classification,
        model: &str,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO agents (id, project_id, role, task_id, status, clearance, max_label, model)
             VALUES ($1, $2, $3, $4, 'running', $5, $6, $7)",
        )
        .bind(id)
        .bind(project_id)
        .bind(role)
        .bind(task_id)
        .bind(clearance.as_i16())
        .bind(initial_label.as_i16())
        .bind(model)
        .execute(&self.pool)
        .await?;
        self.log(
            NewEvent::new("agent_started", "orchestrator")
                .project(project_id)
                .task(task_id)
                .agent(id)
                .payload(json!({"role": role, "model": model})),
        )
        .await?;
        Ok(())
    }

    /// Record many agents at once: (agent id, task id, initial label) for one role.
    pub async fn insert_agents(
        &self,
        project_id: Uuid,
        role: &str,
        clearance: Classification,
        model: &str,
        agents: &[(Uuid, Uuid, Classification)],
    ) -> Result<()> {
        if agents.is_empty() {
            return Ok(());
        }
        let ids: Vec<Uuid> = agents.iter().map(|a| a.0).collect();
        let tasks: Vec<Uuid> = agents.iter().map(|a| a.1).collect();
        let labels: Vec<i16> = agents.iter().map(|a| a.2.as_i16()).collect();
        sqlx::query(
            "WITH a AS (
                INSERT INTO agents (id, project_id, role, task_id, status, clearance, max_label, model)
                SELECT id, $4, $5, task_id, 'running', $6, label, $7
                FROM UNNEST($1::uuid[], $2::uuid[], $3::smallint[]) AS x(id, task_id, label)
                RETURNING id, task_id)
             INSERT INTO events (project_id, task_id, agent_id, actor, kind, payload)
             SELECT $4, task_id, id, 'orchestrator', 'agent_started', jsonb_build_object('role', $5::text, 'model', $7::text)
             FROM a",
        )
        .bind(&ids)
        .bind(&tasks)
        .bind(&labels)
        .bind(project_id)
        .bind(role)
        .bind(clearance.as_i16())
        .bind(model)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_agent(&self, id: Uuid) -> Result<AgentRow> {
        let row = sqlx::query("SELECT * FROM agents WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("agent {id} not found"))?;
        agent(&row)
    }

    pub async fn set_agent_status(
        &self,
        id: Uuid,
        status: &str,
        reason: Option<&str>,
    ) -> Result<()> {
        let row = sqlx::query(
            "UPDATE agents SET status = $2, stopped_reason = COALESCE($3, stopped_reason)
             WHERE id = $1 RETURNING project_id, task_id",
        )
        .bind(id)
        .bind(status)
        .bind(reason)
        .fetch_optional(&self.pool)
        .await?;
        if let Some(row) = row {
            let project_id: Uuid = row.try_get("project_id")?;
            let task_id: Option<Uuid> = row.try_get("task_id")?;
            let mut ev = NewEvent::new("agent_status", "orchestrator")
                .project(project_id)
                .agent(id)
                .payload(json!({"status": status, "reason": reason}));
            if let Some(t) = task_id {
                ev = ev.task(t);
            }
            self.log(ev).await?;
        }
        Ok(())
    }

    /// Ask a running agent to stop at its next step.
    pub async fn request_agent_stop(&self, id: Uuid) -> Result<()> {
        sqlx::query("UPDATE agents SET status = 'stopping' WHERE id = $1 AND status = 'running'")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn agent_status(&self, id: Uuid) -> Result<String> {
        Ok(
            sqlx::query_scalar("SELECT status FROM agents WHERE id = $1")
                .bind(id)
                .fetch_one(&self.pool)
                .await?,
        )
    }

    /// Raise the highest label this agent has seen. Its later outputs inherit it.
    pub async fn raise_agent_label(
        &self,
        id: Uuid,
        label: Classification,
    ) -> Result<Classification> {
        let row = sqlx::query(
            "WITH old AS (SELECT max_label FROM agents WHERE id = $1)
             UPDATE agents SET max_label = GREATEST(agents.max_label, $2) WHERE id = $1
             RETURNING agents.max_label AS new_label, (SELECT max_label FROM old) AS old_label, project_id",
        )
        .bind(id)
        .bind(label.as_i16())
        .fetch_one(&self.pool)
        .await?;
        let new_label = Classification::from_i16(row.try_get("new_label")?);
        let old_label = Classification::from_i16(row.try_get("old_label")?);
        if new_label > old_label {
            self.log(
                NewEvent::new("label_raised", format!("agent:{id}"))
                    .project(row.try_get("project_id")?)
                    .agent(id)
                    .label(new_label)
                    .payload(json!({"from": old_label, "to": new_label})),
            )
            .await?;
        }
        Ok(new_label)
    }

    /// Mark that this agent has read untrusted content. It loses external sending.
    pub async fn taint_agent(&self, id: Uuid, source: &str) -> Result<()> {
        let row = sqlx::query(
            "UPDATE agents SET tainted = true WHERE id = $1 AND NOT tainted RETURNING project_id",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        if let Some(row) = row {
            self.log(
                NewEvent::new("agent_tainted", format!("agent:{id}"))
                    .project(row.try_get("project_id")?)
                    .agent(id)
                    .payload(json!({"source": source})),
            )
            .await?;
        }
        Ok(())
    }

    pub async fn list_agents(
        &self,
        project_id: Option<Uuid>,
        status: Option<&str>,
        limit: i64,
    ) -> Result<Vec<AgentRow>> {
        let rs = sqlx::query(
            "SELECT * FROM agents WHERE ($1::uuid IS NULL OR project_id = $1)
               AND ($2::text IS NULL OR status = $2)
             ORDER BY started_at DESC LIMIT $3",
        )
        .bind(project_id)
        .bind(status)
        .bind(if limit <= 0 { 1000 } else { limit })
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(agent).collect()
    }

    /// Running agents with no recorded step for `secs` seconds.
    pub async fn stalled_agents(&self, secs: f64) -> Result<Vec<AgentRow>> {
        let rs = sqlx::query(
            "SELECT * FROM agents WHERE status IN ('running', 'stopping')
               AND last_step_at < now() - make_interval(secs => $1)",
        )
        .bind(secs)
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(agent).collect()
    }

    pub async fn touch_agent(&self, id: Uuid) -> Result<()> {
        sqlx::query("UPDATE agents SET last_step_at = now() WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
