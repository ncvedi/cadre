//! OpenAI-compatible private/local `ModelProvider` for self-hosted vLLM, SGLang,
//! TensorRT-LLM, NIM, Ollama, or internal LiteLLM proxies (Track X1), plus
//! `CADRE_AIRGAP=1` endpoint validation refusing public internet egress.

use std::net::IpAddr;
use std::time::Duration;

use async_trait::async_trait;
use cadre_core::{ModelError, ModelProvider, ModelRequest, ModelResponse, Usage};
use serde_json::{json, Value};

pub struct OpenAiCompatProvider {
    client: reqwest::Client,
    base_url: String,
    api_key: Option<String>,
    model_override: Option<String>,
}

impl OpenAiCompatProvider {
    pub fn new(
        base_url: String,
        api_key: Option<String>,
        model_override: Option<String>,
    ) -> anyhow::Result<Self> {
        if std::env::var("CADRE_AIRGAP").as_deref() == Ok("1") {
            validate_airgap_endpoint(&base_url)?;
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(600))
            .build()?;
        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            model_override,
        })
    }

    pub fn from_env() -> anyhow::Result<Option<Self>> {
        let Some(base) = std::env::var("CADRE_OPENAI_BASE_URL")
            .ok()
            .filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };
        let key = std::env::var("CADRE_OPENAI_API_KEY")
            .ok()
            .filter(|s| !s.is_empty());
        let model = std::env::var("CADRE_OPENAI_MODEL")
            .ok()
            .filter(|s| !s.is_empty());
        Ok(Some(Self::new(base, key, model)?))
    }

    pub fn build_request_body(&self, req: &ModelRequest) -> Value {
        let mut messages = vec![json!({"role": "system", "content": req.system})];
        for m in &req.messages {
            let mut text_parts = vec![];
            let mut tool_calls = vec![];
            let mut tool_results = vec![];
            for b in &m.content {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = b.get("text").and_then(Value::as_str) {
                            text_parts.push(t.to_string());
                        }
                    }
                    Some("tool_use") => {
                        tool_calls.push(json!({
                            "id": b["id"],
                            "type": "function",
                            "function": {
                                "name": b["name"],
                                "arguments": b.get("input").unwrap_or(&json!({})).to_string()
                            }
                        }));
                    }
                    Some("tool_result") => {
                        tool_results.push(json!({
                            "role": "tool",
                            "tool_call_id": b["tool_use_id"],
                            "content": b.get("content").and_then(Value::as_str).unwrap_or_default()
                        }));
                    }
                    _ => {}
                }
            }
            if !tool_results.is_empty() {
                messages.extend(tool_results);
            } else if !tool_calls.is_empty() {
                messages.push(json!({
                    "role": "assistant",
                    "content": if text_parts.is_empty() { Value::Null } else { json!(text_parts.join("\n")) },
                    "tool_calls": tool_calls
                }));
            } else {
                messages.push(json!({
                    "role": m.role,
                    "content": text_parts.join("\n")
                }));
            }
        }
        let mut body = json!({
            "model": self.model_override.as_deref().unwrap_or(&req.model),
            "max_tokens": req.max_tokens,
            "messages": messages,
        });
        if !req.tools.is_empty() {
            let tools: Vec<Value> = req
                .tools
                .iter()
                .map(|t| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": t.name,
                            "description": t.description,
                            "parameters": t.input_schema
                        }
                    })
                })
                .collect();
            body["tools"] = json!(tools);
        }
        body
    }

    pub fn parse_response(v: &Value, fallback_model: &str) -> Result<ModelResponse, ModelError> {
        let choice = v
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .ok_or_else(|| {
                ModelError::Server("OpenAI-compatible response missing choices".into())
            })?;
        let msg = &choice["message"];
        let mut content = vec![];
        if let Some(rc) = msg.get("reasoning_content").and_then(Value::as_str) {
            if !rc.is_empty() {
                content.push(json!({"type": "thinking", "thinking": rc}));
            }
        }
        if let Some(text) = msg.get("content").and_then(Value::as_str) {
            if !text.is_empty() {
                content.push(json!({"type": "text", "text": text}));
            }
        }
        if let Some(tcs) = msg.get("tool_calls").and_then(Value::as_array) {
            for tc in tcs {
                let args_str = tc["function"]["arguments"].as_str().unwrap_or("{}");
                let input: Value = serde_json::from_str(args_str).unwrap_or_else(|_| json!({}));
                content.push(json!({
                    "type": "tool_use",
                    "id": tc["id"].as_str().unwrap_or("call_0"),
                    "name": tc["function"]["name"].as_str().unwrap_or_default(),
                    "input": input
                }));
            }
        }
        let usage = Usage {
            input_tokens: v["usage"]["prompt_tokens"].as_u64().unwrap_or(0),
            output_tokens: v["usage"]["completion_tokens"].as_u64().unwrap_or(0),
            cache_read_input_tokens: v["usage"]["prompt_tokens_details"]["cached_tokens"]
                .as_u64()
                .unwrap_or(0),
            cache_creation_input_tokens: 0,
        };
        let stop_reason = match choice["finish_reason"].as_str() {
            Some("tool_calls") => Some("tool_use".into()),
            Some("length") => Some("max_tokens".into()),
            Some("stop") | None => Some("end_turn".into()),
            Some(other) => Some(other.into()),
        };
        Ok(ModelResponse {
            id: v["id"].as_str().unwrap_or_default().into(),
            model: v["model"].as_str().unwrap_or(fallback_model).into(),
            content,
            stop_reason,
            usage,
        })
    }
}

