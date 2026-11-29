//! A scripted mock model. It returns plausible tool calls for each role at a
//! configurable latency, so the whole system can be exercised (and load tested
//! at 10,000 agents) without spending tokens.
//!
//! Behaviour can be steered from a task's goal text, for tests:
//! - `MOCK:fail-review`  the reviewer requests changes on the first round
//! - `MOCK:loop`         the worker repeats the same tool call forever
//! - `MOCK:external`     the worker asks to send an external message (approval gate)
//! - `MOCK:stall`        the worker sleeps far longer than any stall limit
//! - `MOCK:research`     the worker stores a source, records quoted claims and a
//!   derived margin claim, and submits a summary whose figures are all cited
//! - a `Matrix cell:` line (research-matrix tasks): the worker reads the row's
//!   source, quotes the sentence that mentions the column's metric, records it
//!   as a claim, binds it with fill_matrix_cell (or marks not_found) and submits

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

/// Every UUID in the most recent user message (tool results), in order.
fn ids_in_last(messages: &[Message]) -> Vec<String> {
    let text = messages
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| serde_json::to_string(&m.content).unwrap_or_default())
        .unwrap_or_default();
    let mut out = vec![];
    let cs: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i + 36 <= cs.len() {
        let cand: String = cs[i..i + 36].iter().collect();
        if uuid::Uuid::parse_str(&cand).is_ok() && cand.matches('-').count() == 4 {
            out.push(cand);
            i += 36;
        } else {
            i += 1;
        }
    }
    out
}

const RESEARCH_DOC: &str = "Acme Robotics third quarter results. For the quarter ended September 30, 2026, \
Acme Robotics reported revenue of $1,250 million and gross profit of $700 million. Data center robotics bookings grew 40% year over year.";

fn research_worker(turn: usize, messages: &[Message]) -> (Vec<Value>, &'static str) {
    let ids = ids_in_last(messages);
    match turn {
        0 => (
            vec![tool(
                turn,
                "add_source",
                json!({"kind": "note", "title": "Acme Robotics Q3 2026 results", "content": RESEARCH_DOC, "published_at": "2026-10-20"}),
            )],
            "tool_use",
        ),
        1 => {
            let sid = ids.first().cloned().unwrap_or_default();
            (
                vec![
                    tool(
                        turn,
                        "record_claim",
                        json!({"statement": "Acme Robotics Q3 2026 revenue was $1,250 million", "metric": "revenue", "value": 1250, "unit": "USDm", "period": "Q3 2026", "period_end": "2026-09-30", "source_id": sid, "quote": "reported revenue of $1,250 million"}),
                    ),
                    tool(
                        turn + 100,
                        "record_claim",
                        json!({"statement": "Acme Robotics Q3 2026 gross profit was $700 million", "metric": "gross_profit", "value": 700, "unit": "USDm", "period": "Q3 2026", "period_end": "2026-09-30", "source_id": sid, "quote": "gross profit of $700 million"}),
                    ),
                ],
                "tool_use",
            )
        }
        2 => {
            // The two claim ids, in the order they were recorded.
            let claims: Vec<String> = ids.iter().step_by(1).cloned().collect();
            let rev = claims.first().cloned().unwrap_or_default();
            let gp = claims.get(1).cloned().unwrap_or_default();
            (
                vec![tool(
                    turn,
                    "record_claim",
                    json!({"statement": "Acme Robotics Q3 2026 gross margin was 56%", "metric": "gross_margin", "value": 0.56, "unit": "ratio", "period": "Q3 2026", "formula": "gp / rev", "inputs": {"gp": gp, "rev": rev}}),
                )],
                "tool_use",
            )
        }
        3 => (
            vec![tool(
                turn,
                "submit_for_review",
                json!({"summary": "Acme Robotics Q3 2026: revenue $1,250 million, gross margin 56%.", "evidence": {"claims": "recorded and verified"}}),
            )],
            "tool_use",
        ),
        _ => (vec![text("Submitted.")], "end_turn"),
    }
}

