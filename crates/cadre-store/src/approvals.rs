//! Approval gates. A held tool call pauses its task until a person decides.
//! Timeouts never approve: an expired request escalates the task.

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::events::insert_event;
use crate::{NewEvent, Store};

#[derive(Debug, Clone, Serialize)]
pub struct Approval {
    pub id: Uuid,
    pub project_id: Uuid,
    pub task_id: Uuid,
    pub agent_id: Uuid,
    pub tool: String,
    pub args: Value,
    pub reason: String,
    pub status: String,
    pub result: Option<String>,
    pub decided_by: Option<String>,
    pub decided_at: Option<DateTime<Utc>>,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

fn approval(r: &PgRow) -> Result<Approval> {
    Ok(Approval {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        task_id: r.try_get("task_id")?,
        agent_id: r.try_get("agent_id")?,
        tool: r.try_get("tool")?,
        args: r.try_get("args")?,
        reason: r.try_get("reason")?,
        status: r.try_get("status")?,
        result: r.try_get("result")?,
        decided_by: r.try_get("decided_by")?,
        decided_at: r.try_get("decided_at")?,
        expires_at: r.try_get("expires_at")?,
        created_at: r.try_get("created_at")?,
    })
}

impl Store {
    /// Hold a tool call for approval and pause the task (it leaves the agent).
    #[allow(clippy::too_many_arguments)]
    pub async fn hold_for_approval(
        &self,
        project_id: Uuid,
        task_id: Uuid,
        agent_id: Uuid,
        tool: &str,
        args: &Value,
        reason: &str,
        ttl_secs: f64,
    ) -> Result<Approval> {
        let id = Uuid::new_v4();
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "INSERT INTO approvals (id, project_id, task_id, agent_id, tool, args, reason, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, now() + make_interval(secs => $8)) RETURNING *",
        )
        .bind(id)
        .bind(project_id)
        .bind(task_id)
        .bind(agent_id)
        .bind(tool)
        .bind(args)
        .bind(reason)
        .bind(ttl_secs)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE tasks SET state = 'awaiting_approval', owner_agent = NULL, lease_expires_at = NULL,
                 updated_at = now() WHERE id = $1",
        )
        .bind(task_id)
        .execute(&mut *tx)
        .await?;
        insert_event(
            &mut tx,
            &NewEvent::new("approval_requested", format!("agent:{agent_id}"))
                .project(project_id)
                .task(task_id)
                .agent(agent_id)
                .payload(json!({"approval_id": id, "tool": tool, "args": args, "reason": reason})),
        )
        .await?;
        tx.commit().await?;
        approval(&row)
    }

    pub async fn get_approval(&self, id: Uuid) -> Result<Approval> {
        let row = sqlx::query("SELECT * FROM approvals WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("approval {id} not found"))?;
        approval(&row)
    }

    pub async fn pending_approvals(&self, project_id: Option<Uuid>) -> Result<Vec<Approval>> {
        let rs = sqlx::query(
            "SELECT * FROM approvals WHERE status = 'pending' AND ($1::uuid IS NULL OR project_id = $1)
             ORDER BY created_at",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(approval).collect()
    }

    /// Record a person's decision. The caller executes the tool when approved and
    /// then calls `finish_approval`.
    pub async fn decide_approval(&self, id: Uuid, approve: bool, by: &str) -> Result<Approval> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "UPDATE approvals SET status = $2, decided_by = $3, decided_at = now()
             WHERE id = $1 AND status = 'pending' RETURNING *",
        )
        .bind(id)
        .bind(if approve { "approved" } else { "rejected" })
        .bind(by)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            bail!("approval {id} is not pending");
        };
        let a = approval(&row)?;
        insert_event(
            &mut tx,
            &NewEvent::new("approval_decided", format!("human:{by}"))
                .project(a.project_id)
                .task(a.task_id)
                .payload(json!({"approval_id": id, "approve": approve, "tool": a.tool})),
        )
        .await?;
        tx.commit().await?;
        Ok(a)
    }

    /// Store what happened and return the task to the board with a note for the next session.
    pub async fn finish_approval(&self, id: Uuid, result: &str) -> Result<()> {
        let a = self.get_approval(id).await?;
        let note = if a.status == "approved" {
            format!(
                "The held action `{}` was approved by a person and executed. Result: {result}",
                a.tool
            )
        } else {
            format!("The held action `{}` was rejected by a person. Do not retry it; find another way or escalate.", a.tool)
        };
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE approvals SET result = $2 WHERE id = $1")
            .bind(id)
            .bind(result)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE tasks SET state = 'ready', handoff_note = handoff_note || E'\\n\\n' || $2, updated_at = now()
             WHERE id = $1 AND state = 'awaiting_approval'",
        )
        .bind(a.task_id)
        .bind(&note)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Expire overdue approvals. Their tasks escalate; nothing is approved by timeout.
    pub async fn expire_approvals(&self) -> Result<Vec<Approval>> {
        let mut tx = self.pool.begin().await?;
        let rs = sqlx::query(
            "UPDATE approvals SET status = 'expired', decided_at = now(), decided_by = 'timeout'
             WHERE status = 'pending' AND expires_at < now() RETURNING *",
        )
        .fetch_all(&mut *tx)
        .await?;
        let expired: Vec<Approval> = rs.iter().map(approval).collect::<Result<_>>()?;
        for a in &expired {
            sqlx::query(
                "UPDATE tasks SET state = 'escalated', escalated = true,
                     review_notes = 'An approval request expired without a decision.', updated_at = now()
                 WHERE id = $1 AND state = 'awaiting_approval'",
            )
            .bind(a.task_id)
            .execute(&mut *tx)
            .await?;
            insert_event(
                &mut tx,
                &NewEvent::new("approval_expired", "orchestrator")
                    .project(a.project_id)
                    .task(a.task_id)
                    .payload(json!({"approval_id": a.id, "tool": a.tool})),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(expired)
    }
}
