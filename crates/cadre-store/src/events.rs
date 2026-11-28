use anyhow::Result;
use cadre_core::Classification;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use crate::Store;

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub id: i64,
    pub project_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub agent_id: Option<Uuid>,
    pub actor: String,
    pub kind: String,
    pub classification: Classification,
    pub payload: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct NewEvent {
    pub project_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub agent_id: Option<Uuid>,
    pub actor: String,
    pub kind: String,
    pub classification: Classification,
    pub payload: Value,
}

impl NewEvent {
    pub fn new(kind: &str, actor: impl Into<String>) -> Self {
        NewEvent {
            kind: kind.to_string(),
            actor: actor.into(),
            classification: Classification::Public,
            payload: Value::Object(Default::default()),
            ..Default::default()
        }
    }
    pub fn project(mut self, id: Uuid) -> Self {
        self.project_id = Some(id);
        self
    }
    pub fn task(mut self, id: Uuid) -> Self {
        self.task_id = Some(id);
        self
    }
    pub fn agent(mut self, id: Uuid) -> Self {
        self.agent_id = Some(id);
        self
    }
    pub fn label(mut self, c: Classification) -> Self {
        self.classification = c;
        self
    }
    pub fn payload(mut self, v: Value) -> Self {
        self.payload = v;
        self
    }
}

pub(crate) async fn insert_event(conn: &mut PgConnection, ev: &NewEvent) -> Result<i64> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO events (project_id, task_id, agent_id, actor, kind, classification, payload)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(ev.project_id)
    .bind(ev.task_id)
    .bind(ev.agent_id)
    .bind(&ev.actor)
    .bind(&ev.kind)
    .bind(ev.classification.as_i16())
    .bind(&ev.payload)
    .fetch_one(conn)
    .await?;
    Ok(id)
}

#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    pub project_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub agent_id: Option<Uuid>,
    pub kind: Option<String>,
    /// Only events at or below this label (the viewer's clearance).
    pub max_label: Option<Classification>,
    pub after_id: Option<i64>,
    pub limit: i64,
}

impl Store {
    pub async fn log(&self, ev: NewEvent) -> Result<i64> {
        let mut conn = self.pool.acquire().await?;
        insert_event(&mut conn, &ev).await
    }

    pub async fn events(&self, f: &EventFilter) -> Result<Vec<Event>> {
        let limit = if f.limit <= 0 { 200 } else { f.limit };
        let rows = sqlx::query(
            "SELECT * FROM events
             WHERE ($1::uuid IS NULL OR project_id = $1)
               AND ($2::uuid IS NULL OR task_id = $2)
               AND ($3::uuid IS NULL OR agent_id = $3)
               AND ($4::text IS NULL OR kind = $4)
               AND classification <= $5
               AND ($6::bigint IS NULL OR id > $6)
             ORDER BY id DESC LIMIT $7",
        )
        .bind(f.project_id)
        .bind(f.task_id)
        .bind(f.agent_id)
        .bind(&f.kind)
        .bind(f.max_label.unwrap_or(Classification::Restricted).as_i16())
        .bind(f.after_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(Event {
                    id: r.try_get("id")?,
                    project_id: r.try_get("project_id")?,
                    task_id: r.try_get("task_id")?,
                    agent_id: r.try_get("agent_id")?,
                    actor: r.try_get("actor")?,
                    kind: r.try_get("kind")?,
                    classification: Classification::from_i16(r.try_get("classification")?),
                    payload: r.try_get("payload")?,
                    created_at: r.try_get("created_at")?,
                })
            })
            .collect()
    }

    pub async fn count_events(&self, project_id: Uuid, kind: Option<&str>) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "SELECT count(*) FROM events WHERE project_id = $1 AND ($2::text IS NULL OR kind = $2)",
        )
        .bind(project_id)
        .bind(kind)
        .fetch_one(&self.pool)
        .await?)
    }
}
