use anyhow::{anyhow, Result};
use cadre_core::{Classification, Project, ProjectStatus, Task, TaskKind, TaskState};
use sqlx::postgres::PgRow;
use sqlx::Row;

pub fn task(r: &PgRow) -> Result<Task> {
    let kind: String = r.try_get("kind")?;
    let state: String = r.try_get("state")?;
    Ok(Task {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        parent_id: r.try_get("parent_id")?,
        title: r.try_get("title")?,
        goal: r.try_get("goal")?,
        acceptance: r.try_get("acceptance")?,
        kind: TaskKind::parse(&kind).ok_or_else(|| anyhow!("unknown task kind {kind}"))?,
        state: TaskState::parse(&state).ok_or_else(|| anyhow!("unknown task state {state}"))?,
        priority: r.try_get("priority")?,
        classification: Classification::from_i16(r.try_get("classification")?),
        high_stakes: r.try_get("high_stakes")?,
        budget_micros: r.try_get("budget_micros")?,
        spent_micros: r.try_get("spent_micros")?,
        owner_agent: r.try_get("owner_agent")?,
        lease_expires_at: r.try_get("lease_expires_at")?,
        attempts: r.try_get("attempts")?,
        review_rounds: r.try_get("review_rounds")?,
        loop_count: r.try_get("loop_count")?,
        escalated: r.try_get("escalated")?,
        checks_passed: r.try_get("checks_passed")?,
        handoff_note: r.try_get("handoff_note")?,
        progress_note: r.try_get("progress_note")?,
        evidence: r.try_get("evidence")?,
        review_notes: r.try_get("review_notes")?,
        branch: r.try_get("branch")?,
        created_by: r.try_get("created_by")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

pub fn project(r: &PgRow) -> Result<Project> {
    let status: String = r.try_get("status")?;
    Ok(Project {
        id: r.try_get("id")?,
        tenant_id: r.try_get("tenant_id")?,
        name: r.try_get("name")?,
        goal: r.try_get("goal")?,
        spec: r.try_get("spec")?,
        spec_version: r.try_get("spec_version")?,
        summary: r.try_get("summary")?,
        budget_micros: r.try_get("budget_micros")?,
        spent_micros: r.try_get("spent_micros")?,
        max_agents: r.try_get("max_agents")?,
        max_agents_cap: r.try_get("max_agents_cap")?,
        status: ProjectStatus::parse(&status)
            .ok_or_else(|| anyhow!("unknown project status {status}"))?,
        repo_path: r.try_get("repo_path")?,
        base_branch: r.try_get("base_branch")?,
        test_command: r.try_get("test_command")?,
        sample_rate: r.try_get("sample_rate")?,
        restricted_names: r.try_get("restricted_names")?,
        require_citations: r.try_get("require_citations")?,
        created_at: r.try_get("created_at")?,
    })
}
