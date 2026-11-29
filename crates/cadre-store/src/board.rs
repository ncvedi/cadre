//! The task board: claims, leases, dependencies and every state transition.
//!
//! Claims are atomic (`FOR UPDATE SKIP LOCKED`), so two agents never take the
//! same task. A claim is a lease with a heartbeat; a lease that expires returns
//! the task to the board. Every transition writes an event in the same
//! transaction as the change.

use anyhow::{anyhow, bail, Result};
use cadre_core::{ClaimRule, Classification, NewTask, Task, TaskKind, TaskState};
use serde_json::{json, Value};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use crate::events::insert_event;
use crate::{rows, NewEvent, Store};

/// After this many failed review rounds a task escalates to its manager.
pub const MAX_REVIEW_ROUNDS: i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewOutcome {
    Done,
    MergeQueue,
    AwaitingHuman,
    ChangesNeeded,
    Escalated,
}

impl ReviewOutcome {
    pub fn state(&self) -> TaskState {
        match self {
            ReviewOutcome::Done => TaskState::Done,
            ReviewOutcome::MergeQueue => TaskState::MergeQueue,
            ReviewOutcome::AwaitingHuman => TaskState::AwaitingHuman,
            ReviewOutcome::ChangesNeeded => TaskState::ChangesNeeded,
            ReviewOutcome::Escalated => TaskState::Escalated,
        }
    }
}

