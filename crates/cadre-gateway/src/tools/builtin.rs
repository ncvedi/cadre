//! Built-in tools: board, review, planning, memory, messaging, files,
//! commands, web fetch and the external-send placeholder.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use cadre_core::{
    micros_to_usd, usd_to_micros, Classification, NewTask, TaskKind, TaskState, ToolSpec,
};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{Tool, ToolCx, ToolOutput, TurnEnd};
use crate::sandbox::resolve_in;

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required, "additionalProperties": false})
}

fn parse<T: DeserializeOwned>(v: Value) -> Result<T> {
    let v = if v.is_null() { json!({}) } else { v };
    serde_json::from_value(v).map_err(|e| anyhow!("invalid input: {e}"))
}

fn workspace<'a>(cx: &'a ToolCx<'_>) -> Result<&'a Path> {
    cx.workspace
        .ok_or_else(|| anyhow!("this role has no workspace"))
}

macro_rules! tool {
    ($ty:ident, $name:literal, $desc:expr, $schema:expr, |$cx:ident, $input:ident| $body:block) => {
        pub struct $ty;
        #[async_trait]
        impl Tool for $ty {
            fn spec(&self) -> ToolSpec {
                ToolSpec { name: $name.into(), description: $desc.into(), input_schema: $schema }
            }
            #[allow(unused_variables)]
            async fn call(&self, $cx: &ToolCx<'_>, $input: Value) -> Result<ToolOutput> $body
        }
    };
}

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(GetTask),
        Arc::new(ListTasks),
        Arc::new(UpdateProgress),
        Arc::new(CreateSubtask),
        Arc::new(WaitForSubtasks),
        Arc::new(SubmitForReview),
        Arc::new(BlockOn),
        Arc::new(Escalate),
        Arc::new(Ask),
        Arc::new(Approve),
        Arc::new(RequestChanges),
        Arc::new(ResolveEscalation),
        Arc::new(RequestSpawn),
        Arc::new(UpdateSpec),
        Arc::new(MemorySearch),
        Arc::new(MemoryWrite),
        Arc::new(SendMessage),
        Arc::new(ReadFile),
        Arc::new(WriteFile),
        Arc::new(ListFiles),
        Arc::new(RunCommand),
        Arc::new(FetchUrl),
        Arc::new(PostExternalMessage),
    ]
}

// ---------------------------------------------------------------------------
// Board
// ---------------------------------------------------------------------------

tool!(GetTask, "get_task",
    "Read your task as it stands on the board: goal, acceptance criteria, notes, evidence, subtasks, dependencies and answers to your questions.",
    obj(json!({}), &[]),
    |cx, input| {
        let t = cx.store.get_task(cx.agent.task.id).await?;
        let mut s = format!(
            "Task id: {}\nTitle: {}\nKind: {}\nState: {}\nClassification: {}\nGoal: {}\nAcceptance criteria: {}\n\
             Budget: ${:.2} used of ${:.2}\nProgress note: {}\nReview notes: {}\nHandoff note: {}\nEvidence: {}\n",
            t.id, t.title, t.kind, t.state, t.classification, t.goal, t.acceptance,
            micros_to_usd(t.spent_micros), micros_to_usd(t.budget_micros),
            t.progress_note, t.review_notes, t.handoff_note, t.evidence
        );
        let children = cx.store.children(t.id).await?;
        if !children.is_empty() {
            s.push_str("Subtasks:\n");
            for c in children {
                s.push_str(&format!("- [{}] {} ({})\n", c.state, c.title, c.id));
            }
        }
        let deps = cx.store.dependencies(t.id).await?;
        if !deps.is_empty() {
            s.push_str("Depends on:\n");
            for d in deps {
                s.push_str(&format!("- [{}] {} ({})\n", d.state, d.title, d.id));
            }
        }
        let msgs = cx.store.messages_for_task(t.id, cx.agent.role.clearance).await?;
        if !msgs.is_empty() {
            s.push_str("Messages about this task:\n");
            for m in msgs {
                s.push_str(&format!("- {}: {}\n", m.sender, m.body));
            }
        }
        Ok(ToolOutput::ok(s).with_label(t.classification))
    }
);

