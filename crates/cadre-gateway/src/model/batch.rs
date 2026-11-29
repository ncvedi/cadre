//! Anthropic Message Batches: asynchronous, single-turn requests at half the
//! token price, for work that can wait (overnight extraction sweeps over
//! hundreds of filings, large eval runs).
//!
//! `POST /v1/messages/batches` with `{requests: [{custom_id, params}]}`,
//! poll `GET /v1/messages/batches/{id}` until `processing_status` is
//! `ended`, then stream the JSONL at `results_url`.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};

/// Batch pricing is half of the interactive price.
pub const BATCH_DISCOUNT: f64 = 0.5;

#[derive(Debug, Clone)]
pub struct BatchStatus {
    pub ended: bool,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct BatchResult {
    pub custom_id: String,
    /// succeeded | errored | canceled | expired
    pub status: String,
    pub message: Option<Value>,
    pub error: Option<Value>,
}

impl BatchResult {
    pub fn text(&self) -> Option<String> {
        let m = self.message.as_ref()?;
        Some(
            m["content"]
                .as_array()?
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }
    pub fn usage(&self) -> cadre_core::Usage {
        self.message
            .as_ref()
            .and_then(|m| serde_json::from_value(m["usage"].clone()).ok())
            .unwrap_or_default()
    }
}

#[async_trait]
pub trait BatchProvider: Send + Sync {
    fn name(&self) -> &str;
    async fn submit(&self, requests: &[(String, Value)]) -> Result<String>;
    async fn status(&self, id: &str) -> Result<BatchStatus>;
    async fn results(&self, id: &str) -> Result<Vec<BatchResult>>;
}

pub struct AnthropicBatches {
    key: String,
    base: String,
    http: reqwest::Client,
}

impl AnthropicBatches {
    pub fn new(key: String, base: Option<String>) -> Self {
        AnthropicBatches {
            key,
            base: base.unwrap_or_else(|| "https://api.anthropic.com".into()),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(120))
                .build()
                .expect("http client"),
        }
    }

    fn req(&self, r: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        r.header("x-api-key", &self.key)
            .header("anthropic-version", super::anthropic::API_VERSION)
    }
}

#[async_trait]
impl BatchProvider for AnthropicBatches {
    fn name(&self) -> &str {
        "anthropic"
    }

    async fn submit(&self, requests: &[(String, Value)]) -> Result<String> {
        let body = json!({"requests": requests.iter().map(|(id, p)| json!({"custom_id": id, "params": p})).collect::<Vec<_>>()});
        let r = self
            .req(self.http.post(format!("{}/v1/messages/batches", self.base)))
            .json(&body)
            .send()
            .await?;
        if !r.status().is_success() {
            bail!(
                "batch submit returned HTTP {}: {}",
                r.status(),
                r.text().await.unwrap_or_default()
            );
        }
        let v: Value = r.json().await?;
        v["id"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| anyhow!("batch response has no id"))
    }

    async fn status(&self, id: &str) -> Result<BatchStatus> {
        let r = self
            .req(
                self.http
                    .get(format!("{}/v1/messages/batches/{id}", self.base)),
            )
            .send()
            .await?;
        if !r.status().is_success() {
            bail!("batch status returned HTTP {}", r.status());
        }
        let v: Value = r.json().await?;
        let status = v["processing_status"]
            .as_str()
            .unwrap_or("unknown")
            .to_string();
        Ok(BatchStatus {
            ended: status == "ended",
            status,
        })
    }

    async fn results(&self, id: &str) -> Result<Vec<BatchResult>> {
        let r = self
            .req(
                self.http
                    .get(format!("{}/v1/messages/batches/{id}", self.base)),
            )
            .send()
            .await?;
        let v: Value = r.json().await?;
        let url = v["results_url"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("{}/v1/messages/batches/{id}/results", self.base));
        let body = self
            .req(self.http.get(url))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        Ok(parse_results(&body))
    }
}

/// Parse the results JSONL.
pub fn parse_results(body: &str) -> Vec<BatchResult> {
    body.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|v| BatchResult {
            custom_id: v["custom_id"].as_str().unwrap_or("").to_string(),
            status: v["result"]["type"]
                .as_str()
                .unwrap_or("errored")
                .to_string(),
            message: v["result"].get("message").cloned(),
            error: v["result"].get("error").cloned(),
        })
        .collect()
}