async fn lock_task(conn: &mut PgConnection, id: Uuid) -> Result<Task> {
    let row = sqlx::query("SELECT * FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| anyhow!("task {id} not found"))?;
    rows::task(&row)
}

async fn set_state(conn: &mut PgConnection, id: Uuid, state: TaskState) -> Result<()> {
    sqlx::query(
        "UPDATE tasks SET state = $2, owner_agent = NULL, lease_expires_at = NULL, updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(state.as_str())
    .execute(conn)
    .await?;
    Ok(())
}

/// Mark a task done, sample work tasks for human checking, and record the event.
async fn finish_done(conn: &mut PgConnection, task: &Task, actor: &str) -> Result<()> {
    set_state(&mut *conn, task.id, TaskState::Done).await?;
    if !task.kind.is_planning() {
        sqlx::query(
            "INSERT INTO samples (task_id, project_id)
             SELECT $1, $2 WHERE random() < (SELECT sample_rate FROM projects WHERE id = $2)
             ON CONFLICT DO NOTHING",
        )
        .bind(task.id)
        .bind(task.project_id)
        .execute(&mut *conn)
        .await?;
    }
    insert_event(
        conn,
        &NewEvent::new("task_done", actor)
            .project(task.project_id)
            .task(task.id)
            .label(task.classification),
    )
    .await?;
    Ok(())
}

impl Store {
    pub async fn create_task(&self, t: &NewTask) -> Result<Task> {
        if t.title.trim().is_empty() {
            bail!("task title is empty");
        }
        let id = Uuid::new_v4();
        let mut tx = self.pool.begin().await?;

        // Budgets nest: a child can never get more than its parent has left.
        let mut budget = t.budget_micros;
        if let Some(parent) = t.parent_id {
            let p = lock_task(&mut tx, parent).await?;
            if p.project_id != t.project_id {
                bail!("parent task belongs to another project");
            }
            budget = budget.min((p.budget_micros - p.spent_micros).max(0));
        }

        let row = sqlx::query(
            "INSERT INTO tasks (id, project_id, parent_id, title, goal, acceptance, kind, state,
                 priority, classification, high_stakes, budget_micros, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 'created', $8, $9, $10, $11, $12) RETURNING *",
        )
        .bind(id)
        .bind(t.project_id)
        .bind(t.parent_id)
        .bind(&t.title)
        .bind(&t.goal)
        .bind(&t.acceptance)
        .bind(t.kind.as_str())
        .bind(t.priority)
        .bind(t.classification.as_i16())
        .bind(t.high_stakes)
        .bind(budget)
        .bind(&t.created_by)
        .fetch_one(&mut *tx)
        .await?;

        for dep in &t.depends_on {
            if *dep == id {
                bail!("a task cannot depend on itself");
            }
            sqlx::query("INSERT INTO task_deps (task_id, depends_on) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind(id)
                .bind(dep)
                .execute(&mut *tx)
                .await?;
        }

        insert_event(
            &mut tx,
            &NewEvent::new("task_created", t.created_by.clone())
                .project(t.project_id)
                .task(id)
                .label(t.classification)
                .payload(json!({
                    "title": t.title,
                    "kind": t.kind.as_str(),
                    "parent_id": t.parent_id,
                    "depends_on": t.depends_on,
                    "budget_micros": budget,
                })),
        )
        .await?;
        tx.commit().await?;
        let _ = row;
        self.promote_ready().await?;
        self.get_task(id).await
    }

    pub async fn get_task(&self, id: Uuid) -> Result<Task> {
        let row = sqlx::query("SELECT * FROM tasks WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| anyhow!("task {id} not found"))?;
        rows::task(&row)
    }

    pub async fn list_tasks(
        &self,
        project_id: Uuid,
        state: Option<TaskState>,
        max_label: Classification,
        limit: i64,
    ) -> Result<Vec<Task>> {
        let rs = sqlx::query(
            "SELECT * FROM tasks WHERE project_id = $1 AND ($2::text IS NULL OR state = $2)
               AND classification <= $3
             ORDER BY created_at LIMIT $4",
        )
        .bind(project_id)
        .bind(state.map(|s| s.as_str()))
        .bind(max_label.as_i16())
        .bind(if limit <= 0 { 10_000 } else { limit })
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(rows::task).collect()
    }

    pub async fn children(&self, id: Uuid) -> Result<Vec<Task>> {
        let rs = sqlx::query("SELECT * FROM tasks WHERE parent_id = $1 ORDER BY created_at")
            .bind(id)
            .fetch_all(&self.pool)
            .await?;
        rs.iter().map(rows::task).collect()
    }

    pub async fn dependencies(&self, id: Uuid) -> Result<Vec<Task>> {
        let rs = sqlx::query(
            "SELECT t.* FROM task_deps d JOIN tasks t ON t.id = d.depends_on WHERE d.task_id = $1",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(rows::task).collect()
    }

    pub async fn count_by_state(&self, project_id: Uuid) -> Result<Vec<(String, i64)>> {
        let rs = sqlx::query(
            "SELECT state, count(*) AS n FROM tasks WHERE project_id = $1 GROUP BY state ORDER BY state",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| Ok((r.try_get("state")?, r.try_get("n")?)))
            .collect()
    }

    /// Move tasks whose dependencies are all done to Ready. Tasks depending on a
    /// cancelled task escalate instead of waiting forever. Returns how many moved.
    pub async fn promote_ready(&self) -> Result<u64> {
        let escalated: i64 = sqlx::query_scalar(
            "WITH p AS (
                UPDATE tasks t SET state = 'escalated', escalated = true,
                    review_notes = 'A dependency was cancelled.', updated_at = now()
                WHERE t.state IN ('created', 'blocked') AND t.owner_agent IS NULL
                  AND EXISTS (SELECT 1 FROM task_deps d JOIN tasks x ON x.id = d.depends_on
                              WHERE d.task_id = t.id AND x.state = 'cancelled')
                RETURNING t.id, t.project_id),
             e AS (INSERT INTO events (project_id, task_id, actor, kind)
                   SELECT project_id, id, 'board', 'dependency_cancelled' FROM p)
             SELECT count(*) FROM p",
        )
        .fetch_one(&self.pool)
        .await?;
        let promoted: i64 = sqlx::query_scalar(
            "WITH p AS (
                UPDATE tasks t SET state = 'ready', updated_at = now()
                WHERE t.state IN ('created', 'blocked') AND t.owner_agent IS NULL
                  AND NOT EXISTS (SELECT 1 FROM task_deps d JOIN tasks x ON x.id = d.depends_on
                                  WHERE d.task_id = t.id AND x.state <> 'done')
                RETURNING t.id, t.project_id),
             e AS (INSERT INTO events (project_id, task_id, actor, kind)
                   SELECT project_id, id, 'board', 'task_ready' FROM p)
             SELECT count(*) FROM p",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok((promoted + escalated) as u64)
    }

    /// Atomically claim the highest-priority task this rule allows. Critical-path
    /// tasks (ones many others depend on) go first.
    pub async fn claim_next(
        &self,
        project_id: Option<Uuid>,
        rule: &ClaimRule,
        clearance: Classification,
        agent_id: Uuid,
        lease_secs: f64,
    ) -> Result<Option<Task>> {
        let (states, kinds) = rule.pairs();
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "WITH c AS (
                SELECT t.id FROM tasks t JOIN projects p ON p.id = t.project_id
                WHERE p.status = 'active' AND t.owner_agent IS NULL
                  AND (t.state, t.kind) IN (SELECT * FROM UNNEST($1::text[], $2::text[]))
                  AND t.classification <= $3
                  AND ($4::uuid IS NULL OR t.project_id = $4)
                  AND (NOT $5 OR t.checks_passed)
                  AND NOT (t.state = 'escalated' AND t.spent_micros >= t.budget_micros)
                ORDER BY (t.priority + t.dependents) DESC, t.created_at
                LIMIT 1
                FOR UPDATE OF t SKIP LOCKED)
             UPDATE tasks t SET owner_agent = $6,
                 lease_expires_at = now() + make_interval(secs => $7),
                 state = CASE WHEN t.state IN ('ready', 'changes_needed') THEN 'working' ELSE t.state END,
                 attempts = t.attempts + CASE WHEN t.state IN ('ready', 'changes_needed') THEN 1 ELSE 0 END,
                 updated_at = now()
             FROM c WHERE t.id = c.id
             RETURNING t.*",
        )
        .bind(&states)
        .bind(&kinds)
        .bind(clearance.as_i16())
        .bind(project_id)
        .bind(rule.require_checks)
        .bind(agent_id)
        .bind(lease_secs)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.rollback().await?;
            return Ok(None);
        };
        let task = rows::task(&row)?;
        insert_event(
            &mut tx,
            &NewEvent::new("task_claimed", format!("agent:{agent_id}"))
                .project(task.project_id)
                .task(task.id)
                .agent(agent_id)
                .label(task.classification)
                .payload(json!({"state": task.state.as_str(), "attempt": task.attempts})),
        )
        .await?;
        tx.commit().await?;
        Ok(Some(task))
    }

    /// Claim up to `limit` tasks in one statement, each for a new agent id
    /// (returned as the task's `owner_agent`). Used by the orchestrator to start
    /// many agents per tick; the claim events are written in the same statement.
    pub async fn claim_batch(
        &self,
        project_id: Uuid,
        rule: &ClaimRule,
        clearance: Classification,
        limit: i64,
        lease_secs: f64,
    ) -> Result<Vec<Task>> {
        if limit <= 0 {
            return Ok(vec![]);
        }
        let mut conn = self.pool.acquire().await?;
        claim_batch_on(&mut conn, project_id, rule, clearance, limit, lease_secs).await
    }

    /// Claim work for one role within the project's agent cap, counted in the
    /// database so the cap holds across every orchestrator process sharing it.
    /// A per-project advisory lock serializes concurrent claimers, and the new
    /// agents are recorded in the same transaction, so two processes can never
    /// both see room for the last slot.
    #[allow(clippy::too_many_arguments)]
    pub async fn claim_capped(
        &self,
        project_id: Uuid,
        role: &str,
        model: &str,
        rule: &ClaimRule,
        clearance: Classification,
        max_agents: i64,
        process_free: i64,
        lease_secs: f64,
    ) -> Result<Vec<Task>> {
        if process_free <= 0 || max_agents <= 0 {
            return Ok(vec![]);
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 7))")
            .bind(project_id)
            .execute(&mut *tx)
            .await?;
        let running: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM agents WHERE project_id = $1 AND status IN ('running', 'stopping')",
        )
        .bind(project_id)
        .fetch_one(&mut *tx)
        .await?;
        let limit = (max_agents - running).min(process_free);
        if limit <= 0 {
            tx.commit().await?;
            return Ok(vec![]);
        }
        let tasks = claim_batch_on(&mut tx, project_id, rule, clearance, limit, lease_secs).await?;
        if !tasks.is_empty() {
            let ids: Vec<Uuid> = tasks.iter().filter_map(|t| t.owner_agent).collect();
            let task_ids: Vec<Uuid> = tasks.iter().map(|t| t.id).collect();
            let labels: Vec<i16> = tasks.iter().map(|t| t.classification.as_i16()).collect();
            sqlx::query(
                "WITH a AS (
                    INSERT INTO agents (id, project_id, role, task_id, status, clearance, max_label, model)
                    SELECT id, $4, $5, task_id, 'running', $6, label, $7
                    FROM UNNEST($1::uuid[], $2::uuid[], $3::smallint[]) AS x(id, task_id, label)
                    RETURNING id, task_id)
                 INSERT INTO events (project_id, task_id, agent_id, actor, kind, payload)
                 SELECT $4, task_id, id, 'orchestrator', 'agent_started',
                        jsonb_build_object('role', $5::text, 'model', $7::text)
                 FROM a",
            )
            .bind(&ids)
            .bind(&task_ids)
            .bind(&labels)
            .bind(project_id)
            .bind(role)
            .bind(clearance.as_i16())
            .bind(model)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(tasks)
    }

    /// Extend a lease. Returns false if the agent no longer owns the task.
    pub async fn heartbeat(&self, task_id: Uuid, agent_id: Uuid, lease_secs: f64) -> Result<bool> {
        let n = sqlx::query(
            "UPDATE tasks SET lease_expires_at = now() + make_interval(secs => $3)
             WHERE id = $1 AND owner_agent = $2",
        )
        .bind(task_id)
        .bind(agent_id)
        .bind(lease_secs)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(n == 1)
    }

    /// Return tasks with expired leases to the board. Returns (task, agent) pairs.
    pub async fn reap_leases(&self) -> Result<Vec<(Uuid, Option<Uuid>)>> {
        let rs = sqlx::query(
            "WITH old AS (
                SELECT id, project_id, owner_agent FROM tasks
                WHERE lease_expires_at < now() FOR UPDATE SKIP LOCKED),
             upd AS (
                UPDATE tasks t SET owner_agent = NULL, lease_expires_at = NULL,
                    state = CASE WHEN t.state = 'working' THEN 'ready' ELSE t.state END,
                    updated_at = now()
                FROM old WHERE t.id = old.id RETURNING t.id),
             ev AS (INSERT INTO events (project_id, task_id, agent_id, actor, kind)
                    SELECT project_id, id, owner_agent, 'board', 'lease_expired' FROM old)
             SELECT id, owner_agent FROM old",
        )
        .fetch_all(&self.pool)
        .await?;
        rs.iter()
            .map(|r| Ok((r.try_get("id")?, r.try_get("owner_agent")?)))
            .collect()
    }

    /// Give a task back to the board in `to` state, optionally with a handoff note.
    /// Releasing to Ready only moves tasks that were being worked on; a reviewer
    /// or manager that stops leaves the task in its current state (in review,
    /// escalated) for the next one.
    pub async fn release(
        &self,
        task_id: Uuid,
        agent_id: Uuid,
        to: TaskState,
        handoff: Option<&str>,
        reason: &str,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "UPDATE tasks SET owner_agent = NULL, lease_expires_at = NULL,
                 state = CASE WHEN $3 = 'ready' AND state <> 'working' THEN state ELSE $3 END,
                 handoff_note = COALESCE($4, handoff_note), updated_at = now()
             WHERE id = $1 AND owner_agent = $2 RETURNING project_id, classification",
        )
        .bind(task_id)
        .bind(agent_id)
        .bind(to.as_str())
        .bind(handoff)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.rollback().await?;
            return Ok(false);
        };
        let project_id: Uuid = row.try_get("project_id")?;
        insert_event(
            &mut tx,
            &NewEvent::new("task_released", format!("agent:{agent_id}"))
                .project(project_id)
                .task(task_id)
                .agent(agent_id)
                .label(Classification::from_i16(row.try_get("classification")?))
                .payload(json!({"to": to.as_str(), "reason": reason, "handoff": handoff})),
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    pub async fn update_progress(&self, task_id: Uuid, agent_id: Uuid, note: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let task = lock_task(&mut tx, task_id).await?;
        if task.owner_agent != Some(agent_id) {
            bail!("you do not hold this task");
        }
        sqlx::query("UPDATE tasks SET progress_note = $2, updated_at = now() WHERE id = $1")
            .bind(task_id)
            .bind(note)
            .execute(&mut *tx)
            .await?;
        insert_event(
            &mut tx,
            &NewEvent::new("progress", format!("agent:{agent_id}"))
                .project(task.project_id)
                .task(task_id)
                .agent(agent_id)
                .label(task.classification)
                .payload(json!({"note": note})),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn set_handoff(&self, task_id: Uuid, note: &str) -> Result<()> {
        sqlx::query("UPDATE tasks SET handoff_note = $2, updated_at = now() WHERE id = $1")
            .bind(task_id)
            .bind(note)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_branch(&self, task_id: Uuid, branch: &str) -> Result<()> {
        sqlx::query("UPDATE tasks SET branch = $2 WHERE id = $1")
            .bind(task_id)
            .bind(branch)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Working → In review. Code tasks with automated checks wait for them first.
    pub async fn submit_for_review(
        &self,
        task_id: Uuid,
        agent_id: Uuid,
        summary: &str,
        evidence: &Value,
        needs_checks: bool,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let task = lock_task(&mut tx, task_id).await?;
        if task.owner_agent != Some(agent_id) || task.state != TaskState::Working {
            bail!("you can only submit a task you are working on");
        }
        sqlx::query(
            "UPDATE tasks SET state = 'in_review', owner_agent = NULL, lease_expires_at = NULL,
                 progress_note = $2, evidence = $3, checks_passed = $4, updated_at = now()
             WHERE id = $1",
        )
        .bind(task_id)
        .bind(summary)
        .bind(evidence)
        .bind(!needs_checks)
        .execute(&mut *tx)
        .await?;
        insert_event(
            &mut tx,
            &NewEvent::new("submitted_for_review", format!("agent:{agent_id}"))
                .project(task.project_id)
                .task(task_id)
                .agent(agent_id)
                .label(task.classification)
                .payload(
                    json!({"summary": summary, "evidence": evidence, "needs_checks": needs_checks}),
                ),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Tasks in review whose automated checks have not run yet.
    pub async fn tasks_needing_checks(&self) -> Result<Vec<Task>> {
        let rs = sqlx::query(
            "SELECT * FROM tasks WHERE state = 'in_review' AND NOT checks_passed AND owner_agent IS NULL
             ORDER BY updated_at LIMIT 100",
        )
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(rows::task).collect()
    }

    /// Record the result of automated checks (tests, linters) run by the verification service.
    pub async fn record_checks(
        &self,
        task_id: Uuid,
        passed: bool,
        output: &str,
    ) -> Result<TaskState> {
        let mut tx = self.pool.begin().await?;
        let task = lock_task(&mut tx, task_id).await?;
        if task.state != TaskState::InReview {
            bail!("task is not in review");
        }
        let next = if passed {
            sqlx::query("UPDATE tasks SET checks_passed = true, updated_at = now() WHERE id = $1")
                .bind(task_id)
                .execute(&mut *tx)
                .await?;
            TaskState::InReview
        } else {
            let rounds = task.review_rounds + 1;
            let next = if rounds >= MAX_REVIEW_ROUNDS {
                TaskState::Escalated
            } else {
                TaskState::ChangesNeeded
            };
            sqlx::query(
                "UPDATE tasks SET state = $2, review_rounds = $3, escalated = $4,
                     review_notes = $5, updated_at = now() WHERE id = $1",
            )
            .bind(task_id)
            .bind(next.as_str())
            .bind(rounds)
            .bind(next == TaskState::Escalated)
            .bind(format!("Automated checks failed:\n{output}"))
            .execute(&mut *tx)
            .await?;
            next
        };
        insert_event(
            &mut tx,
            &NewEvent::new("checks_ran", "verification")
                .project(task.project_id)
                .task(task_id)
                .label(task.classification)
                .payload(json!({"passed": passed, "output": truncate(output, 4000), "next": next.as_str()})),
        )
        .await?;
        tx.commit().await?;
        Ok(next)
    }

    /// A reviewer's verdict. Approval routes to a human for high-stakes tasks, to
    /// the merge queue for code in a repository, and otherwise to Done.
    pub async fn review(
        &self,
        task_id: Uuid,
        reviewer: Uuid,
        approve: bool,
        notes: &str,
        has_repo: bool,
    ) -> Result<ReviewOutcome> {
        let mut tx = self.pool.begin().await?;
        let task = lock_task(&mut tx, task_id).await?;
        if task.owner_agent != Some(reviewer) || task.state != TaskState::InReview {
            bail!("you can only review a task you claimed for review");
        }
        let outcome = if approve {
            if task.high_stakes {
                ReviewOutcome::AwaitingHuman
            } else if task.kind == TaskKind::Code && has_repo {
                ReviewOutcome::MergeQueue
            } else {
                ReviewOutcome::Done
            }
        } else if task.review_rounds + 1 >= MAX_REVIEW_ROUNDS {
            ReviewOutcome::Escalated
        } else {
            ReviewOutcome::ChangesNeeded
        };
        sqlx::query(
            "UPDATE tasks SET review_notes = $2,
                 review_rounds = review_rounds + CASE WHEN $3 THEN 0 ELSE 1 END,
                 escalated = escalated OR $4
             WHERE id = $1",
        )
        .bind(task_id)
        .bind(notes)
        .bind(approve)
        .bind(outcome == ReviewOutcome::Escalated)
        .execute(&mut *tx)
        .await?;
        insert_event(
            &mut tx,
            &NewEvent::new("reviewed", format!("agent:{reviewer}"))
                .project(task.project_id)
                .task(task_id)
                .agent(reviewer)
                .label(task.classification)
                .payload(json!({"approve": approve, "notes": notes, "outcome": outcome.state().as_str()})),
        )
        .await?;
        if outcome == ReviewOutcome::Done {
            finish_done(&mut tx, &task, &format!("agent:{reviewer}")).await?;
        } else {
            set_state(&mut tx, task_id, outcome.state()).await?;
        }
        tx.commit().await?;
        if outcome == ReviewOutcome::Done {
            self.promote_ready().await?;
        }
        Ok(outcome)
    }

    /// A person's decision on a task waiting for human approval.
    pub async fn human_decide(
        &self,
        task_id: Uuid,
        approve: bool,
        by: &str,
        notes: &str,
        has_repo: bool,
    ) -> Result<TaskState> {
        let mut tx = self.pool.begin().await?;
        let task = lock_task(&mut tx, task_id).await?;
        if task.state != TaskState::AwaitingHuman {
            bail!("task is not waiting for a human decision");
        }
        let next = if !approve {
            TaskState::ChangesNeeded
        } else if task.kind == TaskKind::Code && has_repo {
            TaskState::MergeQueue
        } else {
            TaskState::Done
        };
        sqlx::query("UPDATE tasks SET review_notes = $2 WHERE id = $1")
            .bind(task_id)
            .bind(notes)
            .execute(&mut *tx)
            .await?;
        insert_event(
            &mut tx,
            &NewEvent::new("human_decision", format!("human:{by}"))
                .project(task.project_id)
                .task(task_id)
                .label(task.classification)
                .payload(json!({"approve": approve, "notes": notes, "next": next.as_str()})),
        )
        .await?;
        if next == TaskState::Done {
            finish_done(&mut tx, &task, &format!("human:{by}")).await?;
        } else {
            set_state(&mut tx, task_id, next).await?;
        }
        tx.commit().await?;
        if next == TaskState::Done {
            self.promote_ready().await?;
        }
        Ok(next)
    }

    pub async fn merge_queue(&self) -> Result<Vec<Task>> {
        let rs = sqlx::query(
            "SELECT * FROM tasks WHERE state = 'merge_queue' ORDER BY updated_at LIMIT 100",
        )
        .fetch_all(&self.pool)
        .await?;
        rs.iter().map(rows::task).collect()
    }

    /// Result from the merge queue: merged (Done) or sent back with the failure attached.
    pub async fn merge_result(
        &self,
        task_id: Uuid,
        merged: bool,
        detail: &str,
    ) -> Result<TaskState> {
        let mut tx = self.pool.begin().await?;
        let task = lock_task(&mut tx, task_id).await?;
        if task.state != TaskState::MergeQueue {
            bail!("task is not in the merge queue");
        }
        insert_event(
            &mut tx,
            &NewEvent::new("merge_result", "merge_queue")
                .project(task.project_id)
                .task(task_id)
                .label(task.classification)
                .payload(json!({"merged": merged, "detail": truncate(detail, 4000)})),
        )
        .await?;
        let next = if merged {
            finish_done(&mut tx, &task, "merge_queue").await?;
            TaskState::Done
        } else {
            sqlx::query(
                "UPDATE tasks SET review_notes = $2, review_rounds = review_rounds + 1, checks_passed = false
                 WHERE id = $1",
            )
            .bind(task_id)
            .bind(format!("Merge failed:\n{detail}"))
            .execute(&mut *tx)
            .await?;
            set_state(&mut tx, task_id, TaskState::ChangesNeeded).await?;
            TaskState::ChangesNeeded
        };
        tx.commit().await?;
        if merged {
            self.promote_ready().await?;
        }
        Ok(next)
    }

    /// The agent's task waits for other tasks. It returns to Ready automatically.
    pub async fn block_on(
        &self,
        task_id: Uuid,
        agent_id: Uuid,
        deps: &[Uuid],
        reason: &str,
    ) -> Result<()> {
        if deps.is_empty() {
            bail!("block_on needs at least one task id");
        }
        let mut tx = self.pool.begin().await?;
        let task = lock_task(&mut tx, task_id).await?;
        if task.owner_agent != Some(agent_id) {
            bail!("you do not hold this task");
        }
        for dep in deps {
            if *dep == task_id {
                bail!("a task cannot wait on itself");
            }
            let dep_project: Option<Uuid> =
                sqlx::query_scalar("SELECT project_id FROM tasks WHERE id = $1")
                    .bind(dep)
                    .fetch_optional(&mut *tx)
                    .await?;
            if dep_project != Some(task.project_id) {
                bail!("task {dep} is not in this project");
            }
            // Refuse dependency cycles: they would block both tasks forever.
            let cycle: bool = sqlx::query_scalar(
                "WITH RECURSIVE up(id) AS (
                    SELECT depends_on FROM task_deps WHERE task_id = $1
                    UNION SELECT d.depends_on FROM task_deps d JOIN up ON d.task_id = up.id)
                 SELECT EXISTS (SELECT 1 FROM up WHERE id = $2)",
            )
            .bind(dep)
            .bind(task_id)
            .fetch_one(&mut *tx)
            .await?;
            if cycle {
                bail!("waiting on {dep} would create a dependency cycle");
            }
            sqlx::query("INSERT INTO task_deps (task_id, depends_on) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind(task_id)
                .bind(dep)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("UPDATE tasks SET handoff_note = $2 WHERE id = $1")
            .bind(task_id)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
        set_state(&mut tx, task_id, TaskState::Blocked).await?;
        insert_event(
            &mut tx,
            &NewEvent::new("blocked", format!("agent:{agent_id}"))
                .project(task.project_id)
                .task(task_id)
                .agent(agent_id)
                .label(task.classification)
                .payload(json!({"on": deps, "reason": reason})),
        )
        .await?;
        tx.commit().await?;
        self.promote_ready().await?;
        Ok(())
    }

    /// A planning task waits on all of its unfinished children.
    pub async fn wait_for_children(&self, task_id: Uuid, agent_id: Uuid) -> Result<usize> {
        let open: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM tasks WHERE parent_id = $1 AND state NOT IN ('done', 'cancelled')",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await?;
        if open.is_empty() {
            bail!("there are no unfinished subtasks to wait for");
        }
        self.block_on(task_id, agent_id, &open, "Waiting for subtasks to finish.")
            .await?;
        Ok(open.len())
    }

    /// Hand a task up: to the managers (`Escalated`) or to a person (`AwaitingHuman`).
    pub async fn escalate(
        &self,
        task_id: Uuid,
        agent_id: Uuid,
        reason: &str,
        to_human: bool,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let task = lock_task(&mut tx, task_id).await?;
        if task.owner_agent != Some(agent_id) {
            bail!("you do not hold this task");
        }
        let to = if to_human {
            TaskState::AwaitingHuman
        } else {
            TaskState::Escalated
        };
        sqlx::query("UPDATE tasks SET escalated = true, review_notes = $2 WHERE id = $1")
            .bind(task_id)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
        set_state(&mut tx, task_id, to).await?;
        insert_event(
            &mut tx,
            &NewEvent::new("escalated", format!("agent:{agent_id}"))
                .project(task.project_id)
                .task(task_id)
                .agent(agent_id)
                .label(task.classification)
                .payload(json!({"reason": reason, "to": to.as_str()})),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Orchestrator-side escalation (budget exhausted, repeated loops, refusals).
    pub async fn force_escalate(&self, task_id: Uuid, reason: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let task = lock_task(&mut tx, task_id).await?;
        if task.state.is_terminal() {
            return Ok(());
        }
        sqlx::query("UPDATE tasks SET escalated = true, review_notes = $2 WHERE id = $1")
            .bind(task_id)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
        set_state(&mut tx, task_id, TaskState::Escalated).await?;
        insert_event(
            &mut tx,
            &NewEvent::new("escalated", "orchestrator")
                .project(task.project_id)
                .task(task_id)
                .label(task.classification)
                .payload(json!({"reason": reason, "to": "escalated"})),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// A manager (or person) resolves an escalated task: retry with a note, or cancel.
    pub async fn resolve_escalation(
        &self,
        task_id: Uuid,
        by: Option<Uuid>,
        retry: bool,
        note: &str,
        actor: &str,
    ) -> Result<TaskState> {
        let mut tx = self.pool.begin().await?;
        let task = lock_task(&mut tx, task_id).await?;
        if !matches!(task.state, TaskState::Escalated | TaskState::AwaitingHuman) {
            bail!("task is not escalated");
        }
        if let Some(agent) = by {
            if task.owner_agent != Some(agent) {
                bail!("you do not hold this escalation");
            }
        }
        let next = if retry {
            TaskState::Ready
        } else {
            TaskState::Cancelled
        };
        sqlx::query(
            "UPDATE tasks SET escalated = false, review_rounds = 0, loop_count = 0, checks_passed = false,
                 handoff_note = CASE WHEN $2 = '' THEN handoff_note
                                     ELSE handoff_note || E'\\n\\nResolution: ' || $2 END
             WHERE id = $1",
        )
        .bind(task_id)
        .bind(note)
        .execute(&mut *tx)
        .await?;
        set_state(&mut tx, task_id, next).await?;
        insert_event(
            &mut tx,
            &NewEvent::new("escalation_resolved", actor)
                .project(task.project_id)
                .task(task_id)
                .label(task.classification)
                .payload(json!({"retry": retry, "note": note})),
        )
        .await?;
        tx.commit().await?;
        self.promote_ready().await?;
        Ok(next)
    }

    pub async fn bump_loop_count(&self, task_id: Uuid) -> Result<i32> {
        Ok(sqlx::query_scalar(
            "UPDATE tasks SET loop_count = loop_count + 1 WHERE id = $1 RETURNING loop_count",
        )
        .bind(task_id)
        .fetch_one(&self.pool)
        .await?)
    }

    pub async fn cancel_task(&self, task_id: Uuid, actor: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let task = lock_task(&mut tx, task_id).await?;
        set_state(&mut tx, task_id, TaskState::Cancelled).await?;
        insert_event(
            &mut tx,
            &NewEvent::new("task_cancelled", actor)
                .project(task.project_id)
                .task(task_id)
                .label(task.classification),
        )
        .await?;
        tx.commit().await?;
        self.promote_ready().await?;
        Ok(())
    }

    /// Tasks in active projects that agents can still pick up or are working on.
    /// Blocked tasks and tasks waiting for a person do not count.
    pub async fn claimable_or_in_flight(&self, projects: Option<&[Uuid]>) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "SELECT count(*) FROM tasks t JOIN projects p ON p.id = t.project_id
             WHERE p.status = 'active'
               AND ($1::uuid[] IS NULL OR t.project_id = ANY($1))
               AND t.state IN ('ready', 'working', 'in_review', 'changes_needed', 'merge_queue', 'escalated')",
        )
        .bind(projects)
        .fetch_one(&self.pool)
        .await?)
    }

    /// Why this task may not spend more, if anything: the task, any ancestor, or
    /// the project is at its budget.
    pub async fn budget_block(&self, task_id: Uuid) -> Result<Option<String>> {
        let row = sqlx::query(
            "WITH RECURSIVE chain AS (
                SELECT id, parent_id, title, budget_micros, spent_micros FROM tasks WHERE id = $1
                UNION ALL
                SELECT t.id, t.parent_id, t.title, t.budget_micros, t.spent_micros
                FROM tasks t JOIN chain c ON t.id = c.parent_id)
             SELECT
                (SELECT title FROM chain WHERE spent_micros >= budget_micros LIMIT 1) AS over_task,
                (p.spent_micros >= p.budget_micros) AS over_project
             FROM tasks t JOIN projects p ON p.id = t.project_id WHERE t.id = $1",
        )
        .bind(task_id)
        .fetch_one(&self.pool)
        .await?;
        let over_task: Option<String> = row.try_get("over_task")?;
        let over_project: bool = row.try_get("over_project")?;
        Ok(if over_project {
            Some("the project budget is used up".into())
        } else {
            over_task.map(|t| format!("the budget for task \"{t}\" is used up"))
        })
    }
}

pub(crate) fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [truncated {} bytes]", &s[..end], s.len() - end)
}

/// The batched claim statement, on any connection (pool or transaction).
async fn claim_batch_on(
    conn: &mut sqlx::PgConnection,
    project_id: Uuid,
    rule: &ClaimRule,
    clearance: Classification,
    limit: i64,
    lease_secs: f64,
) -> Result<Vec<Task>> {
    let (states, kinds) = rule.pairs();
    let rs = sqlx::query(
        "WITH c AS (
            SELECT t.id FROM tasks t JOIN projects p ON p.id = t.project_id
            WHERE p.status = 'active' AND t.owner_agent IS NULL
              AND (t.state, t.kind) IN (SELECT * FROM UNNEST($1::text[], $2::text[]))
              AND t.classification <= $3
              AND t.project_id = $4
              AND (NOT $5 OR t.checks_passed)
              -- An escalated task whose budget is spent waits for a person: a
              -- manager's own calls are charged to it and could never resolve it.
              AND NOT (t.state = 'escalated' AND t.spent_micros >= t.budget_micros)
            ORDER BY (t.priority + t.dependents) DESC, t.created_at
            LIMIT $6
            FOR UPDATE OF t SKIP LOCKED),
         u AS (
            UPDATE tasks t SET owner_agent = gen_random_uuid(),
                lease_expires_at = now() + make_interval(secs => $7),
                state = CASE WHEN t.state IN ('ready', 'changes_needed') THEN 'working' ELSE t.state END,
                attempts = t.attempts + CASE WHEN t.state IN ('ready', 'changes_needed') THEN 1 ELSE 0 END,
                updated_at = now()
            FROM c WHERE t.id = c.id
            RETURNING t.*),
         e AS (
            INSERT INTO events (project_id, task_id, agent_id, actor, kind, classification, payload)
            SELECT project_id, id, owner_agent, 'agent:' || owner_agent, 'task_claimed', classification,
                   jsonb_build_object('state', state, 'attempt', attempts)
            FROM u)
         SELECT * FROM u",
    )
    .bind(&states)
    .bind(&kinds)
    .bind(clearance.as_i16())
    .bind(project_id)
    .bind(rule.require_checks)
    .bind(limit)
    .bind(lease_secs)
    .fetch_all(&mut *conn)
    .await?;
    rs.iter().map(rows::task).collect()
}
