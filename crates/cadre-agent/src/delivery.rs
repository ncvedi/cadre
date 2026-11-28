//! Outbox delivery adapters.
//!
//! Approved external messages and system alerts land in the `outbox` table.
//! This adapter posts them to webhooks (Slack-compatible `{"text": ...}`
//! bodies work for Slack, Teams and most chat tools) and records the result.
//!
//! `CADRE_OUTBOX_WEBHOOKS` is a JSON object (or a path to a JSON file) mapping
//! a destination to a webhook URL; `"*"` is the fallback:
//! `{"alerts": "https://hooks.slack.com/services/...", "*": "https://internal/hook"}`.
//! Destinations with no mapping stay in the outbox for another adapter.
//!
//! Nothing above `CADRE_OUTBOX_MAX_LABEL` (default `confidential`) is ever
//! posted: restricted material does not leave through a chat webhook.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Result;
use cadre_core::Classification;
use cadre_store::Store;
use serde_json::json;

pub const MAX_ATTEMPTS: i32 = 6;

#[derive(Clone)]
pub struct Delivery {
    routes: HashMap<String, String>,
    max_label: Classification,
    http: reqwest::Client,
}

impl Delivery {
    pub fn new(routes: HashMap<String, String>, max_label: Classification) -> Self {
        Delivery {
            routes,
            max_label,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("http client"),
        }
    }

    pub fn from_env() -> Option<Self> {
        let raw = std::env::var("CADRE_OUTBOX_WEBHOOKS").ok()?;
        let text = if raw.trim_start().starts_with('{') {
            raw
        } else {
            std::fs::read_to_string(raw.trim()).ok()?
        };
        let routes: HashMap<String, String> = match serde_json::from_str(&text) {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(error = %e, "CADRE_OUTBOX_WEBHOOKS is not a JSON object of destination -> URL");
                return None;
            }
        };
        let max_label = std::env::var("CADRE_OUTBOX_MAX_LABEL")
            .ok()
            .and_then(|s| Classification::parse(&s))
            .unwrap_or(Classification::Confidential);
        Some(Self::new(routes, max_label))
    }

    /// The webhook for a destination. Orders (`oms`) only ever go to an
    /// explicit route, never to the `*` fallback.
    fn route(&self, destination: &str) -> Option<&String> {
        match self.routes.get(destination) {
            Some(u) => Some(u),
            None if destination == "oms" => None,
            None => self.routes.get("*"),
        }
    }

    /// Deliver what is due. Returns (delivered, failed).
    pub async fn run_once(&self, store: &Store) -> Result<(usize, usize)> {
        let mut ok = 0;
        let mut failed = 0;
        for d in store.pending_deliveries(MAX_ATTEMPTS, 50).await? {
            let Some(url) = self.route(&d.destination) else {
                continue;
            };
            if d.classification > self.max_label {
                // Held: too sensitive for this channel. Leave it for a person.
                continue;
            }
            let body = json!({
                "text": d.body,
                "destination": d.destination,
                "project_id": d.project_id,
                "outbox_id": d.id,
            });
            match self.http.post(url).json(&body).send().await {
                Ok(r) if r.status().is_success() => {
                    store.mark_delivery(d.id, None).await?;
                    ok += 1;
                }
                Ok(r) => {
                    store
                        .mark_delivery(d.id, Some(&format!("HTTP {}", r.status())))
                        .await?;
                    failed += 1;
                }
                Err(e) => {
                    store.mark_delivery(d.id, Some(&e.to_string())).await?;
                    failed += 1;
                }
            }
        }
        Ok((ok, failed))
    }
}
