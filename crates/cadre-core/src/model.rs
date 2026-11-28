//! Model wire types, kept close to the Claude Messages API.
//!
//! Content blocks are stored as raw JSON (`serde_json::Value`) on purpose: the
//! API requires thinking blocks to be passed back unchanged, and keeping the
//! exact blocks lets the runtime replay a session byte for byte after a crash.

use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Message {
    pub role: String,
    pub content: Vec<Value>,
}

impl Message {
    pub fn user_text(text: impl Into<String>) -> Self {
        Message {
            role: "user".into(),
            content: vec![json!({"type": "text", "text": text.into()})],
        }
    }

    pub fn user_blocks(content: Vec<Value>) -> Self {
        Message {
            role: "user".into(),
            content,
        }
    }

    pub fn assistant(content: Vec<Value>) -> Self {
        Message {
            role: "assistant".into(),
            content,
        }
    }

    /// Rough size estimate used for context management (about 4 characters per token).
    pub fn approx_tokens(&self) -> usize {
        self.content
            .iter()
            .map(|b| b.to_string().len() / 4 + 4)
            .sum()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone)]
pub struct ModelRequest {
    pub model: String,
    /// Stable system prompt. The gateway marks it as a prompt-cache breakpoint.
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub max_tokens: u32,
    /// `low` | `medium` | `high` | `xhigh` | `max`; sent as `output_config.effort`.
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_read_input_tokens: u64,
    #[serde(default)]
    pub cache_creation_input_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelResponse {
    #[serde(default)]
    pub id: String,
    pub model: String,
    pub content: Vec<Value>,
    #[serde(default)]
    pub stop_reason: Option<String>,
    #[serde(default)]
    pub usage: Usage,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolUse {
    pub id: String,
    pub name: String,
    pub input: Value,
}

pub fn tool_uses(content: &[Value]) -> Vec<ToolUse> {
    content
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
        .map(|b| ToolUse {
            id: b["id"].as_str().unwrap_or_default().to_string(),
            name: b["name"].as_str().unwrap_or_default().to_string(),
            input: b.get("input").cloned().unwrap_or(Value::Null),
        })
        .collect()
}

pub fn text_of(content: &[Value]) -> String {
    content
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

impl ModelResponse {
    pub fn tool_uses(&self) -> Vec<ToolUse> {
        tool_uses(&self.content)
    }

    pub fn text(&self) -> String {
        text_of(&self.content)
    }

    pub fn stop_reason(&self) -> &str {
        self.stop_reason.as_deref().unwrap_or("end_turn")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("rate limited")]
    RateLimited { retry_after: Option<Duration> },
    #[error("provider overloaded")]
    Overloaded,
    #[error("provider server error: {0}")]
    Server(String),
    #[error("request rejected: {0}")]
    Client(String),
    #[error("network error: {0}")]
    Network(String),
}

impl ModelError {
    /// Whether the same request may succeed if retried (here or on another provider).
    pub fn retryable(&self) -> bool {
        !matches!(self, ModelError::Client(_))
    }
}

/// A source of model completions: the Claude API, Bedrock, Vertex AI, or the mock.
#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn name(&self) -> &str;
    async fn complete(&self, req: &ModelRequest) -> Result<ModelResponse, ModelError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_tool_uses_and_text() {
        let content = vec![
            json!({"type": "thinking", "thinking": "", "signature": "x"}),
            json!({"type": "text", "text": "hello"}),
            json!({"type": "tool_use", "id": "t1", "name": "get_task", "input": {}}),
        ];
        let uses = tool_uses(&content);
        assert_eq!(uses.len(), 1);
        assert_eq!(uses[0].name, "get_task");
        assert_eq!(text_of(&content), "hello");
    }
}