#[derive(Deserialize)]
struct ListTasksIn {
    state: Option<String>,
}

tool!(
    ListTasks,
    "list_tasks",
    "List tasks in this project (only those your clearance allows), optionally filtered by state.",
    obj(
        json!({"state": {"type": "string", "description": "e.g. ready, working, in_review, done"}}),
        &[]
    ),
    |cx, input| {
        let i: ListTasksIn = parse(input)?;
        let state = match i.state.as_deref() {
            Some(s) => Some(TaskState::parse(s).ok_or_else(|| anyhow!("unknown state {s}"))?),
            None => None,
        };
        let tasks = cx
            .store
            .list_tasks(cx.agent.project.id, state, cx.agent.role.clearance, 200)
            .await?;
        let max = tasks
            .iter()
            .map(|t| t.classification)
            .max()
            .unwrap_or(Classification::Public);
        let lines: Vec<String> = tasks
            .iter()
            .map(|t| format!("- [{}] {} ({}) {}", t.state, t.title, t.kind, t.id))
            .collect();
        Ok(ToolOutput::ok(if lines.is_empty() {
            "No tasks.".into()
        } else {
            lines.join("\n")
        })
        .with_label(max))
    }
);

#[derive(Deserialize)]
struct NoteIn {
    note: String,
}

tool!(
    UpdateProgress,
    "update_progress",
    "Post a short progress note on your task. The board, not chat, is where progress lives.",
    obj(json!({"note": {"type": "string"}}), &["note"]),
    |cx, input| {
        let i: NoteIn = parse(input)?;
        cx.store
            .update_progress(cx.agent.task.id, cx.agent.agent_id, &i.note)
            .await?;
        Ok(ToolOutput::ok("Progress noted."))
    }
);

#[derive(Deserialize)]
struct CreateSubtaskIn {
    title: String,
    goal: String,
    #[serde(default)]
    acceptance: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    priority: Option<i32>,
    #[serde(default)]
    budget_usd: Option<f64>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    high_stakes: bool,
}

tool!(CreateSubtask, "create_subtask",
    "Create a subtask of your task. Give a clear goal and acceptance criteria a reviewer can check. \
     kind is code, analysis, document, action or workstream. depends_on lists task ids that must finish first.",
    obj(json!({
        "title": {"type": "string"},
        "goal": {"type": "string"},
        "acceptance": {"type": "string"},
        "kind": {"type": "string", "enum": ["code", "analysis", "document", "action", "workstream"]},
        "priority": {"type": "integer"},
        "budget_usd": {"type": "number"},
        "depends_on": {"type": "array", "items": {"type": "string"}},
        "high_stakes": {"type": "boolean", "description": "true if a person must approve the result"}
    }), &["title", "goal"]),
    |cx, input| {
        let i: CreateSubtaskIn = parse(input)?;
        let kind = match i.kind.as_deref() {
            Some(k) => TaskKind::parse(k).ok_or_else(|| anyhow!("unknown kind {k}"))?,
            None => TaskKind::Document,
        };
        if kind == TaskKind::Goal {
            bail!("subtasks cannot be goals; use workstream");
        }
        let depends_on = i.depends_on.iter()
            .map(|d| Uuid::parse_str(d.trim()).map_err(|_| anyhow!("{d} is not a task id")))
            .collect::<Result<Vec<_>>>()?;
        let parent = &cx.agent.task;
        let t = cx.store.create_task(&NewTask {
            project_id: parent.project_id,
            parent_id: Some(parent.id),
            title: i.title,
            goal: i.goal,
            acceptance: i.acceptance,
            kind,
            priority: i.priority.unwrap_or(parent.priority),
            classification: parent.classification,
            high_stakes: i.high_stakes,
            budget_micros: usd_to_micros(i.budget_usd.unwrap_or(1.0)),
            depends_on,
            created_by: cx.agent.actor(),
        }).await?;
        Ok(ToolOutput::ok(format!("Created subtask {} \"{}\" (budget ${:.2}).", t.id, t.title, micros_to_usd(t.budget_micros))))
    }
);

