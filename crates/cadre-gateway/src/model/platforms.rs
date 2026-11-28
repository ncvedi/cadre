//! Claude on Amazon Bedrock and Google Cloud Vertex AI, for firms that must
//! keep inference inside their cloud account or region.
//!
//! Both take the Messages API body with two differences: the model goes in the
//! URL rather than the body, and an `anthropic_version` field names the
//! platform's API version. Model ids differ per platform, so each provider
//! takes a map from cadre's model names to platform ids.
//!
//! Status: request construction is unit-tested; neither provider has been
//! exercised against a live account from this repository. Verify against the
//! platform's current documentation before relying on it.
//!
//! - Bedrock: `CADRE_MODEL=bedrock`, `AWS_REGION`, `AWS_BEARER_TOKEN_BEDROCK`
//!   (a Bedrock API key), `CADRE_BEDROCK_MODELS` (JSON map, e.g.
//!   `{"claude-sonnet-5-5": "us.anthropic.claude-sonnet-5-5-v1:0"}`).
//! - Vertex: `CADRE_MODEL=vertex`, `CADRE_VERTEX_PROJECT`, `CADRE_VERTEX_REGION`,
//!   `CADRE_VERTEX_MODELS` (JSON map), and either `CADRE_VERTEX_ACCESS_TOKEN`
//!   or a `gcloud` on PATH (its access token is fetched and refreshed every 45
//!   minutes).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use cadre_core::{ModelError, ModelProvider, ModelRequest, ModelResponse};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::anthropic::error_from;

pub const BEDROCK_VERSION: &str = "bedrock-2023-05-31";
pub const VERTEX_VERSION: &str = "vertex-2023-10-16";

/// The Messages body for a cloud platform: no model field, a platform
/// version, prompt caching on the system prompt, and effort only when enabled.
pub fn platform_body(req: &ModelRequest, version: &str, with_effort: bool) -> Value {
    let mut body = json!({
        "anthropic_version": version,
        "max_tokens": req.max_tokens,
        "system": [{"type": "text", "text": req.system, "cache_control": {"type": "ephemeral"}}],
        "messages": req.messages,
    });
    if !req.tools.is_empty() {
        body["tools"] = json!(req.tools);
    }
    if with_effort {
        if let Some(e) = &req.effort {
            body["output_config"] = json!({"effort": e});
        }
    }
    body
}

fn models_from_env(var: &str) -> HashMap<String, String> {
    std::env::var(var)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(600))
        .build()
        .expect("http client")
}

async fn send(rb: reqwest::RequestBuilder) -> Result<ModelResponse, ModelError> {
    let resp = rb
        .send()
        .await
        .map_err(|e| ModelError::Network(e.to_string()))?;
    if resp.status().is_success() {
        return resp
            .json::<ModelResponse>()
            .await
            .map_err(|e| ModelError::Server(format!("could not parse response: {e}")));
    }
    Err(error_from(resp).await)
}

// ---------------------------------------------------------------------------
// Bedrock
// ---------------------------------------------------------------------------

pub struct BedrockProvider {
    client: reqwest::Client,
    region: String,
    token: String,
    models: HashMap<String, String>,
    effort: bool,
}

impl BedrockProvider {
    pub fn new(
        region: String,
        token: String,
        models: HashMap<String, String>,
        effort: bool,
    ) -> Self {
        BedrockProvider {
            client: client(),
            region,
            token,
            models,
            effort,
        }
    }

    pub fn from_env() -> Option<Self> {
        let region = std::env::var("AWS_REGION")
            .or_else(|_| std::env::var("AWS_DEFAULT_REGION"))
            .ok()?;
        let token = std::env::var("AWS_BEARER_TOKEN_BEDROCK")
            .ok()
            .filter(|t| !t.is_empty())?;
        Some(Self::new(
            region,
            token,
            models_from_env("CADRE_BEDROCK_MODELS"),
            std::env::var("CADRE_PLATFORM_EFFORT")
                .map(|v| v == "1")
                .unwrap_or(false),
        ))
    }

    pub fn url(&self, model: &str) -> String {
        let id = self.models.get(model).map(String::as_str).unwrap_or(model);
        let encoded: String = id
            .chars()
            .map(|c| match c {
                ':' => "%3A".to_string(),
                '/' => "%2F".to_string(),
                c => c.to_string(),
            })
            .collect();
        format!(
            "https://bedrock-runtime.{}.amazonaws.com/model/{encoded}/invoke",
            self.region
        )
    }
}

#[async_trait]
impl ModelProvider for BedrockProvider {
    fn name(&self) -> &str {
        "bedrock"
    }
    async fn complete(&self, req: &ModelRequest) -> Result<ModelResponse, ModelError> {
        let body = platform_body(req, BEDROCK_VERSION, self.effort);
        send(
            self.client
                .post(self.url(&req.model))
                .bearer_auth(&self.token)
                .header("content-type", "application/json")
                .header("accept", "application/json")
                .json(&body),
        )
        .await
    }
}

// ---------------------------------------------------------------------------
// Vertex AI
// ---------------------------------------------------------------------------