/// The text of the most recent tool results.
fn last_results(messages: &[Message]) -> String {
    messages
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| {
            m.content
                .iter()
                .map(|b| match b.get("content") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Array(a)) => text_of(a),
                    _ => b
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// Find "<metric words> ... <number> [million|billion|%]" in text: the quote
/// and the number as written.
fn find_figure(text: &str, metric: &str) -> Option<(String, f64)> {
    let lower = text.to_lowercase();
    let key = metric.replace('_', " ").to_lowercase();
    let at = lower.find(&key)?;
    let rest = &text[at..];
    let digits = rest.find(|c: char| c.is_ascii_digit())?;
    if digits > 80 {
        return None;
    }
    let num_end = rest[digits..]
        .find(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.'))
        .map(|e| digits + e)
        .unwrap_or(rest.len());
    let raw = rest[digits..num_end].trim_end_matches(['.', ',']);
    let value: f64 = raw.replace(',', "").parse().ok()?;
    let mut end = digits + raw.len();
    for unit in [" million", " billion", "%"] {
        if rest[end..].starts_with(unit) {
            end += unit.len();
            break;
        }
    }
    Some((rest[..end].to_string(), value))
}

fn matrix_worker(turn: usize, b: &str, messages: &[Message]) -> (Vec<Value>, &'static str) {
    let cell = line_value(b, "Matrix cell:").unwrap_or("").to_string();
    let source = line_value(b, "Source:")
        .unwrap_or("")
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string();
    let metric = line_value(b, "Metric:").unwrap_or("revenue").to_string();
    let period_end = "2026-09-30";
    match turn {
        0 => (
            vec![tool(turn, "read_source", json!({"id": source}))],
            "tool_use",
        ),
        1 => match find_figure(&last_results(messages), &metric) {
            Some((quote, value)) => (
                vec![tool(
                    turn,
                    "record_claim",
                    json!({"statement": format!("{metric} per the source: {quote}"), "metric": metric, "value": value,
                           "period_end": period_end, "source_id": source, "quote": quote}),
                )],
                "tool_use",
            ),
            None => (
                vec![tool(
                    turn,
                    "fill_matrix_cell",
                    json!({"cell": cell, "not_found": format!("the source does not state {metric}")}),
                )],
                "tool_use",
            ),
        },
        2 => {
            let res = last_results(messages);
            if res.contains("marked not found") {
                return (
                    vec![tool(
                        turn,
                        "submit_for_review",
                        json!({"summary": "The source does not contain the requested figure; cell marked not found."}),
                    )],
                    "tool_use",
                );
            }
            let claim = ids_in_last(messages).first().cloned().unwrap_or_default();
            (
                vec![tool(
                    turn,
                    "fill_matrix_cell",
                    json!({"cell": cell, "claim_id": claim}),
                )],
                "tool_use",
            )
        }
        3 => (
            vec![tool(
                turn,
                "submit_for_review",
                json!({"summary": "Filled the matrix cell with a verified, quoted claim.", "evidence": {"cell": cell}}),
            )],
            "tool_use",
        ),
        _ => (vec![text("Submitted.")], "end_turn"),
    }
}

/// The ensemble judge: read the comparison, carry one member's verified claim
/// forward through a pass-through formula, and submit a synthesis.
fn judge(turn: usize, messages: &[Message]) -> (Vec<Value>, &'static str) {
    match turn {
        0 => (vec![tool(turn, "ensemble_report", json!({}))], "tool_use"),
        1 => {
            // The first claim id listed under the agreements (or anywhere).
            let res = last_results(messages);
            let section = res.split("Agreements").nth(1).unwrap_or(&res);
            let claim = section
                .split(|c: char| !(c.is_ascii_hexdigit() || c == '-'))
                .find(|w| w.len() == 36 && uuid::Uuid::parse_str(w).is_ok())
                .unwrap_or("")
                .to_string();
            if claim.is_empty() {
                return (
                    vec![tool(
                        turn,
                        "submit_for_review",
                        json!({"summary": "No member produced verified claims; nothing to reconcile."}),
                    )],
                    "tool_use",
                );
            }
            (
                vec![tool(
                    turn,
                    "record_claim",
                    json!({"statement": "Judge carries forward the figure the members agree on", "metric": "reconciled", "formula": "x", "inputs": {"x": claim}}),
                )],
                "tool_use",
            )
        }
        2 => (
            vec![tool(
                turn,
                "submit_for_review",
                json!({"summary": "Reconciled the ensemble: the members agree on the key figure; no disagreements needed resolution.", "evidence": {"method": "ensemble_report"}}),
            )],
            "tool_use",
        ),
        _ => (vec![text("Submitted.")], "end_turn"),
    }
}

const RED_TEAM_DOC: &str = "Industry capacity report: competitor capacity additions of 40% next year could pressure pricing for the whole segment.";

/// The red team: store a contrarian source, record a quoted claim from it,
/// attach it against the thesis (when the target is one) and submit.
fn red_team(turn: usize, b: &str, messages: &[Message]) -> (Vec<Value>, &'static str) {
    let target = b
        .split("Red-team target:")
        .nth(1)
        .and_then(|r| r.lines().next())
        .unwrap_or("")
        .trim();
    let mut parts = target.split_whitespace();
    let kind = parts.next().unwrap_or("").to_string();
    let target_id = parts.next().unwrap_or("").to_string();
    let ids = ids_in_last(messages);
    match turn {
        0 => (
            vec![tool(
                turn,
                "add_source",
                json!({"kind": "note", "title": "Red team industry report", "content": RED_TEAM_DOC, "published_at": "2026-10-01"}),
            )],
            "tool_use",
        ),
        1 => (
            vec![tool(
                turn,
                "record_claim",
                json!({"statement": "Competitors plan capacity additions of 40% next year", "metric": "competitor_capacity_growth", "value": 40, "unit": "percent",
                       "source_id": ids.first().cloned().unwrap_or_default(), "quote": "competitor capacity additions of 40%"}),
            )],
            "tool_use",
        ),
        2 if kind == "thesis" => (
            vec![tool(
                turn,
                "add_thesis_evidence",
                json!({"thesis_id": target_id, "direction": "against", "note": "Supply response could compress pricing", "claim_id": ids.first().cloned().unwrap_or_default()}),
            )],
            "tool_use",
        ),
        2 | 3 => (
            vec![tool(
                turn,
                "submit_for_review",
                json!({"summary": "Main risk: competitor capacity additions of 40% could compress pricing.", "evidence": {"target": target}}),
            )],
            "tool_use",
        ),
        _ => (vec![text("Submitted.")], "end_turn"),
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
                "judge" => judge(turn, &req.messages),
                "red_team" => red_team(turn, &b, &req.messages),
                _ if b.contains("MOCK:research") => research_worker(turn, &req.messages),
                _ if b.contains("Matrix cell:") => matrix_worker(turn, &b, &req.messages),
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
