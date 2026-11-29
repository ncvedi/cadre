//! The agent loop, run as durable steps.
//!
//! Read the task, call the model, run the tools it asks for through the tool
//! gateway, record every model call and every tool result as a step, repeat
//! until a tool ends the session (submit, block, escalate, wait, review,
//! approval hold). After a crash the agent replays its recorded steps without
//! re-calling anything and continues; a tool call whose result was not
//! recorded is the only thing that runs again.

use std::collections::VecDeque;
use std::sync::Arc;

use anyhow::Result;
use cadre_core::model::{text_of, tool_uses};
use cadre_core::{Message, ModelRequest, RoleConfig, Task, TaskState, ToolUse};
use cadre_gateway::{AgentCtx, GatewayError, Sandbox, ToolCx, TurnEnd};
use cadre_store::{Step, StepRecord};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::brief::{system_prompt, task_brief, HANDOFF_REQUEST};
use crate::Deps;

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// A tool ended the session (the task moved on the board).
    Finished(TurnEnd),
    /// The agent stopped without finishing; the task went back to the board.
    Released(String),
    /// Stopped by an operator or a project pause/kill.
    Stopped,
    /// Someone else holds the task now (lease expired).
    LostLease,
    /// The same tool call repeated; the task went back with a note.
    Looped,
    Budget(String),
    Refused(String),
    Failed(String),
}

impl Outcome {
    pub fn agent_status(&self) -> &'static str {
        match self {
            Outcome::Finished(_) | Outcome::Released(_) => "done",
            Outcome::Stopped => "stopped",
            _ => "failed",
        }
    }
}

/// Session state rebuilt from recorded steps.
#[derive(Debug, Default)]
pub struct Replay {
    pub messages: Vec<Message>,
    pub pending: Vec<ToolUse>,
    pub partial_results: Vec<Value>,
    pub model_calls: u32,
    pub next_seq: i32,
    pub nudges: u32,
    /// Prompt size the API reported for the last model call (input + cache
    /// reads + cache writes + output), and how many messages that prompt held.
    /// Context decisions use this exact figure instead of a character estimate.
    pub last_prompt_tokens: u64,
    pub last_prompt_messages: usize,
}

impl Replay {
    /// Tokens the next request will carry: the exact size of the last prompt
    /// plus an estimate for only what was appended since. Falls back to the
    /// character estimate before the first model call of a session.
    pub fn context_tokens(&self) -> usize {
        if self.last_prompt_tokens == 0 || self.last_prompt_messages > self.messages.len() {
            return self.messages.iter().map(Message::approx_tokens).sum();
        }
        let appended: usize = self.messages[self.last_prompt_messages..]
            .iter()
            .map(Message::approx_tokens)
            .sum();
        self.last_prompt_tokens as usize + appended
    }
}

/// Exact tokens a completed call occupied in context: the prompt as billed
/// (uncached input, cache reads and cache writes) plus the reply.
pub fn prompt_tokens(u: &cadre_core::Usage) -> u64 {
    u.input_tokens + u.cache_read_input_tokens + u.cache_creation_input_tokens + u.output_tokens
}

fn message_from(v: &Value) -> Option<Message> {
    serde_json::from_value(v.clone()).ok()
}

