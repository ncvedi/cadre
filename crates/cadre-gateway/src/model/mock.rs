//! A scripted mock model. It returns plausible tool calls for each role at a
//! configurable latency, so the whole system can be exercised (and load tested
//! at 10,000 agents) without spending tokens.
//!
//! Behaviour can be steered from a task's goal text, for tests:
//! - `MOCK:fail-review`  the reviewer requests changes on the first round
//! - `MOCK:loop`         the worker repeats the same tool call forever
//! - `MOCK:external`     the worker asks to send an external message (approval gate)
//! - `MOCK:stall`        the worker sleeps far longer than any stall limit

use std::time::Duration;

use async_trait::async_trait;
use cadre_core::model::text_of;
use cadre_core::{Message, ModelError, ModelProvider, ModelRequest, ModelResponse, Usage};
use serde_json::{json, Value};

pub struct MockProvider {
    pub latency: Duration,
}

impl MockProvider {
    pub fn new(latency: Duration) -> Self {
        MockProvider { latency }
    }
}

fn line_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|l| l.strip_prefix(key))
        .map(str::trim)
}

fn tool(id: usize, name: &str, input: Value) -> Value {
    json!({"type": "tool_use", "id": format!("toolu_mock_{id}_{name}"), "name": name, "input": input})
}

fn text(t: &str) -> Value {
    json!({"type": "text", "text": t})
}

/// The current session's brief: the first user message after the latest handoff.
fn brief(messages: &[Message]) -> String {
    messages
        .iter()
        .find(|m| m.role == "user")
        .map(|m| text_of(&m.content))
        .unwrap_or_default()
}

fn subtasks(brief: &str) -> Vec<String> {
    let mut out = vec![];
    let mut inside = false;
    for line in brief.lines() {
        if line.starts_with("## Subtasks") {
            inside = true;
            continue;
        }
        if inside {
            if line.starts_with("## ") {
                break;
            }
            if let Some(rest) = line.strip_prefix("- [") {
                out.push(rest.split(']').next().unwrap_or("").to_string());
            }
        }
    }
    out
}

fn plan_items(goal: &str) -> Vec<String> {
    let items: Vec<String> = goal
        .lines()
        .filter_map(|l| l.trim().strip_prefix("- "))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(20)
        .collect();
    if items.is_empty() {
        vec!["Research the goal".into(), "Write up the result".into()]
    } else {
        items
    }
}

fn worker(turn: usize, b: &str) -> (Vec<Value>, &'static str) {
    let id = line_value(b, "Task id:").unwrap_or("task");
    let short = &id[..id.len().min(8)];
    let title = line_value(b, "Title:").unwrap_or("task");
    if b.contains("MOCK:loop") {
        return (
            vec![tool(turn, "list_files", json!({"path": "."}))],
            "tool_use",
        );
    }
    if b.contains("MOCK:external") && !b.contains("was approved") && !b.contains("was rejected") {
        return (
            vec![tool(
                turn,
                "post_external_message",
                json!({"destination": "client@example.com", "body": format!("Update on {title}")}),
            )],
            "tool_use",
        );
    }
    match turn {
        0 => (
            vec![
                text("I'll write the deliverable, check it, and submit."),
                tool(turn, "update_progress", json!({"note": "Starting work."})),
                tool(
                    turn,
                    "write_file",
                    json!({"path": format!("deliverables/{short}.md"), "content": format!("# {title}\n\nCompleted by the mock worker.\n")}),
                ),
            ],
            "tool_use",
        ),
        1 => (
            vec![tool(
                turn,
                "run_command",
                json!({"command": format!("test -s deliverables/{short}.md && echo ok")}),
            )],
            "tool_use",
        ),
        2 => (
            vec![tool(
                turn,
                "submit_for_review",
                json!({"summary": format!("Wrote deliverables/{short}.md"), "evidence": {"files": [format!("deliverables/{short}.md")], "checks": "file exists and is non-empty"}}),
            )],
            "tool_use",
        ),
        _ => (vec![text("Submitted.")], "end_turn"),
    }
}

fn reviewer(turn: usize, b: &str) -> (Vec<Value>, &'static str) {
    let round: u32 = line_value(b, "Review round:")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    match turn {
        0 => (
            vec![tool(turn, "list_files", json!({"path": "."}))],
            "tool_use",
        ),
        1 if b.contains("MOCK:fail-review") && round == 0 => (
            vec![tool(
                turn,
                "request_changes",
                json!({"notes": "Please add a summary section."}),
            )],
            "tool_use",
        ),
        1 => (
            vec![tool(
                turn,
                "approve",
                json!({"notes": "All acceptance criteria met."}),
            )],
            "tool_use",
        ),
        _ => (vec![text("Review recorded.")], "end_turn"),
    }
}