tool!(WaitForSubtasks, "wait_for_subtasks",
    "Pause your planning task until every unfinished subtask is done. You will be woken with their results.",
    obj(json!({}), &[]),
    |cx, input| {
        let n = cx.store.wait_for_children(cx.agent.task.id, cx.agent.agent_id).await?;
        Ok(ToolOutput::end(format!("Waiting on {n} subtasks. Stop here."), TurnEnd::Waiting))
    }
);

#[derive(Deserialize)]
struct SubmitIn {
    summary: String,
    #[serde(default)]
    evidence: Value,
}

tool!(SubmitForReview, "submit_for_review",
    "Finish your work and send it for independent review, with a summary and evidence (files changed, checks run and their output). You cannot mark your own work done.",
    obj(json!({"summary": {"type": "string"}, "evidence": {"type": "object"}}), &["summary"]),
    |cx, input| {
        let i: SubmitIn = parse(input)?;
        let task = cx.store.get_task(cx.agent.task.id).await?;
        if task.kind.is_planning() {
            let open = cx.store.children(task.id).await?.into_iter().filter(|c| !c.state.is_terminal()).count();
            if open > 0 {
                bail!("{open} subtasks are not finished yet; call wait_for_subtasks");
            }
        }
        let needs_checks = task.kind == TaskKind::Code && cx.agent.project.test_command.is_some();
        let evidence = if i.evidence.is_null() { json!({}) } else { i.evidence };
        cx.store.submit_for_review(task.id, cx.agent.agent_id, &i.summary, &evidence, needs_checks).await?;
        Ok(ToolOutput::end("Submitted for review. Stop here.", TurnEnd::Submitted))
    }
);

#[derive(Deserialize)]
struct BlockIn {
    task_ids: Vec<String>,
    reason: String,
}

tool!(BlockOn, "block_on",
    "Pause your task until the listed tasks are done, saying why. It returns to the board automatically.",
    obj(json!({"task_ids": {"type": "array", "items": {"type": "string"}}, "reason": {"type": "string"}}), &["task_ids", "reason"]),
    |cx, input| {
        let i: BlockIn = parse(input)?;
        let ids = i.task_ids.iter()
            .map(|d| Uuid::parse_str(d.trim()).map_err(|_| anyhow!("{d} is not a task id")))
            .collect::<Result<Vec<_>>>()?;
        cx.store.block_on(cx.agent.task.id, cx.agent.agent_id, &ids, &i.reason).await?;
        Ok(ToolOutput::end("Task blocked. Stop here.", TurnEnd::Blocked))
    }
);

#[derive(Deserialize)]
struct ReasonIn {
    reason: String,
}

tool!(Escalate, "escalate",
    "Hand your task up when you cannot finish it: missing access, contradictory requirements, or repeated failure. Managers escalate to a person.",
    obj(json!({"reason": {"type": "string"}}), &["reason"]),
    |cx, input| {
        let i: ReasonIn = parse(input)?;
        let to_human = cx.agent.role.name == "manager";
        cx.store.escalate(cx.agent.task.id, cx.agent.agent_id, &i.reason, to_human).await?;
        Ok(ToolOutput::end(
            if to_human { "Escalated to a person. Stop here." } else { "Escalated to the managers. Stop here." },
            TurnEnd::Escalated,
        ))
    }
);

#[derive(Deserialize)]
struct AskIn {
    question: String,
}