/// Validates that an endpoint URL stays strictly inside loopback, private RFC1918,
/// or `.internal`/`.local`/`.svc.cluster.local` VPC domains when `CADRE_AIRGAP=1`.
pub fn validate_airgap_endpoint(url_str: &str) -> anyhow::Result<()> {
    let parsed = url::Url::parse(url_str)
        .map_err(|e| anyhow::anyhow!("airgap endpoint parse error: {e}"))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("airgap endpoint missing host"))?
        .trim_matches(|c| c == '[' || c == ']');
    let ok = if host.eq_ignore_ascii_case("localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".svc.cluster.local")
    {
        true
    } else if let Ok(ip) = host.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
            IpAddr::V6(v6) => v6.is_loopback(),
        }
    } else {
        false
    };
    if !ok {
        anyhow::bail!(
            "CADRE_AIRGAP=1 refused non-private endpoint host '{host}' (only loopback, RFC1918, or internal VPC domains allowed)"
        );
    }
    Ok(())
}

#[async_trait]
impl ModelProvider for OpenAiCompatProvider {
    fn name(&self) -> &str {
        "openai_compat"
    }

    async fn complete(&self, req: &ModelRequest) -> Result<ModelResponse, ModelError> {
        let body = self.build_request_body(req);
        let mut rb = self
            .client
            .post(format!("{}/v1/chat/completions", self.base_url))
            .header("content-type", "application/json")
            .json(&body);
        if let Some(k) = &self.api_key {
            rb = rb.bearer_auth(k);
        }
        let resp = rb
            .send()
            .await
            .map_err(|e| ModelError::Network(e.to_string()))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| ModelError::Network(e.to_string()))?;
        if status.as_u16() == 429 {
            return Err(ModelError::RateLimited { retry_after: None });
        }
        if status.is_server_error() {
            return Err(ModelError::Server(format!("{status}: {text}")));
        }
        if !status.is_success() {
            return Err(ModelError::Client(format!("{status}: {text}")));
        }
        let val: Value =
            serde_json::from_str(&text).map_err(|e| ModelError::Server(e.to_string()))?;
        Self::parse_response(&val, &req.model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadre_core::{Message, ToolSpec};

    #[test]
    fn airgap_validator_blocks_public_hosts_and_allows_private() {
        assert!(validate_airgap_endpoint("http://127.0.0.1:8000").is_ok());
        assert!(validate_airgap_endpoint("http://10.24.0.5:8000").is_ok());
        assert!(validate_airgap_endpoint("http://vllm.inference.svc.cluster.local:8000").is_ok());
        assert!(validate_airgap_endpoint("https://api.openai.com").is_err());
        assert!(validate_airgap_endpoint("https://8.8.8.8:8000").is_err());
    }

    #[test]
    fn openai_compat_formats_tools_and_parses_reasoning_and_tool_calls() {
        let p = OpenAiCompatProvider::new("http://127.0.0.1:8000".into(), None, None).unwrap();
        let req = ModelRequest {
            model: "qwen-3-72b".into(),
            system: "You are a quant analyst.".into(),
            messages: vec![Message::user_text("Check NVDA")],
            tools: vec![ToolSpec {
                name: "query_metric".into(),
                description: "Read metric".into(),
                input_schema: json!({"type": "object"}),
            }],
            max_tokens: 1024,
            effort: None,
        };
        let body = p.build_request_body(&req);
        assert_eq!(body["tools"][0]["function"]["name"], "query_metric");

        let raw = json!({
            "id": "cmpl_1",
            "model": "qwen-3-72b",
            "choices": [{
                "finish_reason": "tool_calls",
                "message": {
                    "reasoning_content": "Let me check metrics first.",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_9",
                        "type": "function",
                        "function": {"name": "query_metric", "arguments": "{\"metric\":\"revenue\"}"}
                    }]
                }
            }],
            "usage": {"prompt_tokens": 100, "completion_tokens": 25, "prompt_tokens_details": {"cached_tokens": 80}}
        });
        let resp = OpenAiCompatProvider::parse_response(&raw, "qwen-3-72b").unwrap();
        assert_eq!(resp.stop_reason(), "tool_use");
        assert_eq!(resp.tool_uses().len(), 1);
        assert_eq!(resp.usage.cache_read_input_tokens, 80);
    }
}
