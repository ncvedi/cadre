//! Agents never start other agents. A manager files a spawn request; the
//! orchestrator approves it only within the project's cap and budget.

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

#[derive(Debug, Clone, Serialize)]
pub struct SpawnRequest {
    pub id: Uuid,
    pub project_id: Uuid,
    pub requested_by: Option<Uuid>,
    pub role: String,
    pub count: i32,
    pub reason: String,
    pub status: String,
    pub decision_note: Option<String>,
    pub created_at: DateTime<Utc>,
}

fn spawn(r: &PgRow) -> Result<SpawnRequest> {
    Ok(SpawnRequest {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        requested_by: r.try_get("requested_by")?,
        role: r.try_get("role")?,
        count: r.try_get("count")?,
        reason: r.try_get("reason")?,
        status: r.try_get("status")?,
        decision_note: r.try_get("decision_note")?,
        created_at: r.try_get("created_at")?,
    })
}

impl Store {
    pub async fn create_spawn_request(
        &self,
        project_id: Uuid,
        requested_by: Uuid,
        role: &str,
        count: i32,
        reason: &str,
    ) -> Result<Uuid> {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO spawn_requests (id, project_id, requested_by, role, count, reason)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(project_id)
        .bind(requested_by)
        .bind(role)
        .bind(count)
        .bind(reason)
        .execute(&self.pool)
        .await?;
        self.log(
            NewEvent::new("spawn_requested", format!("agent:{requested_by}"))
                .project(project_id)
                .agent(requested_by)
                .payload(json!({"id": id, "role": role, "count": count, "reason": reason})),
        )
        .await?;
        Ok(id)
    }

    pub async fn pending_spawn_requests(&self) -> Result<Vec<SpawnRequest>> {
        let rs = sqlx::query(
            "SELECT * FROM spawn_requests WHERE status = 'pending' ORDER BY created_at",
        )
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(spawn).collect()
    }

    pub async fn list_spawn_requests(
        &self,
        project_id: Uuid,
        limit: i64,
    ) -> Result<Vec<SpawnRequest>> {
        let rs = sqlx::query(
            "SELECT * FROM spawn_requests WHERE project_id = $1 ORDER BY created_at DESC LIMIT $2",
        )
        .bind(project_id)
        .bind(if limit <= 0 { 100 } else { limit })
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(spawn).collect()
    }

    /// Approve (raising the project's concurrency, never past its cap) or reject.
    pub async fn decide_spawn_request(&self, id: Uuid, approve: bool, note: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "UPDATE spawn_requests SET status = $2, decision_note = $3, decided_at = now()
             WHERE id = $1 AND status = 'pending' RETURNING *",
        )
        .bind(id)
        .bind(if approve { "approved" } else { "rejected" })
        .bind(note)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Ok(());
        };
        let req = spawn(&row)?;
        if approve {
            sqlx::query("UPDATE projects SET max_agents = LEAST(max_agents + $2, max_agents_cap) WHERE id = $1")
                .bind(req.project_id)
                .bind(req.count)
                .execute(&mut *tx)
                .await?;
        }
        crate::events::insert_event(
            &mut tx,
            &NewEvent::new("spawn_decided", "orchestrator")
                .project(req.project_id)
                .payload(json!({"id": id, "approve": approve, "note": note})),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