enum TokenSource {
    Static(String),
    Gcloud(Mutex<Option<(String, Instant)>>),
}

pub struct VertexProvider {
    client: reqwest::Client,
    project: String,
    region: String,
    models: HashMap<String, String>,
    token: TokenSource,
    effort: bool,
}

impl VertexProvider {
    pub fn from_env() -> Option<Self> {
        let project = std::env::var("CADRE_VERTEX_PROJECT").ok()?;
        let region = std::env::var("CADRE_VERTEX_REGION").unwrap_or_else(|_| "us-east5".into());
        let token = match std::env::var("CADRE_VERTEX_ACCESS_TOKEN")
            .ok()
            .filter(|t| !t.is_empty())
        {
            Some(t) => TokenSource::Static(t),
            None => TokenSource::Gcloud(Mutex::new(None)),
        };
        Some(VertexProvider {
            client: client(),
            project,
            region,
            models: models_from_env("CADRE_VERTEX_MODELS"),
            token,
            effort: std::env::var("CADRE_PLATFORM_EFFORT")
                .map(|v| v == "1")
                .unwrap_or(false),
        })
    }

    pub fn url(&self, model: &str) -> String {
        let id = self.models.get(model).map(String::as_str).unwrap_or(model);
        let host = if self.region == "global" {
            "aiplatform.googleapis.com".to_string()
        } else {
            format!("{}-aiplatform.googleapis.com", self.region)
        };
        format!(
            "https://{host}/v1/projects/{}/locations/{}/publishers/anthropic/models/{id}:rawPredict",
            self.project, self.region
        )
    }

    async fn access_token(&self) -> Result<String, ModelError> {
        match &self.token {
            TokenSource::Static(t) => Ok(t.clone()),
            TokenSource::Gcloud(cache) => {
                let mut c = cache.lock().await;
                if let Some((t, at)) = c.as_ref() {
                    if at.elapsed() < Duration::from_secs(45 * 60) {
                        return Ok(t.clone());
                    }
                }
                let out = tokio::process::Command::new("gcloud")
                    .args(["auth", "print-access-token"])
                    .output()
                    .await
                    .map_err(|e| {
                        ModelError::Client(format!("could not run gcloud for a Vertex token: {e}"))
                    })?;
                if !out.status.success() {
                    return Err(ModelError::Client(format!(
                        "gcloud auth print-access-token failed: {}",
                        String::from_utf8_lossy(&out.stderr)
                    )));
                }
                let t = String::from_utf8_lossy(&out.stdout).trim().to_string();
                *c = Some((t.clone(), Instant::now()));
                Ok(t)
            }
        }
    }
}

#[async_trait]
impl ModelProvider for VertexProvider {
    fn name(&self) -> &str {
        "vertex"
    }
    async fn complete(&self, req: &ModelRequest) -> Result<ModelResponse, ModelError> {
        let token = self.access_token().await?;
        let body = platform_body(req, VERTEX_VERSION, self.effort);
        send(
            self.client
                .post(self.url(&req.model))
                .bearer_auth(token)
                .header("content-type", "application/json")
                .json(&body),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadre_core::{Message, ToolSpec};

    fn req() -> ModelRequest {
        ModelRequest {
            model: "claude-sonnet-5-5".into(),
            system: "sys".into(),
            messages: vec![Message::user_text("hi")],
            tools: vec![ToolSpec {
                name: "t".into(),
                description: "d".into(),
                input_schema: json!({"type": "object"}),
            }],
            max_tokens: 1000,
            effort: Some("high".into()),
        }
    }

    #[test]
    fn platform_bodies_put_the_model_in_the_url() {
        let b = platform_body(&req(), BEDROCK_VERSION, false);
        assert!(b.get("model").is_none());
        assert_eq!(b["anthropic_version"], BEDROCK_VERSION);
        assert_eq!(b["system"][0]["cache_control"]["type"], "ephemeral");
        assert!(b.get("output_config").is_none());
        assert_eq!(
            platform_body(&req(), VERTEX_VERSION, true)["output_config"]["effort"],
            "high"
        );
    }

    #[test]
    fn urls_map_and_encode_model_ids() {
        let p = BedrockProvider::new(
            "us-east-1".into(),
            "k".into(),
            [(
                "claude-sonnet-5-5".to_string(),
                "us.anthropic.claude-sonnet-5-5-v1:0".to_string(),
            )]
            .into(),
            false,
        );
        assert_eq!(
            p.url("claude-sonnet-5-5"),
            "https://bedrock-runtime.us-east-1.amazonaws.com/model/us.anthropic.claude-sonnet-5-5-v1%3A0/invoke"
        );
        let v = VertexProvider {
            client: client(),
            project: "p".into(),
            region: "us-east5".into(),
            models: HashMap::new(),
            token: TokenSource::Static("t".into()),
            effort: false,
        };
        assert_eq!(
            v.url("claude-opus-5-5"),
            "https://us-east5-aiplatform.googleapis.com/v1/projects/p/locations/us-east5/publishers/anthropic/models/claude-opus-5-5:rawPredict"
        );
    }
}
