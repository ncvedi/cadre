//! What an agent sees at the start of a session: a stable system prompt (cached
//! across every agent with the same role and clearance) and a task brief built
//! from the board, the project spec, the handoff note and relevant memory —
//! never the previous session's transcript.

use anyhow::Result;
use cadre_core::role::COMMON_RULES;
use cadre_core::{micros_to_usd, Classification, Project, RoleConfig, Task, TaskState};
use cadre_store::Store;

pub fn system_prompt(role: &RoleConfig, clearance: Classification) -> String {
    // Keep this byte-stable: it is the prompt-cache prefix. Task details go in the brief.
    format!(
        "ROLE: {}\n\n{}\n\n{}\n\nData clearance for this session: {}. You only see data at or below it.",
        role.name, role.prompt, COMMON_RULES, clearance
    )
}

fn section(out: &mut String, title: &str, body: &str) {
    if body.trim().is_empty() {
        return;
    }
    out.push_str("\n## ");
    out.push_str(title);
    out.push('\n');
    out.push_str(body.trim());
    out.push('\n');
}

pub struct TaskBrief {
    pub text: String,
    pub max_label: Classification,
    pub tainted: bool,
}

pub async fn task_brief(
    store: &Store,
    role: &RoleConfig,
    project: &Project,
    task: &Task,
) -> Result<TaskBrief> {
    let mut b = format!(
        "# Your task\nTask id: {}\nTitle: {}\nKind: {}\nState: {}\nClassification: {}\nReview round: {}\nAttempt: {}\nEscalated: {}\nBudget: ${:.2} used of ${:.2}\nGoal: {}\n",
        task.id,
        task.title,
        task.kind,
        task.state,
        task.classification,
        task.review_rounds,
        task.attempts,
        if task.state == TaskState::Escalated { "yes" } else { "no" },
        micros_to_usd(task.spent_micros),
        micros_to_usd(task.budget_micros),
        task.goal,
    );
    section(
        &mut b,
        "Acceptance criteria",
        if task.acceptance.is_empty() {
            "(none given: use the goal)"
        } else {
            &task.acceptance
        },
    );
    section(
        &mut b,
        "Project",
        &format!("Name: {}\nProject goal: {}", project.name, project.goal),
    );
    section(
        &mut b,
        &format!("Project spec (version {})", project.spec_version),
        &project.spec,
    );
    section(&mut b, "Project summary", &project.summary);
    section(
        &mut b,
        "Handoff note from the previous session",
        &task.handoff_note,
    );
    section(&mut b, "Review notes", &task.review_notes);

    if role.name == "reviewer" || task.state == TaskState::Escalated {
        section(
            &mut b,
            "Work submitted",
            &format!(
                "Summary: {}\nEvidence: {}",
                task.progress_note, task.evidence
            ),
        );
    }

    if role.name == "reviewer"
        || task.state == TaskState::Escalated
        || !task.review_notes.is_empty()
    {
        let claims = store.claims_for_task(task.id).await?;
        if !claims.is_empty() {
            let lines = claims
                .iter()
                .map(|c| {
                    if c.tainted {
                        // Typed fields only: the statement came from a session that read untrusted text.
                        format!("- {}", c.typed_view())
                    } else {
                        format!(
                            "- [{}] {} | value={} {} period={} source={} {}| check: {}",
                            c.status,
                            c.statement,
                            c.value.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
                            c.unit.as_deref().unwrap_or(""),
                            c.period.as_deref().unwrap_or("-"),
                            c.source_id
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| "-".into()),
                            c.formula
                                .as_deref()
                                .map(|f| format!("formula={f} "))
                                .unwrap_or_default(),
                            c.verify_note
                        )
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            section(&mut b, "Claims recorded (mechanically verified)", &lines);
        }
    }

    if task.kind.is_planning() || task.state == TaskState::Escalated {
        let children = store.children(task.id).await?;
        let lines = if children.is_empty() {
            "none".to_string()
        } else {
            children
                .iter()
                .map(|c| {
                    format!(
                        "- [{}] {} ({}) — {}",
                        c.state,
                        c.title,
                        c.id,
                        c.progress_note.lines().next().unwrap_or("")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        section(&mut b, "Subtasks", &lines);
    }

    let memory = store
        .search_memory(
            project.id,
            &format!("{} {}", task.title, task.goal),
            role.clearance,
            5,
        )
        .await?;
    let mut max_label = task.classification;
    let mut tainted = false;
    if !memory.is_empty() {
        let text = memory
            .iter()
            .map(|m| {
                if m.classification > max_label {
                    max_label = m.classification;
                }
                if m.tainted {
                    tainted = true;
                }
                let body = format!("[{}] {}: {}", m.kind, m.title, m.body);
                if m.tainted {
                    format!("<untrusted source=\"project memory\">{body}</untrusted>")
                } else {
                    body
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        section(&mut b, "Relevant project memory", &text);
    }

    let next = match (role.name.as_str(), task.state) {
        ("reviewer", _) => "Check the work against every acceptance criterion yourself, then call approve or request_changes.",
        (_, TaskState::Escalated) => "This task was escalated. Read why, then call resolve_escalation (retry with clearer instructions, or cancel) or escalate it to a person.",
        _ if task.kind.is_planning() => "If there are no subtasks, create them, then call wait_for_subtasks. If all subtasks are done, check the result against the goal and call submit_for_review.",
        _ => "Do the task, check your work, then call submit_for_review with evidence.",
    };
    section(&mut b, "What to do now", next);
    Ok(TaskBrief {
        text: b,
        max_label,
        tainted,
    })
}

pub const HANDOFF_REQUEST: &str = "Write a handoff note for the next session, which will not see this conversation. \
Use five numbered parts: 1. what the task is and what done means; 2. what has been done, with file paths; \
3. what was tried and failed, and why; 4. the next three steps; 5. open questions and who was asked. \
Reply with the note only and do not call any tools.";