pub fn replay(steps: &[Step]) -> Replay {
    let mut r = Replay::default();
    for s in steps {
        r.next_seq = s.seq + 1;
        match s.kind.as_str() {
            "brief" | "handoff" => {
                if let Some(m) = message_from(&s.payload["message"]) {
                    r.messages = vec![m];
                }
                r.pending.clear();
                r.partial_results.clear();
                r.model_calls = 0;
                r.nudges = 0;
                r.last_prompt_tokens = 0;
                r.last_prompt_messages = 0;
            }
            "model" if s.payload["purpose"] == "handoff" => {
                // The handoff call is billed and audited but is not part of the conversation.
            }
            "model" => {
                if !r.partial_results.is_empty() {
                    r.messages
                        .push(Message::user_blocks(std::mem::take(&mut r.partial_results)));
                }
                let content: Vec<Value> =
                    serde_json::from_value(s.payload["content"].clone()).unwrap_or_default();
                r.pending = tool_uses(&content);
                r.messages.push(Message::assistant(content));
                r.model_calls += 1;
                if let Some(t) = s.payload["prompt_tokens"].as_u64() {
                    r.last_prompt_tokens = t;
                    r.last_prompt_messages = r.messages.len();
                }
            }
            "tool" => {
                r.partial_results.push(s.payload["block"].clone());
                let id = s.payload["tool_use_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                r.pending.retain(|u| u.id != id);
                if r.pending.is_empty() {
                    r.messages
                        .push(Message::user_blocks(std::mem::take(&mut r.partial_results)));
                }
            }
            "nudge" => {
                if let Some(text) = s.payload["text"].as_str() {
                    push_user_text(&mut r.messages, text);
                }
                r.nudges += 1;
            }
            _ => {}
        }
    }
    r
}

/// Append text to the conversation as the user. Consecutive user content goes in
/// one message (after tool results, the text joins that message).
fn push_user_text(messages: &mut Vec<Message>, text: &str) {
    let block = json!({"type": "text", "text": text});
    match messages.last_mut() {
        Some(m) if m.role == "user" => m.content.push(block),
        _ => messages.push(Message::user_blocks(vec![block])),
    }
}

struct Session<'a> {
    deps: &'a Deps,
    agent_id: Uuid,
    role: RoleConfig,
    ctx: AgentCtx,
    system: String,
    workspace: Option<std::path::PathBuf>,
    sandbox: Option<Box<dyn Sandbox>>,
    r: Replay,
    recent_calls: VecDeque<String>,
    budget_warned: bool,
    /// A person's routing choice for this role and task kind (model_routes).
    routed_model: Option<String>,
    /// A model fixed for this task (ensemble members), which nothing overrides.
    forced_model: Option<String>,
}

impl<'a> Session<'a> {
    fn task(&self) -> &Task {
        &self.ctx.task
    }

    async fn record(
        &mut self,
        kind: &str,
        payload: Value,
        model: Option<String>,
        usage: cadre_core::Usage,
        cost: i64,
    ) -> Result<()> {
        let seq = self.r.next_seq;
        self.deps
            .store
            .record_step(&StepRecord {
                agent_id: self.agent_id,
                task_id: self.ctx.task.id,
                project_id: self.ctx.project.id,
                seq,
                kind: kind.to_string(),
                payload,
                model,
                usage,
                cost_micros: cost,
            })
            .await?;
        self.r.next_seq += 1;
        Ok(())
    }

    /// Which model this session uses: the stronger model after repeated
    /// failure, or up front for high-stakes and top-priority work; otherwise a
    /// person's calibration-based route for this role and task kind, else the
    /// role's default.
    fn model_for_task(&self) -> String {
        if let Some(m) = &self.forced_model {
            return m.clone();
        }
        let t = self.task();
        match &self.role.escalation_model {
            Some(m) if t.attempts >= 3 || t.review_rounds >= 2 => m.clone(),
            Some(m) if t.high_stakes || t.priority >= 100 => m.clone(),
            _ => self
                .routed_model
                .clone()
                .unwrap_or_else(|| self.role.model.clone()),
        }
    }

    fn request(&self, messages: Vec<Message>) -> ModelRequest {
        ModelRequest {
            model: self.model_for_task(),
            system: self.system.clone(),
            messages,
            tools: self.deps.tools.specs_for(&self.role),
            max_tokens: self.role.max_tokens,
            effort: self.role.effort.clone(),
        }
    }

    async fn release(&self, to: TaskState, note: &str, reason: &str) -> Result<bool> {
        self.deps
            .store
            .release(self.ctx.task.id, self.agent_id, to, Some(note), reason)
            .await
    }

