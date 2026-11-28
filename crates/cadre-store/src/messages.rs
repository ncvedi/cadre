//! Channels for managers and humans. Workers coordinate through the board and
//! only receive direct mentions and answers to their questions.

use anyhow::Result;
use cadre_core::Classification;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

#[derive(Debug, Clone, Serialize)]
pub struct OutboxEntry {
    pub id: i64,
    pub project_id: Uuid,
    pub task_id: Option<Uuid>,
    pub destination: String,
    pub body: String,
    pub created_at: DateTime<Utc>,
    pub delivered_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatMessage {
    pub id: i64,
    pub project_id: Uuid,
    pub channel: String,
    pub sender: String,
    pub recipient: Option<String>,
    pub task_id: Option<Uuid>,
    pub body: String,
    pub classification: Classification,
    pub tainted: bool,
    pub created_at: DateTime<Utc>,
}

fn message(r: &PgRow) -> Result<ChatMessage> {
    Ok(ChatMessage {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        channel: r.try_get("channel")?,
        sender: r.try_get("sender")?,
        recipient: r.try_get("recipient")?,
        task_id: r.try_get("task_id")?,
        body: r.try_get("body")?,
        classification: Classification::from_i16(r.try_get("classification")?),
        tainted: r.try_get("tainted")?,
        created_at: r.try_get("created_at")?,
    })
}

impl Store {
    #[allow(clippy::too_many_arguments)]
    pub async fn post_message(
        &self,
        project_id: Uuid,
        channel: &str,
        sender: &str,
        recipient: Option<&str>,
        task_id: Option<Uuid>,
        body: &str,
        label: Classification,
        tainted: bool,
    ) -> Result<i64> {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO messages (project_id, channel, sender, recipient, task_id, body, classification, tainted)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
        )
        .bind(project_id)
        .bind(channel)
        .bind(sender)
        .bind(recipient)
        .bind(task_id)
        .bind(body)
        .bind(label.as_i16())
        .bind(tainted)
        .fetch_one(&self.pool)
        .await?;
        let mut ev = NewEvent::new("message", sender)
            .project(project_id)
            .label(label)
            .payload(json!({"channel": channel, "recipient": recipient, "body": body, "tainted": tainted}));
        if let Some(t) = task_id {
            ev = ev.task(t);
        }
        self.log(ev).await?;
        Ok(id)
    }

    /// Messages a reader with `max_label` clearance may see.
    pub async fn list_messages(
        &self,
        project_id: Uuid,
        channel: Option<&str>,
        max_label: Classification,
        limit: i64,
    ) -> Result<Vec<ChatMessage>> {
        let rs = sqlx::query(
            "SELECT * FROM messages WHERE project_id = $1 AND ($2::text IS NULL OR channel = $2)
               AND classification <= $3
             ORDER BY id DESC LIMIT $4",
        )
        .bind(project_id)
        .bind(channel)
        .bind(max_label.as_i16())
        .bind(if limit <= 0 { 100 } else { limit })
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(message).collect()
    }

    pub async fn messages_for_task(
        &self,
        task_id: Uuid,
        max_label: Classification,
    ) -> Result<Vec<ChatMessage>> {
        let rs = sqlx::query(
            "SELECT * FROM messages WHERE task_id = $1 AND classification <= $2 ORDER BY id LIMIT 50",
        )
        .bind(task_id)
        .bind(max_label.as_i16())
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(message).collect()
    }

    pub async fn add_outbox(
        &self,
        project_id: Uuid,
        task_id: Option<Uuid>,
        destination: &str,
        body: &str,
    ) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "INSERT INTO outbox (project_id, task_id, destination, body) VALUES ($1, $2, $3, $4) RETURNING id",
        )
        .bind(project_id)
        .bind(task_id)
        .bind(destination)
        .bind(body)
        .fetch_one(&self.pool)
        .await?)
    }

    pub async fn list_outbox(&self, project_id: Uuid, limit: i64) -> Result<Vec<OutboxEntry>> {
        let rs =
            sqlx::query("SELECT * FROM outbox WHERE project_id = $1 ORDER BY id DESC LIMIT $2")
                .bind(project_id)
                .bind(if limit <= 0 { 100 } else { limit })
                .fetch_all(&self.pool)
                .await?;
        rs.iter()
            .map(|r| {
                Ok(OutboxEntry {
                    id: r.try_get("id")?,
                    project_id: r.try_get("project_id")?,
                    task_id: r.try_get("task_id")?,
                    destination: r.try_get("destination")?,
                    body: r.try_get("body")?,
                    created_at: r.try_get("created_at")?,
                    delivered_at: r.try_get("delivered_at")?,
                })
            })
            .collect()
    }

    pub async fn set_outbox_label(&self, id: i64, label: Classification) -> Result<()> {
        sqlx::query("UPDATE outbox SET classification = $2 WHERE id = $1")
            .bind(id)
            .bind(label.as_i16())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
