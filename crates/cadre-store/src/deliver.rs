//! Phase 7 storage: generated artifacts, reconciliation runs, approval
//! notices for interactive channels, and pull requests opened for reviewed work.

use anyhow::{anyhow, Result};
use cadre_core::Classification;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

#[derive(Debug, Clone, Serialize)]
pub struct ArtifactMeta {
    pub id: Uuid,
    pub project_id: Uuid,
    pub task_id: Option<Uuid>,
    pub kind: String,
    pub name: String,
    pub content_type: String,
    pub size: i64,
    pub meta: Value,
    pub classification: Classification,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PullRequest {
    pub task_id: Uuid,
    pub project_id: Uuid,
    pub provider: String,
    pub number: i64,
    pub url: String,
    pub branch: String,
    pub head_sha: String,
    pub state: String,
    pub checks: String,
    pub last_review_id: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PrSettings {
    pub provider: Option<String>,
    pub repo: Option<String>,
    pub remote: Option<String>,
    pub auto_merge: bool,
}

impl Store {
    // ----- artifacts --------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub async fn save_artifact(
        &self,
        project_id: Uuid,
        task_id: Option<Uuid>,
        kind: &str,
        name: &str,
        content_type: &str,
        bytes: &[u8],
        meta: &Value,
        classification: Classification,
        actor: &str,
    ) -> Result<Uuid> {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO artifacts (id, project_id, task_id, kind, name, content_type, bytes, meta, classification, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(id)
        .bind(project_id)
        .bind(task_id)
        .bind(kind)
        .bind(name)
        .bind(content_type)
        .bind(bytes)
        .bind(meta)
        .bind(classification.as_i16())
        .bind(actor)
        .execute(&self.pool)
        .await?;
        let mut ev = NewEvent::new("artifact_created", actor)
            .project(project_id)
            .label(classification)
            .payload(json!({"artifact": id, "kind": kind, "name": name, "bytes": bytes.len()}));
        if let Some(t) = task_id {
            ev = ev.task(t);
        }
        self.log(ev).await?;
        Ok(id)
    }

    pub async fn get_artifact(&self, id: Uuid) -> Result<(ArtifactMeta, Vec<u8>)> {
        let r = sqlx::query("SELECT *, length(bytes)::bigint AS size FROM artifacts WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("artifact {id} not found"))?;
        Ok((artifact_meta(&r)?, r.try_get("bytes")?))
    }

    pub async fn list_artifacts(&self, project_id: Uuid) -> Result<Vec<ArtifactMeta>> {
        let rs = sqlx::query(
            "SELECT id, project_id, task_id, kind, name, content_type, meta, classification, created_by, created_at, length(bytes)::bigint AS size
             FROM artifacts WHERE project_id = $1 ORDER BY created_at DESC LIMIT 200",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(artifact_meta).collect()
    }

    // ----- reconciliation ---------------------------------------------------

    /// Record a reconciliation run and its breaks. Re-running the same source
    /// replaces the earlier result. Returns the run id.
    pub async fn save_recon(
        &self,
        book: &str,
        source: &str,
        as_of: Option<NaiveDate>,
        positions: usize,
        breaks: &[cadre_core::margin::Break],
        actor: &str,
    ) -> Result<Uuid> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM recon_runs WHERE book = $1 AND source = $2")
            .bind(book)
            .bind(source)
            .execute(&mut *tx)
            .await?;
        let id = Uuid::new_v4();
        let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
        for b in breaks {
            *kinds.entry(b.kind.clone()).or_default() += 1;
        }
        sqlx::query("INSERT INTO recon_runs (id, book, source, as_of, positions, breaks, summary, created_by) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)")
            .bind(id)
            .bind(book)
            .bind(source)
            .bind(as_of)
            .bind(positions as i32)
            .bind(breaks.len() as i32)
            .bind(json!(kinds))
            .bind(actor)
            .execute(&mut *tx)
            .await?;
        for b in breaks {
            sqlx::query("INSERT INTO recon_breaks (run_id, instrument, kind, ours, theirs, difference, note) VALUES ($1, $2, $3, $4, $5, $6, $7)")
                .bind(id)
                .bind(&b.instrument)
                .bind(&b.kind)
                .bind(b.ours)
                .bind(b.theirs)
                .bind(b.difference)
                .bind(&b.note)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.log(NewEvent::new("recon_run", actor).payload(json!({"run": id, "book": book, "source": source, "breaks": breaks.len(), "kinds": kinds}))).await?;
        Ok(id)
    }

    pub async fn recon_seen(&self, book: &str, source: &str) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM recon_runs WHERE book = $1 AND source = $2)",
        )
        .bind(book)
        .bind(source)
        .fetch_one(&self.pool)
        .await?)
    }

    pub async fn list_recons(&self, book: &str, limit: i64) -> Result<Vec<Value>> {
        let rs = sqlx::query(
            "SELECT * FROM recon_runs WHERE book = $1 ORDER BY created_at DESC LIMIT $2",
        )
        .bind(book)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        let mut out = vec![];
        for r in rs {
            let id: Uuid = r.try_get("id")?;
            let breaks = sqlx::query(
                "SELECT * FROM recon_breaks WHERE run_id = $1 ORDER BY kind, instrument",
            )
            .bind(id)
            .fetch_all(&self.pool)
            .await?;
            out.push(json!({
                "id": id, "source": r.try_get::<String, _>("source")?, "as_of": r.try_get::<Option<NaiveDate>, _>("as_of")?,
                "positions": r.try_get::<i32, _>("positions")?, "breaks": r.try_get::<i32, _>("breaks")?,
                "summary": r.try_get::<Value, _>("summary")?, "created_at": r.try_get::<DateTime<Utc>, _>("created_at")?,
                "items": breaks.iter().map(|b| Ok(json!({"instrument": b.try_get::<String, _>("instrument")?, "kind": b.try_get::<String, _>("kind")?,
                    "ours": b.try_get::<Option<f64>, _>("ours")?, "theirs": b.try_get::<Option<f64>, _>("theirs")?,
                    "difference": b.try_get::<Option<f64>, _>("difference")?, "note": b.try_get::<String, _>("note")?}))).collect::<Result<Vec<_>>>()?,
            }));
        }
        Ok(out)
    }

