//! Claude Messages API provider over raw HTTP (there is no official Rust SDK).
//!
//! - `anthropic-version: 2026-10-21`.
//! - The system prompt is a prompt-cache breakpoint, and top-level
//!   `cache_control` caches the growing conversation, so repeated agent turns
//!   read most of their input from cache.
//! - Thinking is left at the model default (adaptive on current models); depth
//!   is set with `output_config.effort`. Thinking blocks come back in `content`
//!   and are passed back unchanged on the next turn.
//! - On Claude Opus 5.5 and Sonnet 5.5, server-side refusal fallbacks are on by
//!   default (`fallbacks: "default"`); turn off with `CADRE_REFUSAL_FALLBACK=0`.

use std::time::Duration;

use async_trait::async_trait;
use cadre_core::{ModelError, ModelProvider, ModelRequest, ModelResponse};
use serde_json::{json, Value};

pub const API_VERSION: &str = "2026-10-21";
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

pub struct AnthropicProvider {
    client: reqwest::Client,
    api_key: String,
    base_url: String,
    refusal_fallback: bool,
}

impl AnthropicProvider {
    pub fn new(api_key: String, base_url: Option<String>, refusal_fallback: bool) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(600))
            .build()
            .expect("http client");
        AnthropicProvider {
            client,
            api_key,
            base_url: base_url.unwrap_or_else(|| "https://api.anthropic.com".into()),
            refusal_fallback,
        }
    }

    /// Reads `ANTHROPIC_API_KEY`, optional `ANTHROPIC_BASE_URL` and `CADRE_REFUSAL_FALLBACK`.
    pub fn from_env() -> Option<Self> {
        let key = std::env::var("ANTHROPIC_API_KEY")
            .ok()
            .filter(|k| !k.is_empty())?;
        let base = std::env::var("ANTHROPIC_BASE_URL")
            .ok()
            .filter(|b| !b.is_empty());
        let fallback = std::env::var("CADRE_REFUSAL_FALLBACK")
            .map(|v| v != "0")
            .unwrap_or(true);
        Some(Self::new(key, base, fallback))
    }

    pub fn body(&self, req: &ModelRequest) -> (Value, bool) {
        let mut body = json!({
            "model": req.model,
            "max_tokens": req.max_tokens,
            "system": [{"type": "text", "text": req.system, "cache_control": {"type": "ephemeral"}}],
            "messages": req.messages,
            "cache_control": {"type": "ephemeral"},
        });
        if !req.tools.is_empty() {
            body["tools"] = json!(req.tools);
        }
        if let Some(effort) = &req.effort {
            body["output_config"] = json!({"effort": effort});
        }
        let fallback = self.refusal_fallback
            && matches!(req.model.as_str(), "claude-opus-5-5" | "claude-sonnet-5-5");
        if fallback {
            body["fallbacks"] = json!("default");
        }
        (body, fallback)
    }
}

#[async_trait]
impl ModelProvider for AnthropicProvider {
    fn name(&self) -> &str {
        "anthropic"
    }

    async fn complete(&self, req: &ModelRequest) -> Result<ModelResponse, ModelError> {
        let (body, fallback) = self.body(req);
        let mut rb = self
            .client
            .post(format!("{}/v1/messages", self.base_url))
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", API_VERSION)
            .header("content-type", "application/json")
            .json(&body);
        if fallback {
            rb = rb.header("anthropic-beta", FALLBACK_BETA);
        }
        let resp = rb
            .send()
            .await
            .map_err(|e| ModelError::Network(e.to_string()))?;
        let status = resp.status();
        if status.is_success() {
            return resp
                .json::<ModelResponse>()
                .await
                .map_err(|e| ModelError::Server(format!("could not parse response: {e}")));
        }
        Err(error_from(resp).await)
    }
}

/// Map a failed HTTP response from any Claude endpoint (first-party, Bedrock,
/// Vertex) to a gateway error, honoring `retry-after` and `x-should-retry`.
pub async fn error_from(resp: reqwest::Response) -> ModelError {
    let status = resp.status();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<f64>().ok())
        .map(Duration::from_secs_f64);
    let should_retry = resp
        .headers()
        .get("x-should-retry")
        .and_then(|v| v.to_str().ok())
        .map(|v| v == "true");
    let text = resp.text().await.unwrap_or_default();
    match status.as_u16() {
        429 => ModelError::RateLimited { retry_after },
        529 | 503 => ModelError::Overloaded,
        408 | 409 => ModelError::Server(format!("{status}: {text}")),
        s if s >= 500 => match should_retry {
            Some(false) => ModelError::Client(format!("{status}: {text}")),
            _ => ModelError::Server(format!("{status}: {text}")),
        },
        _ => ModelError::Client(format!("{status}: {text}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadre_core::{Message, ToolSpec};

    #[test]
    fn request_body_shape() {
        let p = AnthropicProvider::new("k".into(), None, true);
        let req = ModelRequest {
            model: "claude-sonnet-5-5".into(),
            system: "sys".into(),
            messages: vec![Message::user_text("hi")],
            tools: vec![ToolSpec {
                name: "t".into(),
                description: "d".into(),
                input_schema: json!({"type": "object"}),
            }],
            max_tokens: 1000,
            effort: Some("medium".into()),
        };
        let (body, fallback) = p.body(&req);
        assert!(fallback);
        assert_eq!(body["fallbacks"], "default");
        assert_eq!(body["output_config"]["effort"], "medium");
        assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
        assert!(body.get("thinking").is_none());
        assert!(body.get("temperature").is_none());

        let req = ModelRequest {
            model: "claude-haiku-5-5".into(),
            ..req
        };
        let (body, fallback) = p.body(&req);
        assert!(!fallback);
        assert!(body.get("fallbacks").is_none());
    }
}