    /// Ask the model for a handoff note, store it on the task, and start a fresh
    /// session from a new brief.
    async fn handoff(&mut self, reason: &str) -> Result<String> {
        let mut messages = self.r.messages.clone();
        push_user_text(&mut messages, HANDOFF_REQUEST);
        let mut req = self.request(messages);
        req.tools.clear();
        let note = match self
            .deps
            .models
            .complete(&self.deps.store, self.ctx.task.id, &req)
            .await
        {
            Ok(c) => {
                let note = text_of(&c.response.content);
                self.record(
                    "model",
                    json!({"content": [], "stop_reason": "handoff", "purpose": "handoff"}),
                    Some(req.model.clone()),
                    c.response.usage.clone(),
                    c.cost_micros,
                )
                .await?;
                note
            }
            Err(e) => format!(
                "(No handoff note: {e}.) Previous progress: {}",
                self.task().progress_note
            ),
        };
        self.deps.store.set_handoff(self.ctx.task.id, &note).await?;
        self.ctx.task = self.deps.store.get_task(self.ctx.task.id).await?;
        let brief = task_brief(
            &self.deps.store,
            &self.role,
            &self.ctx.project,
            &self.ctx.task,
        )
        .await?;
        self.deps
            .store
            .raise_agent_label(self.agent_id, brief.max_label)
            .await?;
        if brief.tainted {
            self.deps
                .store
                .taint_agent(self.agent_id, "project memory in handoff brief")
                .await?;
        }
        let message = Message::user_text(brief.text);
        self.record(
            "handoff",
            json!({"message": message, "reason": reason}),
            None,
            Default::default(),
            0,
        )
        .await?;
        self.r.messages = vec![message];
        self.r.model_calls = 0;
        self.r.nudges = 0;
        self.r.last_prompt_tokens = 0;
        self.r.last_prompt_messages = 0;
        Ok(note)
    }

    async fn should_stop(&self) -> Result<Option<Outcome>> {
        let status = self.deps.store.agent_status(self.agent_id).await?;
        let project = self.deps.store.get_project(self.ctx.project.id).await?;
        if status == "stopping" || project.status != cadre_core::ProjectStatus::Active {
            let note = format!(
                "Stopped by an operator (project {}). Progress so far: {}",
                project.status,
                self.task().progress_note
            );
            self.release(TaskState::Ready, &note, "stopped").await?;
            return Ok(Some(Outcome::Stopped));
        }
        if !self
            .deps
            .store
            .heartbeat(
                self.ctx.task.id,
                self.agent_id,
                self.deps.settings.lease_secs,
            )
            .await?
        {
            return Ok(Some(Outcome::LostLease));
        }
        Ok(None)
    }

    /// Run the tool calls still pending from the last model turn.
    async fn run_pending(&mut self) -> Result<Option<Outcome>> {
        let pending = std::mem::take(&mut self.r.pending);
        let mut end: Option<TurnEnd> = None;
        for u in pending {
            let block = if end.is_some() {
                json!({"type": "tool_result", "tool_use_id": u.id, "content": "Skipped: the session already ended.", "is_error": true})
            } else {
                let key = format!("{}:{}", u.name, u.input);
                self.recent_calls.push_back(key.clone());
                if self.recent_calls.len() > 3 {
                    self.recent_calls.pop_front();
                }
                if self.recent_calls.len() == 3 && self.recent_calls.iter().all(|k| *k == key) {
                    let note = format!(
                        "The previous agent repeated the same call ({}) three times without progress. Try a different approach.",
                        u.name
                    );
                    self.release(TaskState::Ready, &note, "loop").await?;
                    return Ok(Some(Outcome::Looped));
                }
                let cx = ToolCx {
                    store: &self.deps.store,
                    agent: &self.ctx,
                    workspace: self.workspace.as_deref(),
                    sandbox: self.sandbox.as_deref(),
                    config: &self.deps.tool_config,
                };
                let out = self.deps.tools.execute(&cx, &u.name, &u.input).await;
                let mut content = out.content;
                if out.end.is_none() && !self.budget_warned {
                    let t = self.deps.store.get_task(self.ctx.task.id).await?;
                    if t.budget_used_fraction() >= 0.8 {
                        self.budget_warned = true;
                        content.push_str("\n\n[Budget notice: 80% of this task's budget is used. Wrap up and submit, or escalate.]");
                    }
                }
                if out.end.is_some() {
                    end = out.end;
                }
                json!({"type": "tool_result", "tool_use_id": u.id, "content": content, "is_error": out.is_error})
            };
            self.record(
                "tool",
                json!({"tool_use_id": u.id, "name": u.name, "block": block, "end": end}),
                None,
                Default::default(),
                0,
            )
            .await?;
            self.r.partial_results.push(block);
        }
        if !self.r.partial_results.is_empty() {
            self.r.messages.push(Message::user_blocks(std::mem::take(
                &mut self.r.partial_results,
            )));
        }
        Ok(end.map(Outcome::Finished))
    }

