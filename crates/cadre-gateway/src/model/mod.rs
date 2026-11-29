//! The model gateway: routing across providers, concurrency limits, retries
//! with backoff, failover, budget enforcement before every call, and metering.

pub mod anthropic;
pub mod batch;
pub mod mock;
pub mod openai_compat;
pub mod platforms;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use cadre_core::{ModelError, ModelProvider, ModelRequest, ModelResponse, Usage};
use cadre_store::Store;
use tokio::sync::{Mutex, Semaphore};
use uuid::Uuid;

/// Prices in USD per million tokens. Verify against the firm's own agreement;
/// Bedrock and Vertex AI prices differ from the first-party API.
#[derive(Debug, Clone, Copy)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

#[derive(Debug, Clone)]
pub struct Prices {
    map: HashMap<String, Price>,
    fallback: Price,
}

impl Prices {
    pub fn defaults() -> Self {
        let mut map = HashMap::new();
        map.insert(
            "claude-opus-5-5".into(),
            Price {
                input: 4.0,
                output: 20.0,
                cache_read: 0.20,
                cache_write: 5.0,
            },
        );
        map.insert(
            "claude-sonnet-5-5".into(),
            Price {
                input: 2.0,
                output: 10.0,
                cache_read: 0.10,
                cache_write: 2.5,
            },
        );
        map.insert(
            "claude-haiku-5-5".into(),
            Price {
                input: 0.10,
                output: 0.50,
                cache_read: 0.01,
                cache_write: 0.125,
            },
        );
        Prices {
            map,
            // Unknown models are priced like the most expensive default, so budgets stay safe.
            fallback: Price {
                input: 4.0,
                output: 20.0,
                cache_read: 0.20,
                cache_write: 5.0,
            },
        }
    }

    pub fn knows(&self, model: &str) -> bool {
        self.map.contains_key(model)
    }

    /// Defaults overlaid with a JSON file of USD-per-million-token prices:
    /// `{"claude-sonnet-5-5": {"input": 2.0, "output": 10.0, "cache_read": 0.1, "cache_write": 2.5}}`.
    /// A `"fallback"` entry replaces the price used for unknown models.
    pub fn with_overrides_json(mut self, text: &str) -> anyhow::Result<Self> {
        #[derive(serde::Deserialize)]
        struct P {
            input: f64,
            output: f64,
            #[serde(default)]
            cache_read: Option<f64>,
            #[serde(default)]
            cache_write: Option<f64>,
        }
        let map: HashMap<String, P> = serde_json::from_str(text)?;
        for (model, p) in map {
            let price = Price {
                input: p.input,
                output: p.output,
                cache_read: p.cache_read.unwrap_or(p.input * 0.1),
                cache_write: p.cache_write.unwrap_or(p.input * 1.25),
            };
            if model == "fallback" {
                self.fallback = price;
            } else {
                self.map.insert(model, price);
            }
        }
        Ok(self)
    }

    pub fn set(&mut self, model: &str, price: Price) {
        self.map.insert(model.to_string(), price);
    }

    /// USD per million tokens times tokens is exactly micro-dollars.
    pub fn cost_micros(&self, model: &str, u: &Usage) -> i64 {
        let p = self.map.get(model).copied().unwrap_or(self.fallback);
        (u.input_tokens as f64 * p.input
            + u.output_tokens as f64 * p.output
            + u.cache_read_input_tokens as f64 * p.cache_read
            + u.cache_creation_input_tokens as f64 * p.cache_write)
            .round() as i64
    }
}

#[derive(Debug)]
pub struct Completion {
    pub response: ModelResponse,
    pub cost_micros: i64,
    pub provider: String,
}

#[derive(Debug)]
pub enum GatewayError {
    /// The task, an ancestor or the project has no budget left.
    Budget(String),
    /// The model declined the request (`stop_reason: refusal`).
    Refused(String),
    /// Every provider failed after retries.
    Exhausted(String),
}

impl std::error::Error for GatewayError {}

impl std::fmt::Display for GatewayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GatewayError::Budget(s) => write!(f, "budget exhausted: {s}"),
            GatewayError::Refused(s) => write!(f, "model refused: {s}"),
            GatewayError::Exhausted(s) => write!(f, "all providers failed: {s}"),
        }
    }
}

pub struct ModelGateway {
    providers: Vec<Arc<dyn ModelProvider>>,
    prices: Prices,
    limits: Mutex<HashMap<String, Arc<Semaphore>>>,
    per_model_concurrency: usize,
    max_retries: u32,
    base_backoff: Duration,
}

