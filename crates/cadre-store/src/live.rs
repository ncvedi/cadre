//! Phase 6 storage: poller bookkeeping, per-task execution options, ensembles,
//! red-team runs, message batches, backtest runs and harness failure tags.

use anyhow::{anyhow, bail, Result};
use cadre_core::{Classification, NewTask, TaskKind};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::{NewEvent, Store};

#[derive(Debug, Clone, Default, Serialize)]
pub struct TaskOptions {
    pub model: Option<String>,
    pub as_of: Option<DateTime<Utc>>,
    pub ensemble_id: Option<Uuid>,
    pub member_index: Option<i32>,
    pub prompt_variant: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnsembleMember {
    pub task_id: Uuid,
    pub index: i32,
    pub model: Option<String>,
    pub state: String,
    pub summary: String,
    pub claims: Vec<crate::Claim>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BatchRequestRow {
    pub custom_id: String,
    pub params: Value,
    pub source_id: Option<Uuid>,
    pub status: String,
    pub output_text: Option<String>,
}

impl Store {
    // ----- pollers --------------------------------------------------------

    /// Mark keys as seen; returns the ones that were new.
    pub async fn poller_mark_seen(&self, source: &str, keys: &[String]) -> Result<Vec<String>> {
        if keys.is_empty() {
            return Ok(vec![]);
        }
        Ok(sqlx::query_scalar(
            "INSERT INTO poller_seen (source, key) SELECT $1, k FROM UNNEST($2::text[]) k
             ON CONFLICT DO NOTHING RETURNING key",
        )
        .bind(source)
        .bind(keys)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn poller_has_seen_any(&self, source: &str, prefix: &str) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM poller_seen WHERE source = $1 AND key LIKE $2 || '%')",
        )
        .bind(source)
        .bind(prefix)
        .fetch_one(&self.pool)
        .await?)
    }

    pub async fn poller_record(
        &self,
        name: &str,
        error: Option<&str>,
        stats: &Value,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO poller_state (name, last_run, last_ok, last_error, stats) VALUES ($1, now(), CASE WHEN $2::text IS NULL THEN now() END, $2, $3)
             ON CONFLICT (name) DO UPDATE SET last_run = now(),
                 last_ok = CASE WHEN $2::text IS NULL THEN now() ELSE poller_state.last_ok END,
                 last_error = $2, stats = $3",
        )
        .bind(name)
        .bind(error)
        .bind(stats)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn poller_states(&self) -> Result<Vec<Value>> {
        let rs = sqlx::query("SELECT * FROM poller_state ORDER BY name")
            .fetch_all(&self.pool)
            .await?;
        rs.iter()
            .map(|r| {
                Ok(json!({"name": r.try_get::<String, _>("name")?, "last_run": r.try_get::<Option<DateTime<Utc>>, _>("last_run")?,
                    "last_ok": r.try_get::<Option<DateTime<Utc>>, _>("last_ok")?, "last_error": r.try_get::<Option<String>, _>("last_error")?,
                    "stats": r.try_get::<Value, _>("stats")?}))
            })
            .collect()
    }

