use anyhow::{anyhow, Result};
use cadre_core::{NewProject, Project, ProjectStatus};
use serde_json::json;
use uuid::Uuid;

use crate::events::insert_event;
use crate::{rows, NewEvent, Store, DEFAULT_TENANT};

impl Store {
    pub async fn create_project(&self, p: &NewProject, actor: &str) -> Result<Project> {
        let id = Uuid::new_v4();
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "INSERT INTO projects (id, tenant_id, name, goal, spec, budget_micros, max_agents,
                 max_agents_cap, repo_path, base_branch, test_command, sample_rate, restricted_names)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) RETURNING *",
        )
        .bind(id)
        .bind(DEFAULT_TENANT)
        .bind(&p.name)
        .bind(&p.goal)
        .bind(&p.spec)
        .bind(p.budget_micros)
        .bind(p.max_agents)
        .bind(p.max_agents_cap.max(p.max_agents))
        .bind(&p.repo_path)
        .bind(&p.base_branch)
        .bind(&p.test_command)
        .bind(p.sample_rate)
        .bind(&p.restricted_names)
        .fetch_one(&mut *tx)
        .await?;
        insert_event(
            &mut tx,
            &NewEvent::new("project_created", actor)
                .project(id)
                .payload(json!({"name": p.name, "budget_micros": p.budget_micros, "max_agents": p.max_agents})),
        )
        .await?;
        tx.commit().await?;
        rows::project(&row)
    }

    pub async fn get_project(&self, id: Uuid) -> Result<Project> {
        let row = sqlx::query("SELECT * FROM projects WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("project {id} not found"))?;
        rows::project(&row)
    }

    pub async fn list_projects(&self) -> Result<Vec<Project>> {
        let rs = sqlx::query("SELECT * FROM projects ORDER BY created_at DESC")
            .fetch_all(&self.pool)
            .await?;
        rs.iter().map(rows::project).collect()
    }

    /// Pause, resume or kill a project. Running agents notice at their next step.
    pub async fn set_project_status(
        &self,
        id: Uuid,
        status: ProjectStatus,
        actor: &str,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let n = sqlx::query("UPDATE projects SET status = $2 WHERE id = $1")
            .bind(id)
            .bind(status.as_str())
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(anyhow!("project {id} not found"));
        }
        insert_event(
            &mut tx,
            &NewEvent::new("project_status", actor)
                .project(id)
                .payload(json!({"status": status.as_str()})),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn update_spec(&self, id: Uuid, spec: &str, actor: &str) -> Result<i32> {
        let mut tx = self.pool.begin().await?;
        let version: i32 = sqlx::query_scalar(
            "UPDATE projects SET spec = $2, spec_version = spec_version + 1 WHERE id = $1 RETURNING spec_version",
        )
        .bind(id)
        .bind(spec)
        .fetch_one(&mut *tx)
        .await?;
        insert_event(
            &mut tx,
            &NewEvent::new("spec_updated", actor)
                .project(id)
                .payload(json!({"version": version, "spec": spec})),
        )
        .await?;
        tx.commit().await?;
        Ok(version)
    }

    pub async fn set_summary(&self, id: Uuid, summary: &str) -> Result<()> {
        sqlx::query("UPDATE projects SET summary = $2 WHERE id = $1")
            .bind(id)
            .bind(summary)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_max_agents(&self, id: Uuid, max_agents: i32, actor: &str) -> Result<()> {
        sqlx::query("UPDATE projects SET max_agents = LEAST($2, max_agents_cap) WHERE id = $1")
            .bind(id)
            .bind(max_agents)
            .execute(&self.pool)
            .await?;
        self.log(
            NewEvent::new("max_agents_changed", actor)
                .project(id)
                .payload(json!({"max_agents": max_agents})),
        )
        .await?;
        Ok(())
    }

    pub async fn update_restricted_names(
        &self,
        id: Uuid,
        names: &[String],
        actor: &str,
    ) -> Result<Vec<String>> {
        let cleaned: Vec<String> = names
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let mut tx = self.pool.begin().await?;
        let n = sqlx::query("UPDATE projects SET restricted_names = $2 WHERE id = $1")
            .bind(id)
            .bind(&cleaned)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(anyhow!("project {id} not found"));
        }
        insert_event(
            &mut tx,
            &NewEvent::new("restricted_list_updated", actor)
                .project(id)
                .label(cadre_core::Classification::Restricted)
                .payload(json!({"restricted_names": cleaned})),
        )
        .await?;
        tx.commit().await?;
        Ok(cleaned)
    }

    pub async fn update_limits(
        &self,
        id: Uuid,
        budget_micros: i64,
        max_agents: i32,
        actor: &str,
    ) -> Result<Project> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "UPDATE projects SET budget_micros = $2, max_agents = $3, max_agents_cap = GREATEST(max_agents_cap, $3)
             WHERE id = $1 RETURNING *",
        )
        .bind(id)
        .bind(budget_micros.max(0))
        .bind(max_agents.max(1))
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| anyhow!("project {id} not found"))?;
        insert_event(
            &mut tx,
            &NewEvent::new("project_limits_updated", actor)
                .project(id)
                .payload(
                    json!({"budget_micros": budget_micros.max(0), "max_agents": max_agents.max(1)}),
                ),
        )
        .await?;
        tx.commit().await?;
        rows::project(&row)
    }

    /// Every screened term for a project's restricted list, expanded through
    /// the entity table (names, aliases, tickers, identifiers, subsidiaries).
    pub async fn restricted_terms(&self, project: &Project) -> Result<Vec<cadre_core::Term>> {
        self.expand_restricted(&project.restricted_names).await
    }
}