    // ----- approval notices ---------------------------------------------------

    /// Pending approvals not yet announced to an interactive channel.
    pub async fn unannounced_approvals(&self) -> Result<Vec<crate::Approval>> {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT a.id FROM approvals a WHERE a.status = 'pending' AND NOT EXISTS (SELECT 1 FROM approval_notices n WHERE n.approval_id = a.id) ORDER BY a.created_at LIMIT 50",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = vec![];
        for id in ids {
            out.push(self.get_approval(id).await?);
        }
        Ok(out)
    }

    pub async fn mark_announced(&self, approval_id: Uuid, outbox_id: Option<i64>) -> Result<()> {
        sqlx::query("INSERT INTO approval_notices (approval_id, outbox_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(approval_id)
            .bind(outbox_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // ----- pull requests ------------------------------------------------------

    pub async fn pr_settings(&self, project_id: Uuid) -> Result<PrSettings> {
        let r = sqlx::query(
            "SELECT pr_provider, pr_repo, pr_remote, pr_auto_merge FROM projects WHERE id = $1",
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(PrSettings {
            provider: r.try_get("pr_provider")?,
            repo: r.try_get("pr_repo")?,
            remote: r.try_get("pr_remote")?,
            auto_merge: r.try_get("pr_auto_merge")?,
        })
    }

    pub async fn set_pr_settings(
        &self,
        project_id: Uuid,
        s: &PrSettings,
        actor: &str,
    ) -> Result<()> {
        sqlx::query("UPDATE projects SET pr_provider = $2, pr_repo = $3, pr_remote = $4, pr_auto_merge = $5 WHERE id = $1")
            .bind(project_id)
            .bind(&s.provider)
            .bind(&s.repo)
            .bind(&s.remote)
            .bind(s.auto_merge)
            .execute(&self.pool)
            .await?;
        self.log(
            NewEvent::new("pr_settings_updated", actor)
                .project(project_id)
                .payload(json!(s)),
        )
        .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn record_pr(
        &self,
        task_id: Uuid,
        project_id: Uuid,
        provider: &str,
        number: i64,
        url: &str,
        branch: &str,
        head_sha: &str,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO pull_requests (task_id, project_id, provider, number, url, branch, head_sha) VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (task_id) DO UPDATE SET number = EXCLUDED.number, url = EXCLUDED.url, head_sha = EXCLUDED.head_sha, state = 'open', checks = 'pending'",
        )
        .bind(task_id)
        .bind(project_id)
        .bind(provider)
        .bind(number)
        .bind(url)
        .bind(branch)
        .bind(head_sha)
        .execute(&self.pool)
        .await?;
        self.log(
            NewEvent::new("pr_opened", "orchestrator")
                .project(project_id)
                .task(task_id)
                .payload(json!({"provider": provider, "number": number, "url": url})),
        )
        .await?;
        Ok(())
    }

    pub async fn get_pr(&self, task_id: Uuid) -> Result<Option<PullRequest>> {
        let r = sqlx::query("SELECT * FROM pull_requests WHERE task_id = $1")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await?;
        r.map(|r| pr(&r)).transpose()
    }

    pub async fn update_pr(
        &self,
        task_id: Uuid,
        state: &str,
        checks: &str,
        last_review_id: Option<i64>,
    ) -> Result<()> {
        sqlx::query("UPDATE pull_requests SET state = $2, checks = $3, last_review_id = coalesce($4, last_review_id), last_checked = now() WHERE task_id = $1")
            .bind(task_id)
            .bind(state)
            .bind(checks)
            .bind(last_review_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn list_prs(&self, project_id: Uuid) -> Result<Vec<PullRequest>> {
        let rs = sqlx::query(
            "SELECT * FROM pull_requests WHERE project_id = $1 ORDER BY created_at DESC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(pr).collect()
    }
}

fn artifact_meta(r: &sqlx::postgres::PgRow) -> Result<ArtifactMeta> {
    Ok(ArtifactMeta {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        task_id: r.try_get("task_id")?,
        kind: r.try_get("kind")?,
        name: r.try_get("name")?,
        content_type: r.try_get("content_type")?,
        size: r.try_get("size")?,
        meta: r.try_get("meta")?,
        classification: Classification::from_i16(r.try_get("classification")?),
        created_by: r.try_get("created_by")?,
        created_at: r.try_get("created_at")?,
    })
}

fn pr(r: &sqlx::postgres::PgRow) -> Result<PullRequest> {
    Ok(PullRequest {
        task_id: r.try_get("task_id")?,
        project_id: r.try_get("project_id")?,
        provider: r.try_get("provider")?,
        number: r.try_get("number")?,
        url: r.try_get("url")?,
        branch: r.try_get("branch")?,
        head_sha: r.try_get("head_sha")?,
        state: r.try_get("state")?,
        checks: r.try_get("checks")?,
        last_review_id: r.try_get("last_review_id")?,
    })
}