tool!(Ask, "ask",
    "Ask your manager a question before making an assumption other tasks depend on. Keep working on what you can; the answer appears in get_task.",
    obj(json!({"question": {"type": "string"}}), &["question"]),
    |cx, input| {
        let i: AskIn = parse(input)?;
        let row = cx.store.get_agent(cx.agent.agent_id).await?;
        let label = row.max_label.max(cx.agent.task.classification);
        cx.store.post_message(cx.agent.project.id, "managers", &cx.agent.actor(), Some("manager"),
            Some(cx.agent.task.id), &i.question, label, row.tainted).await?;
        Ok(ToolOutput::ok("Question posted to the managers. If you cannot continue without the answer, call block_on or escalate."))
    }
);

// ---------------------------------------------------------------------------
// Review
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct NotesIn {
    notes: String,
}

tool!(
    Approve,
    "approve",
    "Approve the work under review: every acceptance criterion is met and you checked it yourself.",
    obj(json!({"notes": {"type": "string"}}), &["notes"]),
    |cx, input| {
        let i: NotesIn = parse(input)?;
        let has_repo = cx.agent.project.repo_path.is_some();
        let outcome = cx
            .store
            .review(
                cx.agent.task.id,
                cx.agent.agent_id,
                true,
                &i.notes,
                has_repo,
            )
            .await?;
        Ok(ToolOutput::end(
            format!("Approved; the task is now {}. Stop here.", outcome.state()),
            TurnEnd::Reviewed,
        ))
    }
);

tool!(
    RequestChanges,
    "request_changes",
    "Send the work back with specific, actionable notes on what fails the acceptance criteria.",
    obj(json!({"notes": {"type": "string"}}), &["notes"]),
    |cx, input| {
        let i: NotesIn = parse(input)?;
        let outcome = cx
            .store
            .review(cx.agent.task.id, cx.agent.agent_id, false, &i.notes, false)
            .await?;
        Ok(ToolOutput::end(
            format!(
                "Changes requested; the task is now {}. Stop here.",
                outcome.state()
            ),
            TurnEnd::Reviewed,
        ))
    }
);

// ---------------------------------------------------------------------------
// Planning
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct ResolveIn {
    action: String,
    #[serde(default)]
    note: String,
}

tool!(ResolveEscalation, "resolve_escalation",
    "Resolve the escalated task you hold: action \"retry\" (with a note of clearer instructions for the next attempt) or \"cancel\".",
    obj(json!({"action": {"type": "string", "enum": ["retry", "cancel"]}, "note": {"type": "string"}}), &["action"]),
    |cx, input| {
        let i: ResolveIn = parse(input)?;
        let retry = match i.action.as_str() {
            "retry" => true,
            "cancel" => false,
            other => bail!("action must be retry or cancel, not {other}"),
        };
        let next = cx.store.resolve_escalation(cx.agent.task.id, Some(cx.agent.agent_id), retry, &i.note, &cx.agent.actor()).await?;
        Ok(ToolOutput::end(format!("The task is now {next}. Stop here."), TurnEnd::Resolved))
    }
);

#[derive(Deserialize)]
struct SpawnIn {
    role: String,
    count: i32,
    reason: String,
}

tool!(RequestSpawn, "request_spawn",
    "Ask the orchestrator for more agents on this project. It approves only within the project's cap and budget.",
    obj(json!({"role": {"type": "string"}, "count": {"type": "integer", "minimum": 1, "maximum": 50}, "reason": {"type": "string"}}), &["role", "count", "reason"]),
    |cx, input| {
        let i: SpawnIn = parse(input)?;
        if !(1..=50).contains(&i.count) {
            bail!("count must be between 1 and 50");
        }
        let id = cx.store.create_spawn_request(cx.agent.project.id, cx.agent.agent_id, &i.role, i.count, &i.reason).await?;
        Ok(ToolOutput::ok(format!("Spawn request {id} filed.")))
    }
);

