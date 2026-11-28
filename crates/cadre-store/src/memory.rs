//! Project memory: a typed wiki the agents maintain. Every entry carries a
//! classification label and records whether its author had read untrusted
//! content, so privileged agents can treat such entries as data only.

use anyhow::Result;
use cadre_core::Classification;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

pub const MEMORY_KINDS: &[&str] = &[
    "decision",
    "convention",
    "known_issue",
    "glossary",
    "howto",
    "note",
    "summary",
];

#[derive(Debug, Clone, Serialize)]
pub struct MemoryEntry {
    pub id: Uuid,
    pub project_id: Uuid,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub classification: Classification,
    pub tainted: bool,
    pub author: String,
    pub task_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

fn entry(r: &PgRow) -> Result<MemoryEntry> {
    Ok(MemoryEntry {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        kind: r.try_get("kind")?,
        title: r.try_get("title")?,
        body: r.try_get("body")?,
        classification: Classification::from_i16(r.try_get("classification")?),
        tainted: r.try_get("tainted")?,
        author: r.try_get("author")?,
        task_id: r.try_get("task_id")?,
        created_at: r.try_get("created_at")?,
    })
}

impl Store {
    #[allow(clippy::too_many_arguments)]
    pub async fn write_memory(
        &self,
        project_id: Uuid,
        kind: &str,
        title: &str,
        body: &str,
        label: Classification,
        tainted: bool,
        author: &str,
        task_id: Option<Uuid>,
    ) -> Result<Uuid> {
        let kind = if MEMORY_KINDS.contains(&kind) {
            kind
        } else {
            "note"
        };
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO memory_entries (id, project_id, kind, title, body, classification, tainted, author, task_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(id)
        .bind(project_id)
        .bind(kind)
        .bind(title)
        .bind(body)
        .bind(label.as_i16())
        .bind(tainted)
        .bind(author)
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        let mut ev = NewEvent::new("memory_written", author)
            .project(project_id)
            .label(label)
            .payload(json!({"id": id, "kind": kind, "title": title, "tainted": tainted}));
        if let Some(t) = task_id {
            ev = ev.task(t);
        }
        self.log(ev).await?;
        Ok(id)
    }

    /// Keyword search over current entries at or below `max_label`.
    pub async fn search_memory(
        &self,
        project_id: Uuid,
        query: &str,
        max_label: Classification,
        limit: i64,
    ) -> Result<Vec<MemoryEntry>> {
        // Full-text search, any word may match, ranked by relevance; an empty
        // query lists the newest entries.
        let words: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 3)
            .map(|w| w.to_lowercase())
            .take(32)
            .collect();
        let tsq = words.join(" | ");
        let rs = sqlx::query(
            "SELECT * FROM memory_entries
             WHERE project_id = $1 AND classification <= $2 AND superseded_by IS NULL
               AND ($3 = '' OR tsv @@ to_tsquery('english', $3))
             ORDER BY CASE WHEN $3 = '' THEN 0 ELSE ts_rank(tsv, to_tsquery('english', $3)) END DESC,
                      created_at DESC
             LIMIT $4",
        )
        .bind(project_id)
        .bind(max_label.as_i16())
        .bind(&tsq)
        .bind(if limit <= 0 { 10 } else { limit })
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(entry).collect()
    }

    pub async fn list_memory(
        &self,
        project_id: Uuid,
        max_label: Classification,
        limit: i64,
    ) -> Result<Vec<MemoryEntry>> {
        self.search_memory(project_id, "", max_label, limit).await
    }

    /// Retire an entry (for example a wrong decision); it stays in history.
    pub async fn supersede_memory(&self, id: Uuid, by: Uuid) -> Result<()> {
        sqlx::query("UPDATE memory_entries SET superseded_by = $2 WHERE id = $1")
            .bind(id)
            .bind(by)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
