//! Pods: separate investment teams on one cluster, isolated by Postgres
//! row-level security.
//!
//! A pod-scoped store sets the session variable `cadre.pod` on every pooled
//! connection; the policies in migration 0010 then hide every project (and
//! everything belonging to a project) outside that pod, in the database, for
//! every query. To make the barrier binding, connect as a role that is not a
//! superuser (superusers bypass row-level security); `CADRE_DB_ROLE` switches
//! each connection to such a role with `SET ROLE` after connecting.

use std::time::Duration;

use anyhow::{bail, Result};
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, Row};
use uuid::Uuid;

use crate::{NewEvent, Store};

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl Store {
    /// A connection pool scoped to one pod (and optionally switched to a
    /// non-superuser database role so row-level security binds).
    pub async fn connect_pod(
        url: &str,
        max_connections: u32,
        pod: Option<&str>,
        role: Option<&str>,
    ) -> Result<Self> {
        if let Some(p) = pod {
            if !valid_name(p) {
                bail!("invalid pod name {p:?}");
            }
        }
        if let Some(r) = role {
            if !valid_name(r) {
                bail!("invalid role name {r:?}");
            }
        }
        let pod = pod.map(String::from);
        let role = role.map(String::from);
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(30))
            .after_connect(move |conn, _| {
                let pod = pod.clone();
                let role = role.clone();
                Box::pin(async move {
                    if let Some(r) = &role {
                        conn.execute(format!("SET ROLE \"{r}\"").as_str()).await?;
                    }
                    if let Some(p) = &pod {
                        sqlx::query("SELECT set_config('cadre.pod', $1, false)")
                            .bind(p)
                            .execute(&mut *conn)
                            .await?;
                    }
                    Ok(())
                })
            })
            .connect(url)
            .await?;
        Ok(Store { pool })
    }

    /// The pod this connection is scoped to, if any.
    pub async fn current_pod(&self) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT cadre_current_pod()")
            .fetch_one(&self.pool)
            .await?)
    }

    pub async fn create_pod(
        &self,
        name: &str,
        max_agents: i32,
        description: &str,
        actor: &str,
    ) -> Result<()> {
        if !valid_name(name) {
            bail!("pod names are letters, digits, - and _ (at most 63)");
        }
        sqlx::query(
            "INSERT INTO pods (name, max_agents, description, created_by) VALUES ($1, $2, $3, $4)
             ON CONFLICT (name) DO UPDATE SET max_agents = EXCLUDED.max_agents, description = EXCLUDED.description",
        )
        .bind(name)
        .bind(max_agents)
        .bind(description)
        .bind(actor)
        .execute(&self.pool)
        .await?;
        self.log(
            NewEvent::new("pod_saved", actor)
                .payload(json!({"pod": name, "max_agents": max_agents})),
        )
        .await?;
        Ok(())
    }

    pub async fn list_pods(&self) -> Result<Vec<Value>> {
        let rs = sqlx::query(
            "SELECT p.name, p.max_agents, p.description,
                    (SELECT count(*) FROM projects j WHERE j.pod = p.name) AS projects,
                    (SELECT count(*) FROM agents a JOIN projects j ON j.id = a.project_id WHERE j.pod = p.name AND a.status = 'running') AS running
             FROM pods p ORDER BY p.name",
        )
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| {
                Ok(json!({"name": r.try_get::<String, _>("name")?, "max_agents": r.try_get::<i32, _>("max_agents")?,
                          "description": r.try_get::<String, _>("description")?, "projects": r.try_get::<i64, _>("projects")?,
                          "running": r.try_get::<i64, _>("running")?}))
            })
            .collect()
    }

    pub async fn set_project_pod(
        &self,
        project_id: Uuid,
        pod: Option<&str>,
        actor: &str,
    ) -> Result<()> {
        sqlx::query("UPDATE projects SET pod = $2 WHERE id = $1")
            .bind(project_id)
            .bind(pod)
            .execute(&self.pool)
            .await?;
        self.log(
            NewEvent::new("project_pod_set", actor)
                .project(project_id)
                .payload(json!({"pod": pod})),
        )
        .await?;
        Ok(())
    }

    /// Free agent slots for a pod under its fair-share cap (None: unlimited).
    pub async fn pod_free_slots(&self, pod: &str) -> Result<Option<i64>> {
        let r = sqlx::query(
            "SELECT p.max_agents,
                    (SELECT count(*) FROM agents a JOIN projects j ON j.id = a.project_id WHERE j.pod = p.name AND a.status = 'running') AS running
             FROM pods p WHERE p.name = $1",
        )
        .bind(pod)
        .fetch_optional(&self.pool)
        .await?;
        Ok(match r {
            Some(r) => Some(
                (r.try_get::<i32, _>("max_agents")? as i64 - r.try_get::<i64, _>("running")?)
                    .max(0),
            ),
            None => None,
        })
    }
}
