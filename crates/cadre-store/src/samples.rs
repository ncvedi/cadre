use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

#[derive(Debug, Clone, Serialize)]
pub struct Sample {
    pub task_id: Uuid,
    pub project_id: Uuid,
    pub title: String,
    pub verdict: String,
    pub notes: String,
    pub created_at: DateTime<Utc>,
}

impl Store {
    pub async fn pending_samples(&self, project_id: Option<Uuid>) -> Result<Vec<Sample>> {
        let rs = sqlx::query(
            "SELECT s.task_id, s.project_id, t.title, s.verdict, s.notes, s.created_at
             FROM samples s JOIN tasks t ON t.id = s.task_id
             WHERE s.verdict = 'pending' AND ($1::uuid IS NULL OR s.project_id = $1)
             ORDER BY s.created_at",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| {
                Ok(Sample {
                    task_id: r.try_get("task_id")?,
                    project_id: r.try_get("project_id")?,
                    title: r.try_get("title")?,
                    verdict: r.try_get("verdict")?,
                    notes: r.try_get("notes")?,
                    created_at: r.try_get("created_at")?,
                })
            })
            .collect()
    }

    /// A person records whether they agree the accepted task is really acceptable.
    pub async fn decide_sample(
        &self,
        task_id: Uuid,
        agree: bool,
        by: &str,
        notes: &str,
    ) -> Result<()> {
        let row = sqlx::query(
            "UPDATE samples SET verdict = $2, decided_by = $3, notes = $4, decided_at = now()
             WHERE task_id = $1 AND verdict = 'pending' RETURNING project_id",
        )
        .bind(task_id)
        .bind(if agree { "agree" } else { "disagree" })
        .bind(by)
        .bind(notes)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            bail!("no pending sample for task {task_id}");
        };
        self.log(
            NewEvent::new("sample_decided", format!("human:{by}"))
                .project(row.try_get("project_id")?)
                .task(task_id)
                .payload(json!({"agree": agree, "notes": notes})),
        )
        .await?;
        Ok(())
    }

    /// Force a task into the sample (used by evals and for tasks a downstream check failed).
    pub async fn add_sample(&self, task_id: Uuid, project_id: Uuid) -> Result<()> {
        sqlx::query(
            "INSERT INTO samples (task_id, project_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(task_id)
        .bind(project_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