    async fn run(&mut self) -> Result<Outcome> {
        loop {
            if let Some(o) = self.should_stop().await? {
                return Ok(o);
            }
            if !self.r.pending.is_empty() {
                if let Some(o) = self.run_pending().await? {
                    return Ok(o);
                }
                continue;
            }
            if self.r.model_calls >= self.role.max_steps {
                let note = self.handoff("max steps").await?;
                self.release(TaskState::Ready, &note, "max_steps").await?;
                return Ok(Outcome::Released(
                    "reached the step limit for one session".into(),
                ));
            }
            if self.r.context_tokens() > self.deps.settings.context_limit_tokens {
                self.handoff("context full").await?;
                continue;
            }

            let req = self.request(self.r.messages.clone());
            let completion = match self
                .deps
                .models
                .complete(&self.deps.store, self.ctx.task.id, &req)
                .await
            {
                Ok(c) => c,
                Err(GatewayError::Budget(reason)) => {
                    self.deps.store.force_escalate(self.ctx.task.id, &format!("Paused: {reason}. A manager or person must raise the budget or cancel.")).await?;
                    return Ok(Outcome::Budget(reason));
                }
                Err(GatewayError::Refused(text)) => {
                    self.deps
                        .store
                        .force_escalate(
                            self.ctx.task.id,
                            &format!("The model declined this task: {text}"),
                        )
                        .await?;
                    return Ok(Outcome::Refused(text));
                }
                Err(GatewayError::Exhausted(e)) => {
                    self.release(
                        TaskState::Ready,
                        &format!("Model unavailable: {e}"),
                        "model_error",
                    )
                    .await?;
                    return Ok(Outcome::Failed(e));
                }
            };
            let resp = completion.response;
            let used = prompt_tokens(&resp.usage);
            self.record(
                "model",
                json!({"content": resp.content, "stop_reason": resp.stop_reason, "provider": completion.provider, "prompt_tokens": used}),
                Some(req.model.clone()),
                resp.usage.clone(),
                completion.cost_micros,
            )
            .await?;
            self.r.model_calls += 1;
            self.r
                .messages
                .push(Message::assistant(resp.content.clone()));
            if used > 0 {
                self.r.last_prompt_tokens = used;
                self.r.last_prompt_messages = self.r.messages.len();
            }
            let uses = tool_uses(&resp.content);
            if uses.is_empty() {
                let text = if resp.stop_reason() == "max_tokens" {
                    "Continue.".to_string()
                } else {
                    self.r.nudges += 1;
                    if self.r.nudges >= 3 {
                        let note = format!(
                            "The previous session ended without finishing. Its last words: {}",
                            text_of(&resp.content)
                        );
                        self.release(TaskState::Ready, &note, "no_progress").await?;
                        return Ok(Outcome::Released(
                            "ended its turn three times without finishing".into(),
                        ));
                    }
                    "You ended your turn without finishing the task. Use your tools: do the work, then call \
                     submit_for_review, or call block_on, escalate or wait_for_subtasks."
                        .to_string()
                };
                push_user_text(&mut self.r.messages, &text);
                self.record("nudge", json!({"text": text}), None, Default::default(), 0)
                    .await?;
                continue;
            }
            self.r.pending = uses;
        }
    }
}

/// Run (or resume) one agent session on a claimed task.
pub async fn run_agent(
    deps: Arc<Deps>,
    agent_id: Uuid,
    role_name: String,
    task_id: Uuid,
) -> Outcome {
    match run_agent_inner(&deps, agent_id, &role_name, task_id).await {
        Ok(o) => o,
        Err(e) => {
            tracing::error!(%agent_id, %task_id, error = %e, "agent failed");
            let _ = deps
                .store
                .release(
                    task_id,
                    agent_id,
                    TaskState::Ready,
                    Some(&format!("The previous agent hit an internal error: {e}")),
                    "error",
                )
                .await;
            Outcome::Failed(e.to_string())
        }
    }
}