impl ModelGateway {
    pub fn new(providers: Vec<Arc<dyn ModelProvider>>, prices: Prices) -> Self {
        assert!(
            !providers.is_empty(),
            "the model gateway needs at least one provider"
        );
        ModelGateway {
            providers,
            prices,
            limits: Mutex::new(HashMap::new()),
            per_model_concurrency: 64,
            max_retries: 3,
            base_backoff: Duration::from_millis(500),
        }
    }

    pub fn with_concurrency(mut self, n: usize) -> Self {
        self.per_model_concurrency = n.max(1);
        self
    }

    pub fn with_retries(mut self, retries: u32, base_backoff: Duration) -> Self {
        self.max_retries = retries;
        self.base_backoff = base_backoff;
        self
    }

    pub fn prices(&self) -> &Prices {
        &self.prices
    }

    pub fn provider_names(&self) -> Vec<String> {
        self.providers
            .iter()
            .map(|p| p.name().to_string())
            .collect()
    }

    async fn limiter(&self, model: &str) -> Arc<Semaphore> {
        let mut map = self.limits.lock().await;
        map.entry(model.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(self.per_model_concurrency)))
            .clone()
    }

    /// Make one model call on behalf of a task. Refuses before calling if the
    /// task, an ancestor task or the project is out of budget.
    pub async fn complete(
        &self,
        store: &Store,
        task_id: Uuid,
        req: &ModelRequest,
    ) -> Result<Completion, GatewayError> {
        match store.budget_block(task_id).await {
            Ok(Some(reason)) => return Err(GatewayError::Budget(reason)),
            Ok(None) => {}
            Err(e) => return Err(GatewayError::Exhausted(format!("budget check failed: {e}"))),
        }
        let sem = self.limiter(&req.model).await;
        let _permit = sem
            .acquire()
            .await
            .map_err(|e| GatewayError::Exhausted(e.to_string()))?;

        let mut last_err = String::from("no provider attempted");
        for provider in &self.providers {
            for attempt in 0..=self.max_retries {
                match provider.complete(req).await {
                    Ok(resp) => {
                        let cost = self.prices.cost_micros(&req.model, &resp.usage);
                        if resp.stop_reason() == "refusal" {
                            return Err(GatewayError::Refused(resp.text()));
                        }
                        return Ok(Completion {
                            response: resp,
                            cost_micros: cost,
                            provider: provider.name().to_string(),
                        });
                    }
                    Err(e) => {
                        last_err = format!("{}: {e}", provider.name());
                        if !e.retryable() {
                            return Err(GatewayError::Exhausted(last_err));
                        }
                        if attempt == self.max_retries {
                            tracing::warn!(provider = provider.name(), error = %e, "provider failed, trying next");
                            break;
                        }
                        let wait = match &e {
                            ModelError::RateLimited {
                                retry_after: Some(d),
                            } => *d,
                            _ => self.base_backoff * 2u32.pow(attempt),
                        };
                        tokio::time::sleep(wait).await;
                    }
                }
            }
        }
        Err(GatewayError::Exhausted(last_err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cost_is_micro_dollars() {
        let p = Prices::defaults();
        let u = Usage {
            input_tokens: 1_000_000,
            output_tokens: 0,
            ..Default::default()
        };
        assert_eq!(p.cost_micros("claude-sonnet-5-5", &u), 2_000_000);
        let u = Usage {
            cache_read_input_tokens: 1_000_000,
            ..Default::default()
        };
        assert_eq!(p.cost_micros("claude-opus-5-5", &u), 200_000);
        // Unknown models use the conservative fallback price.
        let u = Usage {
            output_tokens: 1000,
            ..Default::default()
        };
        assert_eq!(p.cost_micros("some-new-model", &u), 20_000);
        let p = Prices::defaults()
            .with_overrides_json(r#"{"m1": {"input": 1.0, "output": 2.0}, "fallback": {"input": 9.0, "output": 9.0}}"#)
            .unwrap();
        assert!(p.knows("m1"));
        assert_eq!(
            p.cost_micros(
                "m1",
                &Usage {
                    cache_read_input_tokens: 1_000_000,
                    ..Default::default()
                }
            ),
            100_000
        );
        assert_eq!(
            p.cost_micros(
                "other",
                &Usage {
                    output_tokens: 1_000_000,
                    ..Default::default()
                }
            ),
            9_000_000
        );
    }
}