fn manager(turn: usize, b: &str) -> (Vec<Value>, &'static str) {
    if line_value(b, "Escalated:") == Some("yes") {
        return match turn {
            0 => (
                vec![tool(
                    turn,
                    "resolve_escalation",
                    json!({"action": "retry", "note": "Retry with the reviewer's notes in mind."}),
                )],
                "tool_use",
            ),
            _ => (vec![text("Resolved.")], "end_turn"),
        };
    }
    let subs = subtasks(b);
    let goal = b
        .split("Goal:")
        .nth(1)
        .unwrap_or("")
        .split("\n## ")
        .next()
        .unwrap_or("");
    if subs.is_empty() {
        return match turn {
            0 => {
                let mut content = vec![text("Splitting the goal into subtasks.")];
                for (i, item) in plan_items(goal).iter().enumerate() {
                    content.push(tool(
                        i,
                        "create_subtask",
                        json!({"title": item, "goal": item, "acceptance": "A deliverable file exists and addresses the item.", "kind": "document"}),
                    ));
                }
                (content, "tool_use")
            }
            1 => (vec![tool(turn, "wait_for_subtasks", json!({}))], "tool_use"),
            _ => (vec![text("Waiting.")], "end_turn"),
        };
    }
    let all_done = subs.iter().all(|s| s == "done" || s == "cancelled");
    match (turn, all_done) {
        (0, true) => (
            vec![tool(
                turn,
                "submit_for_review",
                json!({"summary": format!("All {} subtasks are done.", subs.len())}),
            )],
            "tool_use",
        ),
        (0, false) => (vec![tool(turn, "wait_for_subtasks", json!({}))], "tool_use"),
        _ => (vec![text("Done for now.")], "end_turn"),
    }
}

#[async_trait]
impl ModelProvider for MockProvider {
    fn name(&self) -> &str {
        "mock"
    }

    async fn complete(&self, req: &ModelRequest) -> Result<ModelResponse, ModelError> {
        let b = brief(&req.messages);
        if b.contains("MOCK:stall") {
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
        tokio::time::sleep(self.latency).await;
        let role = line_value(&req.system, "ROLE:").unwrap_or("worker");
        let turn = req
            .messages
            .iter()
            .filter(|m| m.role == "assistant")
            .count();
        let wants_handoff = req
            .messages
            .last()
            .map(|m| text_of(&m.content).contains("Write a handoff note"))
            .unwrap_or(false);
        let (content, stop) = if wants_handoff {
            (vec![text("1. Task: see brief.\n2. Done so far: see board.\n3. Failed: nothing.\n4. Next: continue.\n5. Open questions: none.")], "end_turn")
        } else {
            match role {
                "reviewer" => reviewer(turn, &b),
                "manager" => manager(turn, &b),
                _ => worker(turn, &b),
            }
        };
        // Real agent turns carry far more context than the mock's short messages.
        // CADRE_MOCK_CONTEXT_TOKENS adds that much simulated context per call, so
        // simulated costs and cache rates look like a real swarm's.
        let pad: u64 = std::env::var("CADRE_MOCK_CONTEXT_TOKENS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let system_tokens = (req.system.len() / 4) as u64;
        let convo_tokens: u64 = req
            .messages
            .iter()
            .map(|m| m.approx_tokens() as u64)
            .sum::<u64>()
            + pad;
        let output = 150 + pad / 40;
        let usage = if turn == 0 {
            Usage {
                input_tokens: convo_tokens,
                cache_creation_input_tokens: system_tokens,
                output_tokens: output,
                ..Default::default()
            }
        } else {
            Usage {
                input_tokens: convo_tokens / 5,
                cache_read_input_tokens: system_tokens + convo_tokens * 4 / 5,
                output_tokens: output,
                ..Default::default()
            }
        };
        Ok(ModelResponse {
            id: format!("msg_mock_{turn}"),
            model: req.model.clone(),
            content,
            stop_reason: Some(stop.to_string()),
            usage,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_subtasks_and_plan() {
        let b = "Task id: abc\nGoal: do it\n- one\n- two\n## Subtasks\n- [done] a (x)\n- [working] b (y)\n## Other";
        assert_eq!(subtasks(b), vec!["done", "working"]);
        assert_eq!(plan_items("x\n- one\n- two"), vec!["one", "two"]);
        assert_eq!(plan_items("no list").len(), 2);
    }
}