async fn run_agent_inner(
    deps: &Deps,
    agent_id: Uuid,
    role_name: &str,
    task_id: Uuid,
) -> Result<Outcome> {
    let role = deps
        .roles
        .get(role_name)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("unknown role {role_name}"))?;
    let task = deps.store.get_task(task_id).await?;
    let project = deps.store.get_project(task.project_id).await?;

    let (workspace, sandbox) = if role.uses_sandbox {
        let ws = deps
            .workspaces
            .prepare(&deps.store, &project, &task)
            .await?;
        let sb = deps.sandboxes.open(&ws).await?;
        (Some(ws), Some(sb))
    } else {
        (None, None)
    };

    let steps = deps.store.load_steps(agent_id).await?;
    let mut r = replay(&steps);
    let system = system_prompt(&role, role.clearance);
    let ctx = AgentCtx {
        agent_id,
        role: role.clone(),
        project: project.clone(),
        task: task.clone(),
    };
    let fresh = r.messages.is_empty();
    let mut session = Session {
        deps,
        agent_id,
        role,
        ctx,
        system,
        workspace,
        sandbox,
        r: Replay::default(),
        recent_calls: VecDeque::new(),
        budget_warned: false,
        routed_model: deps
            .store
            .model_route(role_name, task.kind.as_str())
            .await
            .unwrap_or(None),
        forced_model: deps
            .store
            .task_options(task.id)
            .await
            .ok()
            .and_then(|o| o.model),
    };
    if let Some(m) = &session.forced_model {
        deps.store.set_agent_model(agent_id, m).await?;
    }
    if fresh {
        let brief = task_brief(&deps.store, &session.role, &project, &task).await?;
        deps.store
            .raise_agent_label(agent_id, brief.max_label)
            .await?;
        if brief.tainted {
            deps.store
                .taint_agent(agent_id, "project memory in task brief")
                .await?;
        }
        let message = Message::user_text(brief.text);
        session
            .record(
                "brief",
                json!({"message": message}),
                None,
                Default::default(),
                0,
            )
            .await?;
        r.messages = vec![message];
        r.next_seq = session.r.next_seq;
    }
    session.r = r;

    let outcome = session.run().await;
    if let Some(sb) = session.sandbox.take() {
        let _ = sb.close().await;
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(seq: i32, kind: &str, payload: Value) -> Step {
        Step {
            seq,
            kind: kind.into(),
            payload,
        }
    }

    #[test]
    fn replay_rebuilds_conversation_and_pending_calls() {
        let brief = Message::user_text("brief");
        let steps = vec![
            step(0, "brief", json!({"message": brief})),
            step(
                1,
                "model",
                json!({"content": [
                    {"type": "tool_use", "id": "a", "name": "x", "input": {}},
                    {"type": "tool_use", "id": "b", "name": "y", "input": {}}
                ]}),
            ),
            step(
                2,
                "tool",
                json!({"tool_use_id": "a", "block": {"type": "tool_result", "tool_use_id": "a", "content": "ok"}}),
            ),
        ];
        let r = replay(&steps);
        assert_eq!(r.messages.len(), 2);
        assert_eq!(r.pending.len(), 1);
        assert_eq!(r.pending[0].id, "b");
        assert_eq!(r.partial_results.len(), 1);
        assert_eq!(r.next_seq, 3);
        assert_eq!(r.model_calls, 1);

        let mut steps = steps;
        steps.push(step(3, "tool", json!({"tool_use_id": "b", "block": {"type": "tool_result", "tool_use_id": "b", "content": "ok"}})));
        steps.push(step(4, "nudge", json!({"text": "keep going"})));
        let r = replay(&steps);
        assert!(r.pending.is_empty());
        assert_eq!(r.messages.len(), 3);
        // The nudge joins the tool-results message instead of making a second user turn.
        assert_eq!(r.messages[2].content.len(), 3);

        // Exact accounting: the reported prompt size wins over the estimate.
        let r2 = replay(&[
            step(0, "brief", json!({"message": Message::user_text("brief")})),
            step(
                1,
                "model",
                json!({"content": [{"type": "text", "text": "hi"}], "prompt_tokens": 90_000}),
            ),
        ]);
        assert_eq!(r2.context_tokens(), 90_000);

        steps.push(step(
            5,
            "handoff",
            json!({"message": Message::user_text("fresh brief")}),
        ));
        let r = replay(&steps);
        assert_eq!(r.messages.len(), 1);
        assert_eq!(r.model_calls, 0);
    }
}