#[derive(Deserialize)]
struct SpecIn {
    spec: String,
}

tool!(UpdateSpec, "update_spec",
    "Replace the project spec: goal, scope, constraints, interfaces between workstreams and the decision record. Every agent reads it; every version is kept.",
    obj(json!({"spec": {"type": "string"}}), &["spec"]),
    |cx, input| {
        let i: SpecIn = parse(input)?;
        let v = cx.store.update_spec(cx.agent.project.id, &i.spec, &cx.agent.actor()).await?;
        Ok(ToolOutput::ok(format!("Spec updated to version {v}.")))
    }
);

// ---------------------------------------------------------------------------
// Memory and messages
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct QueryIn {
    query: String,
}

tool!(
    MemorySearch,
    "memory_search",
    "Search project memory (decisions, conventions, known issues, glossary, how-tos) by keywords.",
    obj(json!({"query": {"type": "string"}}), &["query"]),
    |cx, input| {
        let i: QueryIn = parse(input)?;
        let entries = cx
            .store
            .search_memory(cx.agent.project.id, &i.query, cx.agent.role.clearance, 8)
            .await?;
        if entries.is_empty() {
            return Ok(ToolOutput::ok("No matching memory entries."));
        }
        let label = entries
            .iter()
            .map(|e| e.classification)
            .max()
            .unwrap_or(Classification::Public);
        let tainted = entries.iter().any(|e| e.tainted);
        let text = entries
            .iter()
            .map(|e| {
                format!(
                    "[{}] {} ({}, by {})\n{}",
                    e.kind, e.title, e.classification, e.author, e.body
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut out = ToolOutput::ok(text).with_label(label);
        if tainted {
            out =
                out.untrusted("project memory written by an agent that had read untrusted content");
        }
        Ok(out)
    }
);

#[derive(Deserialize)]
struct MemoryWriteIn {
    kind: String,
    title: String,
    body: String,
}

tool!(MemoryWrite, "memory_write",
    "Record a decision, convention, known issue, glossary term or how-to in project memory for later agents.",
    obj(json!({
        "kind": {"type": "string", "enum": ["decision", "convention", "known_issue", "glossary", "howto", "note"]},
        "title": {"type": "string"},
        "body": {"type": "string"}
    }), &["kind", "title", "body"]),
    |cx, input| {
        let i: MemoryWriteIn = parse(input)?;
        let row = cx.store.get_agent(cx.agent.agent_id).await?;
        let label = row.max_label.max(cx.agent.task.classification);
        let id = cx.store.write_memory(cx.agent.project.id, &i.kind, &i.title, &i.body, label, row.tainted,
            &cx.agent.actor(), Some(cx.agent.task.id)).await?;
        Ok(ToolOutput::ok(format!("Saved memory entry {id} (labeled {label}).")))
    }
);

#[derive(Deserialize)]
struct SendIn {
    channel: String,
    body: String,
}

tool!(SendMessage, "send_message",
    "Post to a project channel (for example \"project\" or \"managers\"). Messages carry your current label.",
    obj(json!({"channel": {"type": "string"}, "body": {"type": "string"}}), &["channel", "body"]),
    |cx, input| {
        let i: SendIn = parse(input)?;
        let row = cx.store.get_agent(cx.agent.agent_id).await?;
        let label = row.max_label.max(cx.agent.task.classification);
        cx.store.post_message(cx.agent.project.id, &i.channel, &cx.agent.actor(), None, Some(cx.agent.task.id),
            &i.body, label, row.tainted).await?;
        Ok(ToolOutput::ok("Posted."))
    }
);

// ---------------------------------------------------------------------------
// Files and commands
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct PathIn {
    path: String,
}

tool!(
    ReadFile,
    "read_file",
    "Read a text file in your workspace (path relative to the workspace).",
    obj(json!({"path": {"type": "string"}}), &["path"]),
    |cx, input| {
        let i: PathIn = parse(input)?;
        let p = resolve_in(workspace(cx)?, &i.path)?;
        let bytes = tokio::fs::read(&p)
            .await
            .map_err(|e| anyhow!("cannot read {}: {e}", i.path))?;
        let mut text = String::from_utf8_lossy(&bytes).into_owned();
        if text.len() > 100_000 {
            let mut end = 100_000;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            text.push_str("\n… [file truncated at 100 KB]");
        }
        Ok(ToolOutput::ok(text).with_label(cx.agent.task.classification))
    }
);

#[derive(Deserialize)]
struct WriteIn {
    path: String,
    content: String,
}

tool!(
    WriteFile,
    "write_file",
    "Create or overwrite a text file in your workspace (path relative to the workspace).",
    obj(
        json!({"path": {"type": "string"}, "content": {"type": "string"}}),
        &["path", "content"]
    ),
    |cx, input| {
        let i: WriteIn = parse(input)?;
        if i.content.len() > 2_000_000 {
            bail!("file too large (2 MB limit)");
        }
        let p = resolve_in(workspace(cx)?, &i.path)?;
        if let Some(parent) = p.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(&p, i.content.as_bytes()).await?;
        Ok(ToolOutput::ok(format!(
            "Wrote {} ({} bytes).",
            i.path,
            i.content.len()
        )))
    }
);

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>, limit: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if out.len() >= limit {
            return;
        }
        let name = e.file_name();
        if name == ".git" || name == "target" || name == "node_modules" {
            continue;
        }
        let path = e.path();
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        match e.file_type() {
            Ok(ft) if ft.is_dir() => {
                out.push(format!("{rel}/"));
                walk(root, &path, out, limit);
            }
            Ok(_) => {
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                out.push(format!("{rel} ({size} bytes)"));
            }
            Err(_) => {}
        }
    }
}

#[derive(Deserialize)]
struct ListIn {
    #[serde(default)]
    path: Option<String>,
}

tool!(
    ListFiles,
    "list_files",
    "List files in your workspace, recursively (up to 300 entries).",
    obj(json!({"path": {"type": "string"}}), &[]),
    |cx, input| {
        let i: ListIn = parse(input)?;
        let ws = workspace(cx)?;
        let dir = resolve_in(ws, i.path.as_deref().unwrap_or("."))?;
        let mut out = vec![];
        walk(ws, &dir, &mut out, 300);
        Ok(ToolOutput::ok(if out.is_empty() {
            "The directory is empty.".into()
        } else {
            out.join("\n")
        })
        .with_label(cx.agent.task.classification))
    }
);

#[derive(Deserialize)]
struct CommandIn {
    command: String,
    #[serde(default)]
    timeout_secs: Option<u64>,
}

tool!(RunCommand, "run_command",
    "Run a shell command in your sandbox, in the workspace directory. There is no network access. Output is truncated to 8 KB.",
    obj(json!({"command": {"type": "string"}, "timeout_secs": {"type": "integer", "minimum": 1}}), &["command"]),
    |cx, input| {
        let i: CommandIn = parse(input)?;
        let sandbox = cx.sandbox.ok_or_else(|| anyhow!("this role has no sandbox"))?;
        let timeout = Duration::from_secs(i.timeout_secs.unwrap_or(120)).min(cx.config.max_command_timeout);
        let out = sandbox.exec(&i.command, timeout).await?;
        let text = out.render(8000);
        Ok(if out.success() { ToolOutput::ok(text) } else { ToolOutput::err(text) }.with_label(cx.agent.task.classification))
    }
);

// ---------------------------------------------------------------------------
// Outside world
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct UrlIn {
    url: String,
}

pub(crate) fn host_allowed(allow: &[String], raw_url: &str) -> Result<String> {
    let parsed = url::Url::parse(raw_url).map_err(|e| anyhow!("invalid URL: {e}"))?;
    if parsed.scheme() != "https" {
        bail!("only https URLs are allowed");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("credentials in URLs are not allowed");
    }
    let host = match parsed.host() {
        Some(url::Host::Domain(d)) => d.trim_end_matches('.').to_lowercase(),
        Some(url::Host::Ipv4(_)) | Some(url::Host::Ipv6(_)) => {
            bail!("raw IP hosts are not allowed")
        }
        None => bail!("no host in URL"),
    };
    if host.is_empty() {
        bail!("no host in URL");
    }
    if allow
        .iter()
        .any(|a| host == *a || host.ends_with(&format!(".{a}")))
    {
        Ok(host)
    } else {
        bail!("{host} is not on the fetch allow-list")
    }
}

pub struct FetchUrl;

#[async_trait]
impl Tool for FetchUrl {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "fetch_url".into(),
            description: "Fetch a web page over https from an allow-listed site. The content is untrusted: reading it removes your ability to send anything outside the platform for the rest of the session.".into(),
            input_schema: obj(json!({"url": {"type": "string"}}), &["url"]),
        }
    }
    fn checks_restricted(&self) -> bool {
        true
    }
    async fn call(&self, cx: &ToolCx<'_>, input: Value) -> Result<ToolOutput> {
        let i: UrlIn = parse(input)?;
        host_allowed(&cx.config.fetch_allowlist, &i.url)?;
        let resp = cx.config.http.get(&i.url).send().await?;
        let status = resp.status();
        let mut text = resp.text().await.unwrap_or_default();
        if text.len() > 20_000 {
            let mut end = 20_000;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            text.push_str("\n… [truncated]");
        }
        Ok(ToolOutput::ok(format!("HTTP {status}\n{text}"))
            .with_label(Classification::Public)
            .untrusted(i.url))
    }
}