/// A deterministic batch provider for tests and dry runs. Each request is
/// answered at once: for extraction prompts listing `Metrics: a, b`, it scans
/// the request text for "<metric words> ... <number>" and returns a JSON array
/// of figures with exact quotes; otherwise it echoes a short summary.
#[derive(Default)]
pub struct MockBatches {
    store: std::sync::Mutex<std::collections::HashMap<String, Vec<(String, Value)>>>,
}

fn figure(text: &str, metric: &str) -> Option<(String, f64)> {
    let lower = text.to_lowercase();
    let key = metric.replace('_', " ").to_lowercase();
    let at = lower.find(&key)?;
    let rest = &text[at..];
    let d = rest.find(|c: char| c.is_ascii_digit())?;
    if d > 80 {
        return None;
    }
    let end = rest[d..]
        .find(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.'))
        .map(|e| d + e)
        .unwrap_or(rest.len());
    let raw = rest[d..end].trim_end_matches(['.', ',']);
    let v: f64 = raw.replace(',', "").parse().ok()?;
    let mut e2 = d + raw.len();
    for u in [" million", " billion", "%"] {
        if rest[e2..].starts_with(u) {
            e2 += u.len();
            break;
        }
    }
    Some((rest[..e2].to_string(), v))
}

#[async_trait]
impl BatchProvider for MockBatches {
    fn name(&self) -> &str {
        "mock"
    }
    async fn submit(&self, requests: &[(String, Value)]) -> Result<String> {
        let id = format!("msgbatch_mock_{}", uuid::Uuid::new_v4().simple());
        self.store
            .lock()
            .expect("lock")
            .insert(id.clone(), requests.to_vec());
        Ok(id)
    }
    async fn status(&self, id: &str) -> Result<BatchStatus> {
        if !self.store.lock().expect("lock").contains_key(id) {
            bail!("unknown batch {id}");
        }
        Ok(BatchStatus {
            ended: true,
            status: "ended".into(),
        })
    }
    async fn results(&self, id: &str) -> Result<Vec<BatchResult>> {
        let reqs = self
            .store
            .lock()
            .expect("lock")
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("unknown batch {id}"))?;
        Ok(reqs
            .into_iter()
            .map(|(cid, p)| {
                let text: String = p["messages"].as_array().into_iter().flatten().map(|m| m["content"].as_str().map(String::from).unwrap_or_else(|| m["content"].to_string())).collect::<Vec<_>>().join("\n");
                let metrics: Vec<String> = text
                    .lines()
                    .find_map(|l| l.strip_prefix("Metrics:"))
                    .map(|m| m.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
                    .unwrap_or_default();
                let out = if metrics.is_empty() {
                    "Summary: processed.".to_string()
                } else {
                    let doc = text.split("<document").nth(1).unwrap_or(&text);
                    let figs: Vec<Value> = metrics.iter().filter_map(|m| figure(doc, m).map(|(q, v)| json!({"metric": m, "value": v, "quote": q}))).collect();
                    serde_json::to_string(&figs).unwrap_or_default()
                };
                let input = (text.len() / 4) as u64;
                BatchResult {
                    custom_id: cid,
                    status: "succeeded".into(),
                    message: Some(json!({"content": [{"type": "text", "text": out}], "usage": {"input_tokens": input, "output_tokens": 60}})),
                    error: None,
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_result_lines() {
        let body = r#"{"custom_id":"a","result":{"type":"succeeded","message":{"content":[{"type":"text","text":"hi"}],"usage":{"input_tokens":10,"output_tokens":2}}}}
{"custom_id":"b","result":{"type":"errored","error":{"type":"invalid_request"}}}"#;
        let r = parse_results(body);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].text().as_deref(), Some("hi"));
        assert_eq!(r[0].usage().input_tokens, 10);
        assert_eq!(r[1].status, "errored");
    }
}