    /// Entities with a CIK that coverage depends on: held positions, thesis
    /// criteria, signal triggers that name them, or `attrs.track = true`.
    pub async fn tracked_ciks(&self) -> Result<Vec<(Uuid, String, Option<String>)>> {
        let rs = sqlx::query(
            "SELECT DISTINCT e.id, e.cik, e.ticker FROM entities e
             WHERE e.cik IS NOT NULL AND e.cik <> '' AND (
                 coalesce(e.attrs->>'track', '') = 'true'
                 OR EXISTS (SELECT 1 FROM positions p WHERE p.entity_id = e.id)
                 OR EXISTS (SELECT 1 FROM thesis_criteria c JOIN theses t ON t.id = c.thesis_id WHERE c.entity_id = e.id AND t.status IN ('active', 'at_risk'))
                 OR EXISTS (SELECT 1 FROM triggers t WHERE t.enabled AND (upper(t.filter->>'ticker') = upper(e.ticker) OR t.filter->>'entity' = e.id::text)))
             ORDER BY e.cik",
        )
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| Ok((r.try_get("id")?, r.try_get("cik")?, r.try_get("ticker")?)))
            .collect()
    }

    /// The last two recorded values of a metric for an entity (newest first).
    pub async fn last_two_points(
        &self,
        entity_id: Uuid,
        metric: &str,
    ) -> Result<Vec<(f64, DateTime<Utc>)>> {
        let rs = sqlx::query("SELECT value, valid_at FROM metric_points WHERE entity_id = $1 AND metric = $2 ORDER BY valid_at DESC, known_at DESC LIMIT 2")
            .bind(entity_id)
            .bind(metric)
            .fetch_all(&self.pool)
            .await?;
        rs.iter()
            .map(|r| Ok((r.try_get("value")?, r.try_get("valid_at")?)))
            .collect()
    }

    pub async fn trailing_mean(
        &self,
        entity_id: Uuid,
        metric: &str,
        n: i64,
    ) -> Result<Option<f64>> {
        Ok(sqlx::query_scalar(
            "SELECT avg(value) FROM (SELECT value FROM metric_points WHERE entity_id = $1 AND metric = $2 ORDER BY valid_at DESC LIMIT $3 OFFSET 1) x",
        )
        .bind(entity_id)
        .bind(metric)
        .bind(n)
        .fetch_one(&self.pool)
        .await?)
    }

    // ----- task options -----------------------------------------------------

    pub async fn set_task_options(&self, task_id: Uuid, o: &TaskOptions) -> Result<()> {
        sqlx::query(
            "INSERT INTO task_options (task_id, model, as_of, ensemble_id, member_index, prompt_variant) VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (task_id) DO UPDATE SET model = EXCLUDED.model, as_of = EXCLUDED.as_of, ensemble_id = EXCLUDED.ensemble_id,
                 member_index = EXCLUDED.member_index, prompt_variant = EXCLUDED.prompt_variant",
        )
        .bind(task_id)
        .bind(&o.model)
        .bind(o.as_of)
        .bind(o.ensemble_id)
        .bind(o.member_index)
        .bind(&o.prompt_variant)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Record the model an agent actually runs on (when a task pins one).
    pub async fn set_agent_model(&self, agent_id: Uuid, model: &str) -> Result<()> {
        sqlx::query("UPDATE agents SET model = $2 WHERE id = $1")
            .bind(agent_id)
            .bind(model)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn task_options(&self, task_id: Uuid) -> Result<TaskOptions> {
        let r = sqlx::query("SELECT * FROM task_options WHERE task_id = $1")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match r {
            None => TaskOptions::default(),
            Some(r) => TaskOptions {
                model: r.try_get("model")?,
                as_of: r.try_get("as_of")?,
                ensemble_id: r.try_get("ensemble_id")?,
                member_index: r.try_get("member_index")?,
                prompt_variant: r.try_get("prompt_variant")?,
            },
        })
    }

    // ----- ensembles --------------------------------------------------------

    /// Best-of-N: N independent member tasks (each in its own workspace and
    /// sandbox, optionally on different models or prompt variants) and a
    /// judge task that depends on all of them. Returns (ensemble, members, judge).
    #[allow(clippy::too_many_arguments)]
    pub async fn create_ensemble(
        &self,
        project_id: Uuid,
        title: &str,
        goal: &str,
        acceptance: &str,
        n: usize,
        models: &[String],
        variants: &[String],
        budget_micros_per_member: i64,
        classification: Classification,
        tolerance: f64,
        actor: &str,
    ) -> Result<(Uuid, Vec<Uuid>, Uuid)> {
        if !(2..=12).contains(&n) {
            bail!("an ensemble needs 2 to 12 members");
        }
        let eid = Uuid::new_v4();
        let mut members = vec![];
        for i in 0..n {
            let variant = variants
                .get(i % variants.len().max(1))
                .cloned()
                .filter(|_| !variants.is_empty());
            let mut g = format!(
                "{goal}\n\nYou are member {} of {n} in an independent ensemble: work alone, do not search for or rely on the other members' work. \
                 Record every figure as a verified claim; a judge will reconcile the members' answers.",
                i + 1
            );
            if let Some(v) = &variant {
                g.push_str(&format!("\nApproach for this member: {v}"));
            }
            let mut t = NewTask::new(project_id, format!("{title} [member {}/{n}]", i + 1), g);
            t.kind = TaskKind::Analysis;
            t.acceptance = acceptance.to_string();
            t.classification = classification;
            t.budget_micros = budget_micros_per_member;
            t.created_by = actor.to_string();
            let task = self.create_task(&t).await?;
            let model = models
                .get(i % models.len().max(1))
                .cloned()
                .filter(|_| !models.is_empty());
            self.set_task_options(
                task.id,
                &TaskOptions {
                    model,
                    ensemble_id: Some(eid),
                    member_index: Some(i as i32),
                    prompt_variant: variant,
                    as_of: None,
                },
            )
            .await?;
            members.push(task.id);
        }
        let mut j = NewTask::new(
            project_id,
            format!("{title} [judge]"),
            format!(
                "Ensemble: {eid}\nReconcile {n} independent answers to this question:\n{goal}\n\n\
                 Call ensemble_report to see each member's summary and a mechanical comparison of their verified claims \
                 (agreements, and disagreements beyond {:.0}% tolerance). Resolve each disagreement by reading the sources; \
                 record the figures you stand behind as claims (a member's verified claim can be carried over with formula \"x\" \
                 and inputs {{\"x\": <claim id>}}), and submit a synthesis that states every disagreement explicitly and how you resolved it.",
                tolerance * 100.0
            ),
        );
        j.kind = TaskKind::Synthesis;
        j.acceptance = format!(
            "Every disagreement between members is named and resolved with evidence. {acceptance}"
        );
        j.classification = classification;
        j.budget_micros = budget_micros_per_member;
        j.depends_on = members.clone();
        j.created_by = actor.to_string();
        let judge = self.create_task(&j).await?;
        self.set_task_options(
            judge.id,
            &TaskOptions {
                ensemble_id: Some(eid),
                ..Default::default()
            },
        )
        .await?;
        sqlx::query(
            "INSERT INTO ensembles (id, project_id, title, goal, members, judge_task, models, tolerance, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(eid)
        .bind(project_id)
        .bind(title)
        .bind(goal)
        .bind(&members)
        .bind(judge.id)
        .bind(models)
        .bind(tolerance)
        .bind(actor)
        .execute(&self.pool)
        .await?;
        self.log(
            NewEvent::new("ensemble_created", actor)
                .project(project_id)
                .payload(json!({"ensemble": eid, "members": members, "judge": judge.id, "models": models})),
        )
        .await?;
        Ok((eid, members, judge.id))
    }

    pub async fn ensemble_members(
        &self,
        ensemble_id: Uuid,
    ) -> Result<(Value, Vec<EnsembleMember>)> {
        let e = sqlx::query("SELECT * FROM ensembles WHERE id = $1")
            .bind(ensemble_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("ensemble {ensemble_id} not found"))?;
        let members: Vec<Uuid> = e.try_get("members")?;
        let mut out = vec![];
        for (i, m) in members.iter().enumerate() {
            let t = self.get_task(*m).await?;
            let o = self.task_options(*m).await?;
            let claims = self.claims_for_task(*m).await?;
            out.push(EnsembleMember {
                task_id: *m,
                index: o.member_index.unwrap_or(i as i32),
                model: o.model,
                state: t.state.as_str().to_string(),
                summary: t.progress_note.clone(),
                claims,
            });
        }
        let meta = json!({
            "id": ensemble_id, "title": e.try_get::<String, _>("title")?, "goal": e.try_get::<String, _>("goal")?,
            "judge_task": e.try_get::<Uuid, _>("judge_task")?, "models": e.try_get::<Vec<String>, _>("models")?,
            "tolerance": e.try_get::<f64, _>("tolerance")?, "report": e.try_get::<Option<Value>, _>("report")?,
            "project_id": e.try_get::<Uuid, _>("project_id")?,
        });
        Ok((meta, out))
    }

    pub async fn save_ensemble_report(&self, ensemble_id: Uuid, report: &Value) -> Result<()> {
        sqlx::query("UPDATE ensembles SET report = $2 WHERE id = $1")
            .bind(ensemble_id)
            .bind(report)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn list_ensembles(&self, project_id: Uuid) -> Result<Vec<Value>> {
        let rs = sqlx::query(
            "SELECT e.id, e.title, e.members, e.judge_task, e.models, e.report, e.created_at, t.state AS judge_state
             FROM ensembles e JOIN tasks t ON t.id = e.judge_task WHERE e.project_id = $1 ORDER BY e.created_at DESC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| {
                Ok(json!({"id": r.try_get::<Uuid, _>("id")?, "title": r.try_get::<String, _>("title")?,
                    "members": r.try_get::<Vec<Uuid>, _>("members")?, "judge_task": r.try_get::<Uuid, _>("judge_task")?,
                    "judge_state": r.try_get::<String, _>("judge_state")?, "models": r.try_get::<Vec<String>, _>("models")?,
                    "report": r.try_get::<Option<Value>, _>("report")?, "created_at": r.try_get::<DateTime<Utc>, _>("created_at")?}))
            })
            .collect()
    }

    // ----- red team -----------------------------------------------------------

    /// Open a red-team task against a thesis, a proposal (approval id) or a
    /// task. Returns the task id, or None if one already exists for the target.
    pub async fn create_red_team(
        &self,
        project_id: Uuid,
        target_kind: &str,
        target_id: Uuid,
        context: &str,
        classification: Classification,
        actor: &str,
    ) -> Result<Option<Uuid>> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM red_team_runs WHERE target_kind = $1 AND target_id = $2)",
        )
        .bind(target_kind)
        .bind(target_id)
        .fetch_one(&self.pool)
        .await?;
        if exists {
            return Ok(None);
        }
        let mut t = NewTask::new(
            project_id,
            format!("Red team: {}", context.lines().next().unwrap_or("").chars().take(70).collect::<String>()),
            format!(
                "Red-team target: {target_kind} {target_id}\n{context}\n\n\
                 Build the strongest honest case AGAINST this. Search for disconfirming sources (search_sources, edgar filings, \
                 transcripts), record each contradicting fact as a verified claim quoting its source, and attach it with \
                 add_thesis_evidence direction \"against\" when the target is a thesis. You are scored on verified contradicting \
                 evidence and on distinct sources, not on rhetoric. Then submit a summary ranking the risks."
            ),
        );
        t.kind = TaskKind::RedTeam;
        t.classification = classification;
        t.priority = 50;
        t.acceptance = "Contradicting evidence is recorded as verified claims from distinct sources; the summary ranks the risks.".into();
        t.created_by = actor.to_string();
        let task = self.create_task(&t).await?;
        sqlx::query("INSERT INTO red_team_runs (id, project_id, task_id, target_kind, target_id) VALUES ($1, $2, $3, $4, $5)")
            .bind(Uuid::new_v4())
            .bind(project_id)
            .bind(task.id)
            .bind(target_kind)
            .bind(target_id)
            .execute(&self.pool)
            .await?;
        self.log(
            NewEvent::new("red_team_opened", actor)
                .project(project_id)
                .task(task.id)
                .payload(json!({"target_kind": target_kind, "target_id": target_id})),
        )
        .await?;
        Ok(Some(task.id))
    }

    /// Open red-team tasks for high-stakes targets that have none: active
    /// theses at or above `min_confidence`, pending position proposals, and
    /// high-stakes analysis tasks waiting on review. Returns the tasks created.
    pub async fn spawn_red_teams(&self, min_confidence: f32) -> Result<Vec<Uuid>> {
        let mut out = vec![];
        let theses = sqlx::query(
            "SELECT id, project_id, title, statement, classification FROM theses t
             WHERE status = 'active' AND confidence >= $1
               AND NOT EXISTS (SELECT 1 FROM red_team_runs r WHERE r.target_kind = 'thesis' AND r.target_id = t.id)",
        )
        .bind(min_confidence)
        .fetch_all(&self.pool)
        .await?;
        for r in theses {
            let ctx = format!(
                "Thesis: {}\n{}",
                r.try_get::<String, _>("title")?,
                r.try_get::<String, _>("statement")?
            );
            if let Some(t) = self
                .create_red_team(
                    r.try_get("project_id")?,
                    "thesis",
                    r.try_get("id")?,
                    &ctx,
                    Classification::from_i16(r.try_get("classification")?),
                    "system:red_team",
                )
                .await?
            {
                out.push(t);
            }
        }
        let proposals = sqlx::query(
            "SELECT a.id, a.project_id, a.args FROM approvals a
             WHERE a.tool = 'propose_position' AND a.status = 'pending'
               AND NOT EXISTS (SELECT 1 FROM red_team_runs r WHERE r.target_kind = 'proposal' AND r.target_id = a.id)",
        )
        .fetch_all(&self.pool)
        .await?;
        for r in proposals {
            let args: Value = r.try_get("args")?;
            let ctx = format!(
                "Position proposal: {} {} {} at {}\nRationale: {}",
                args["side"].as_str().unwrap_or(""),
                args["quantity"],
                args["instrument"].as_str().unwrap_or(""),
                args["price"],
                args["rationale"].as_str().unwrap_or("")
            );
            if let Some(t) = self
                .create_red_team(
                    r.try_get("project_id")?,
                    "proposal",
                    r.try_get("id")?,
                    &ctx,
                    Classification::Confidential,
                    "system:red_team",
                )
                .await?
            {
                out.push(t);
            }
        }
        let tasks = sqlx::query(
            "SELECT id, project_id, title, progress_note, classification FROM tasks t
             WHERE high_stakes AND kind = 'analysis' AND state IN ('in_review', 'awaiting_human')
               AND NOT EXISTS (SELECT 1 FROM red_team_runs r WHERE r.target_kind = 'task' AND r.target_id = t.id)",
        )
        .fetch_all(&self.pool)
        .await?;
        for r in tasks {
            let ctx = format!(
                "Analysis: {}\nConclusion under review: {}",
                r.try_get::<String, _>("title")?,
                r.try_get::<String, _>("progress_note")?
            );
            if let Some(t) = self
                .create_red_team(
                    r.try_get("project_id")?,
                    "task",
                    r.try_get("id")?,
                    &ctx,
                    Classification::from_i16(r.try_get("classification")?),
                    "system:red_team",
                )
                .await?
            {
                out.push(t);
            }
        }
        Ok(out)
    }

    /// Score finished red-team runs: 2 points per verified contradicting
    /// claim, 1 per distinct contradicting source, 0.5 per unverified
    /// "against" note. Returns the scored runs.
    pub async fn score_red_teams(&self) -> Result<Vec<Value>> {
        let rs = sqlx::query(
            "SELECT r.id, r.task_id, r.target_kind, r.target_id, r.project_id FROM red_team_runs r JOIN tasks t ON t.id = r.task_id
             WHERE r.scored_at IS NULL AND t.state IN ('done', 'cancelled')",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = vec![];
        for r in rs {
            let id: Uuid = r.try_get("id")?;
            let task_id: Uuid = r.try_get("task_id")?;
            let kind: String = r.try_get("target_kind")?;
            let target: Uuid = r.try_get("target_id")?;
            let claims = self.claims_for_task(task_id).await?;
            let verified: Vec<_> = claims.iter().filter(|c| c.status == "verified").collect();
            let mut sources: std::collections::HashSet<Uuid> =
                verified.iter().filter_map(|c| c.source_id).collect();
            let (against, verified_against): (i64, i64) = if kind == "thesis" {
                let row = sqlx::query(
                    "SELECT count(*) AS n, count(*) FILTER (WHERE c.status = 'verified') AS v,
                            coalesce(array_agg(DISTINCT c.source_id) FILTER (WHERE c.source_id IS NOT NULL), '{}') AS srcs
                     FROM thesis_evidence e LEFT JOIN claims c ON c.id = e.claim_id
                     WHERE e.thesis_id = $1 AND e.direction = 'against'
                       AND e.author IN (SELECT 'agent:' || a.id::text FROM agents a WHERE a.task_id = $2)",
                )
                .bind(target)
                .bind(task_id)
                .fetch_one(&self.pool)
                .await?;
                let srcs: Vec<Uuid> = row.try_get("srcs")?;
                sources.extend(srcs);
                (row.try_get("n")?, row.try_get("v")?)
            } else {
                (verified.len() as i64, verified.len() as i64)
            };
            let score = 2.0 * verified_against.max(verified.len() as i64) as f64
                + sources.len() as f64
                + 0.5 * (against - verified_against).max(0) as f64;
            sqlx::query(
                "UPDATE red_team_runs SET score = $2, contradicting_sources = $3, against_evidence = $4, verified_against = $5, scored_at = now() WHERE id = $1",
            )
            .bind(id)
            .bind(score)
            .bind(sources.len() as i32)
            .bind(against as i32)
            .bind(verified_against as i32)
            .execute(&self.pool)
            .await?;
            let v = json!({"run": id, "task": task_id, "target_kind": kind, "target_id": target, "score": score,
                           "contradicting_sources": sources.len(), "against_evidence": against, "verified_against": verified_against});
            self.log(
                NewEvent::new("red_team_scored", "system:red_team")
                    .project(r.try_get("project_id")?)
                    .task(task_id)
                    .payload(v.clone()),
            )
            .await?;
            out.push(v);
        }
        Ok(out)
    }

    pub async fn red_team_runs(&self, project_id: Uuid) -> Result<Vec<Value>> {
        let rs = sqlx::query(
            "SELECT r.*, t.state, t.title FROM red_team_runs r JOIN tasks t ON t.id = r.task_id WHERE r.project_id = $1 ORDER BY r.created_at DESC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| {
                Ok(json!({"id": r.try_get::<Uuid, _>("id")?, "task_id": r.try_get::<Uuid, _>("task_id")?, "title": r.try_get::<String, _>("title")?,
                    "state": r.try_get::<String, _>("state")?, "target_kind": r.try_get::<String, _>("target_kind")?,
                    "target_id": r.try_get::<Uuid, _>("target_id")?, "score": r.try_get::<Option<f64>, _>("score")?,
                    "contradicting_sources": r.try_get::<Option<i32>, _>("contradicting_sources")?,
                    "verified_against": r.try_get::<Option<i32>, _>("verified_against")?}))
            })
            .collect()
    }

    // ----- batches --------------------------------------------------------------

    pub async fn create_batch_job(
        &self,
        project_id: Option<Uuid>,
        name: &str,
        model: &str,
        requests: &[(String, Value, Option<Uuid>)],
        actor: &str,
    ) -> Result<Uuid> {
        if requests.is_empty() {
            bail!("a batch needs at least one request");
        }
        if requests.len() > 100_000 {
            bail!("a batch may hold at most 100,000 requests");
        }
        let id = Uuid::new_v4();
        let mut tx = self.pool.begin().await?;
        sqlx::query("INSERT INTO batch_jobs (id, project_id, name, model, request_count, created_by) VALUES ($1, $2, $3, $4, $5, $6)")
            .bind(id)
            .bind(project_id)
            .bind(name)
            .bind(model)
            .bind(requests.len() as i32)
            .bind(actor)
            .execute(&mut *tx)
            .await?;
        for (cid, params, src) in requests {
            sqlx::query("INSERT INTO batch_requests (job_id, custom_id, params, source_id) VALUES ($1, $2, $3, $4)")
                .bind(id)
                .bind(cid)
                .bind(params)
                .bind(src)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    pub async fn batch_job(&self, id: Uuid) -> Result<Value> {
        let r = sqlx::query("SELECT * FROM batch_jobs WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("batch {id} not found"))?;
        Ok(json!({
            "id": id, "project_id": r.try_get::<Option<Uuid>, _>("project_id")?, "name": r.try_get::<String, _>("name")?,
            "provider_id": r.try_get::<Option<String>, _>("provider_id")?, "status": r.try_get::<String, _>("status")?,
            "model": r.try_get::<String, _>("model")?, "request_count": r.try_get::<i32, _>("request_count")?,
            "succeeded": r.try_get::<i32, _>("succeeded")?, "errored": r.try_get::<i32, _>("errored")?,
            "cost_micros": r.try_get::<i64, _>("cost_micros")?, "error": r.try_get::<Option<String>, _>("error")?,
            "created_at": r.try_get::<DateTime<Utc>, _>("created_at")?, "ended_at": r.try_get::<Option<DateTime<Utc>>, _>("ended_at")?,
        }))
    }

    pub async fn batch_jobs_active(&self) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar("SELECT id FROM batch_jobs WHERE status IN ('pending', 'submitted', 'in_progress') ORDER BY created_at")
            .fetch_all(&self.pool)
            .await?)
    }

    pub async fn list_batch_jobs(&self, limit: i64) -> Result<Vec<Value>> {
        let ids: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM batch_jobs ORDER BY created_at DESC LIMIT $1")
                .bind(limit)
                .fetch_all(&self.pool)
                .await?;
        let mut out = vec![];
        for id in ids {
            out.push(self.batch_job(id).await?);
        }
        Ok(out)
    }

    pub async fn batch_requests(&self, job_id: Uuid) -> Result<Vec<BatchRequestRow>> {
        let rs = sqlx::query("SELECT custom_id, params, source_id, status, output_text FROM batch_requests WHERE job_id = $1 ORDER BY custom_id")
            .bind(job_id)
            .fetch_all(&self.pool)
            .await?;
        rs.iter()
            .map(|r| {
                Ok(BatchRequestRow {
                    custom_id: r.try_get("custom_id")?,
                    params: r.try_get("params")?,
                    source_id: r.try_get("source_id")?,
                    status: r.try_get("status")?,
                    output_text: r.try_get("output_text")?,
                })
            })
            .collect()
    }

    pub async fn batch_set_status(
        &self,
        id: Uuid,
        status: &str,
        provider_id: Option<&str>,
        error: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE batch_jobs SET status = $2, provider_id = coalesce($3, provider_id), error = $4,
                 submitted_at = CASE WHEN $2 = 'submitted' THEN now() ELSE submitted_at END,
                 ended_at = CASE WHEN $2 IN ('ended', 'failed', 'canceled') THEN now() ELSE ended_at END
             WHERE id = $1",
        )
        .bind(id)
        .bind(status)
        .bind(provider_id)
        .bind(error)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn batch_record_result(
        &self,
        job_id: Uuid,
        custom_id: &str,
        status: &str,
        result: &Value,
        output_text: Option<&str>,
        usage: &Value,
        cost_micros: i64,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE batch_requests SET status = $3, result = $4, output_text = $5, usage = $6, cost_micros = $7 WHERE job_id = $1 AND custom_id = $2",
        )
        .bind(job_id)
        .bind(custom_id)
        .bind(status)
        .bind(result)
        .bind(output_text)
        .bind(usage)
        .bind(cost_micros)
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "UPDATE batch_jobs j SET succeeded = (SELECT count(*) FROM batch_requests r WHERE r.job_id = j.id AND r.status = 'succeeded'),
                 errored = (SELECT count(*) FROM batch_requests r WHERE r.job_id = j.id AND r.status IN ('errored', 'expired', 'canceled')),
                 cost_micros = (SELECT coalesce(sum(cost_micros), 0) FROM batch_requests r WHERE r.job_id = j.id)
             WHERE j.id = $1",
        )
        .bind(job_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    // ----- backtests --------------------------------------------------------------

    pub async fn create_backtest(&self, name: &str, config: &Value, actor: &str) -> Result<Uuid> {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO backtest_runs (id, name, config, created_by) VALUES ($1, $2, $3, $4)",
        )
        .bind(id)
        .bind(name)
        .bind(config)
        .bind(actor)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    pub async fn finish_backtest(&self, id: Uuid, report: &Value) -> Result<()> {
        sqlx::query("UPDATE backtest_runs SET status = 'finished', report = $2, finished_at = now() WHERE id = $1")
            .bind(id)
            .bind(report)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn get_backtest(&self, id: Uuid) -> Result<Value> {
        let r = sqlx::query("SELECT * FROM backtest_runs WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("backtest {id} not found"))?;
        Ok(
            json!({"id": id, "name": r.try_get::<String, _>("name")?, "config": r.try_get::<Value, _>("config")?,
                  "status": r.try_get::<String, _>("status")?, "report": r.try_get::<Option<Value>, _>("report")?,
                  "created_at": r.try_get::<DateTime<Utc>, _>("created_at")?}),
        )
    }

    // ----- harness: failure taxonomy -------------------------------------------

    /// Tag every finished agent session in a project with its failure modes,
    /// then return counts by tag and role, the tokens and dollars each mode
    /// burned, and the tools that errored most.
    pub async fn failure_taxonomy(&self, project_id: Uuid) -> Result<Value> {
        // Derive tags from agent outcomes and the event log, idempotently.
        sqlx::query(
            "INSERT INTO session_tags (agent_id, task_id, project_id, tag, detail)
             SELECT a.id, a.task_id, a.project_id,
                    CASE WHEN a.stopped_reason ILIKE 'Looped%' THEN 'looped'
                         WHEN a.stopped_reason ILIKE '%stall%' THEN 'stalled'
                         WHEN a.stopped_reason ILIKE 'Budget%' THEN 'budget_exhausted'
                         WHEN a.stopped_reason ILIKE 'Refused%' THEN 'refused'
                         WHEN a.stopped_reason ILIKE '%lease%' THEN 'lost_lease'
                         WHEN a.stopped_reason ILIKE 'Failed%' THEN 'failed' END,
                    jsonb_build_object('reason', a.stopped_reason)
             FROM agents a WHERE a.project_id = $1 AND a.status <> 'running'
               AND (a.stopped_reason ILIKE 'Looped%' OR a.stopped_reason ILIKE '%stall%' OR a.stopped_reason ILIKE 'Budget%' OR a.stopped_reason ILIKE 'Refused%'
                    OR a.stopped_reason ILIKE '%lease%' OR a.stopped_reason ILIKE 'Failed%')
             ON CONFLICT DO NOTHING",
        )
        .bind(project_id)
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "INSERT INTO session_tags (agent_id, task_id, project_id, tag, detail)
             SELECT e.agent_id, max(e.task_id::text)::uuid, $1, 'citation_rejected', jsonb_build_object('count', count(*))
             FROM events e WHERE e.project_id = $1 AND e.kind = 'tool_call' AND e.agent_id IS NOT NULL
               AND e.payload->>'tool' = 'submit_for_review' AND (e.payload->>'is_error')::boolean
               AND (e.payload->>'result' ILIKE '%not backed by a verified claim%' OR e.payload->>'result' ILIKE '%claims are not verified%'
                    OR e.payload->>'result' ILIKE '%must record their key figures%')
             GROUP BY e.agent_id ON CONFLICT DO NOTHING",
        )
        .bind(project_id)
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "INSERT INTO session_tags (agent_id, task_id, project_id, tag, detail)
             SELECT e.agent_id, max(e.task_id::text)::uuid, $1, 'tool_errors', jsonb_build_object('count', count(*))
             FROM events e WHERE e.project_id = $1 AND e.kind = 'tool_call' AND e.agent_id IS NOT NULL AND (e.payload->>'is_error')::boolean
             GROUP BY e.agent_id HAVING count(*) >= 3 ON CONFLICT DO NOTHING",
        )
        .bind(project_id)
        .execute(&self.pool)
        .await?;
        // Reviewer rejection: the worker session that submitted work later sent back.
        sqlx::query(
            "INSERT INTO session_tags (agent_id, task_id, project_id, tag, detail)
             SELECT DISTINCT ON (s.agent_id) s.agent_id, s.task_id, $1, 'reviewer_rejected', jsonb_build_object('notes', r.payload->>'notes')
             FROM events s JOIN events r ON r.task_id = s.task_id AND r.kind = 'reviewed' AND NOT coalesce((r.payload->>'approve')::boolean, true)
                  AND r.id > s.id
             WHERE s.project_id = $1 AND s.kind = 'submitted_for_review' AND s.agent_id IS NOT NULL
             ORDER BY s.agent_id, r.id ON CONFLICT DO NOTHING",
        )
        .bind(project_id)
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "INSERT INTO session_tags (agent_id, task_id, project_id, tag)
             SELECT a.id, a.task_id, a.project_id, 'clean' FROM agents a
             WHERE a.project_id = $1 AND a.status <> 'running' AND NOT EXISTS (SELECT 1 FROM session_tags t WHERE t.agent_id = a.id AND t.tag <> 'clean')
             ON CONFLICT DO NOTHING",
        )
        .bind(project_id)
        .execute(&self.pool)
        .await?;
        let by_tag = sqlx::query(
            "SELECT t.tag, a.role, count(*) AS sessions,
                    coalesce(sum((SELECT sum(cost_micros) FROM agent_steps s WHERE s.agent_id = a.id)), 0)::bigint AS cost_micros,
                    coalesce(sum((SELECT sum(s.tokens_in + s.tokens_out + s.cache_read + s.cache_write) FROM agent_steps s WHERE s.agent_id = a.id)), 0)::bigint AS tokens
             FROM session_tags t JOIN agents a ON a.id = t.agent_id WHERE t.project_id = $1
             GROUP BY t.tag, a.role ORDER BY t.tag, a.role",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        let tools = sqlx::query(
            "SELECT payload->>'tool' AS tool, count(*) AS errors FROM events
             WHERE project_id = $1 AND kind = 'tool_call' AND (payload->>'is_error')::boolean
             GROUP BY 1 ORDER BY 2 DESC LIMIT 10",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(json!({
            "by_tag": by_tag.iter().map(|r| Ok(json!({"tag": r.try_get::<String, _>("tag")?, "role": r.try_get::<String, _>("role")?,
                "sessions": r.try_get::<i64, _>("sessions")?, "cost_micros": r.try_get::<i64, _>("cost_micros")?,
                "tokens": r.try_get::<i64, _>("tokens")?}))).collect::<Result<Vec<_>>>()?,
            "erroring_tools": tools.iter().map(|r| Ok(json!({"tool": r.try_get::<Option<String>, _>("tool")?, "errors": r.try_get::<i64, _>("errors")?}))).collect::<Result<Vec<_>>>()?,
        }))
    }
}