#[derive(Deserialize)]
struct ExternalIn {
    destination: String,
    body: String,
}

/// Placeholder adapter for anything leaving the platform (email, Slack, client
/// portals). It always needs a person's approval; once approved, the message is
/// written to the outbox table, where a real delivery adapter picks it up.
pub struct PostExternalMessage;

#[async_trait]
impl Tool for PostExternalMessage {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "post_external_message".into(),
            description: "Send a message outside the platform (for example to a client). Always held for a person's approval.".into(),
            input_schema: obj(json!({"destination": {"type": "string"}, "body": {"type": "string"}}), &["destination", "body"]),
        }
    }
    fn external(&self) -> bool {
        true
    }
    async fn call(&self, cx: &ToolCx<'_>, input: Value) -> Result<ToolOutput> {
        let i: ExternalIn = parse(input)?;
        let id = cx
            .store
            .add_outbox(
                cx.agent.project.id,
                Some(cx.agent.task.id),
                &i.destination,
                &i.body,
            )
            .await?;
        Ok(ToolOutput::ok(format!(
            "Queued for delivery to {} (outbox {id}).",
            i.destination
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_allow_list() {
        let allow = vec!["sec.gov".to_string()];
        assert!(host_allowed(&allow, "https://www.sec.gov/x").is_ok());
        assert!(host_allowed(&allow, "https://sec.gov").is_ok());
        assert!(host_allowed(&allow, "http://sec.gov").is_err());
        assert!(host_allowed(&allow, "https://evilsec.gov").is_err());
        assert!(host_allowed(
            &allow,
            "https://sec.gov:443@169.254.169.254/latest/meta-data/"
        )
        .is_err());
        assert!(host_allowed(&allow, "https://sec.gov@evil.com/x").is_err());
        assert!(host_allowed(&allow, "https://169.254.169.254/").is_err());
        assert!(host_allowed(&allow, "https://[::1]/").is_err());
        assert!(host_allowed(&[], "https://sec.gov").is_err());
    }
}
