//! Outbox delivery adapters.
//!
//! Approved external messages, system alerts, morning briefs, approval
//! requests and approved orders land in the `outbox` table. Adapters deliver
//! them and record the result (with exponential backoff on failure).
//!
//! `CADRE_OUTBOX_WEBHOOKS` (JSON, or a path to a JSON file) maps a destination
//! to a route; `"*"` is the fallback (never used for `oms`). A route is either
//! a webhook URL string (Slack-compatible `{"text": ...}` body) or an object:
//!
//! ```json
//! {"alerts":    "https://hooks.slack.com/services/...",
//!  "approvals": {"type": "slack", "token_env": "SLACK_BOT_TOKEN", "channel": "C0123"},
//!  "brief":     {"type": "smtp", "host": "smtp.firm.com", "port": 587, "tls": "starttls",
//!                "user": "cadre", "password_env": "CADRE_SMTP_PASSWORD",
//!                "from": "cadre@firm.com", "to": ["pm@firm.com"]},
//!  "tickets":   {"type": "linear", "api_key_env": "LINEAR_API_KEY", "team_id": "TEAM"},
//!  "jira":      {"type": "jira", "base": "https://firm.atlassian.net", "project": "RES",
//!                "user": "bot@firm.com", "token_env": "JIRA_TOKEN"},
//!  "oms":       {"type": "fix", "dir": "/var/cadre/oms", "sender": "CADRE", "target": "OMS"}}
//! ```
//!
//! Approval requests go to the `approvals` destination as Slack Block Kit
//! cards with Approve / Reject buttons; the Control Room's
//! `/slack/interactions` endpoint verifies Slack's signature and records the
//! decision as the mapped operator.
//!
//! Nothing above `CADRE_OUTBOX_MAX_LABEL` (default `confidential`) is ever
//! delivered through these channels.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use cadre_core::Classification;
use cadre_store::{PendingDelivery, Store};
use serde::Deserialize;
use serde_json::{json, Value};

pub const MAX_ATTEMPTS: i32 = 6;

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Route {
    Webhook {
        url: String,
    },
    Slack {
        /// Incoming-webhook URL, or use token + channel (chat.postMessage, needed for buttons).
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        token_env: Option<String>,
        #[serde(default)]
        channel: Option<String>,
        #[serde(default = "slack_api")]
        api: String,
    },
    Smtp {
        host: String,
        #[serde(default = "smtp_port")]
        port: u16,
        /// starttls | tls | none
        #[serde(default = "starttls")]
        tls: String,
        #[serde(default)]
        user: Option<String>,
        #[serde(default)]
        password_env: Option<String>,
        from: String,
        to: Vec<String>,
        #[serde(default = "prefix")]
        subject_prefix: String,
    },
    Linear {
        api_key_env: String,
        team_id: String,
        #[serde(default = "linear_api")]
        api: String,
    },
    Jira {
        base: String,
        project: String,
        #[serde(default = "task")]
        issue_type: String,
        user: String,
        token_env: String,
    },
    Fix {
        dir: String,
        #[serde(default = "sender")]
        sender: String,
        #[serde(default = "target")]
        target: String,
    },
}

fn slack_api() -> String {
    "https://slack.com/api".into()
}
fn smtp_port() -> u16 {
    587
}
fn starttls() -> String {
    "starttls".into()
}
fn prefix() -> String {
    "[cadre]".into()
}
fn linear_api() -> String {
    "https://api.linear.app/graphql".into()
}
fn task() -> String {
    "Task".into()
}
fn sender() -> String {
    "CADRE".into()
}
fn target() -> String {
    "OMS".into()
}

#[derive(Clone)]
pub struct Delivery {
    routes: HashMap<String, Route>,
    max_label: Classification,
    http: reqwest::Client,
}

fn env(name: &Option<String>) -> Result<String> {
    let n = name
        .as_ref()
        .ok_or_else(|| anyhow!("route needs a *_env secret name"))?;
    std::env::var(n).map_err(|_| anyhow!("environment variable {n} is not set"))
}

impl Delivery {
    pub fn new(routes: HashMap<String, Route>, max_label: Classification) -> Self {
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

    /// Parse a routes object: string values are webhook URLs.
    pub fn parse_routes(v: &Value) -> Result<HashMap<String, Route>> {
        let o = v
            .as_object()
            .ok_or_else(|| anyhow!("routes must be a JSON object"))?;
        let mut out = HashMap::new();
        for (k, r) in o {
            let route = match r {
                Value::String(u) => Route::Webhook { url: u.clone() },
                other => {
                    serde_json::from_value(other.clone()).map_err(|e| anyhow!("route {k}: {e}"))?
                }
            };
            out.insert(k.clone(), route);
        }
        Ok(out)
    }

    pub fn from_env() -> Option<Self> {
        let raw = std::env::var("CADRE_OUTBOX_WEBHOOKS").ok()?;
        let text = if raw.trim_start().starts_with('{') {
            raw
        } else {
            std::fs::read_to_string(raw.trim()).ok()?
        };
        let routes = match serde_json::from_str::<Value>(&text)
            .map_err(anyhow::Error::from)
            .and_then(|v| Self::parse_routes(&v))
        {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(error = %e, "CADRE_OUTBOX_WEBHOOKS is not a valid routes object");
                return None;
            }
        };
        let max_label = std::env::var("CADRE_OUTBOX_MAX_LABEL")
            .ok()
            .and_then(|s| Classification::parse(&s))
            .unwrap_or(Classification::Confidential);
        Some(Self::new(routes, max_label))
    }

    /// The route for a destination. Orders (`oms`) only ever go to an explicit route.
    fn route(&self, destination: &str) -> Option<&Route> {
        match self.routes.get(destination) {
            Some(r) => Some(r),
            None if destination == "oms" => None,
            None => self.routes.get("*"),
        }
    }

    pub fn has_route(&self, destination: &str) -> bool {
        self.route(destination).is_some()
    }

    /// Announce new approval requests to the `approvals` destination (once each).
    pub async fn announce_approvals(&self, store: &Store) -> Result<usize> {
        if !self.routes.contains_key("approvals") {
            return Ok(0);
        }
        let mut n = 0;
        for a in store.unannounced_approvals().await? {
            let card = approval_card(&a);
            let id = store
                .add_outbox(
                    a.project_id,
                    Some(a.task_id),
                    "approvals",
                    &card.to_string(),
                )
                .await?;
            store.mark_announced(a.id, Some(id)).await?;
            n += 1;
        }
        Ok(n)
    }

    /// Deliver what is due. Returns (delivered, failed).
    pub async fn run_once(&self, store: &Store) -> Result<(usize, usize)> {
        let _ = self.announce_approvals(store).await;
        let mut ok = 0;
        let mut failed = 0;
        for d in store.pending_deliveries(MAX_ATTEMPTS, 50).await? {
            let Some(route) = self.route(&d.destination).cloned() else {
                continue;
            };
            if d.classification > self.max_label {
                continue; // Held: too sensitive for this channel. Left for a person.
            }
            match self.send(&route, &d).await {
                Ok(()) => {
                    store.mark_delivery(d.id, None).await?;
                    ok += 1;
                }
                Err(e) => {
                    store.mark_delivery(d.id, Some(&e.to_string())).await?;
                    failed += 1;
                }
            }
        }
        Ok((ok, failed))
    }

    async fn post_json(&self, req: reqwest::RequestBuilder, body: &Value) -> Result<Value> {
        let r = req.json(body).send().await?;
        let status = r.status();
        let text = r.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!(
                "HTTP {status}: {}",
                text.chars().take(300).collect::<String>()
            );
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn send(&self, route: &Route, d: &PendingDelivery) -> Result<()> {
        let structured: Option<Value> = serde_json::from_str(&d.body)
            .ok()
            .filter(|v: &Value| v.is_object());
        let (subject, text) = summarize(d, structured.as_ref());
        match route {
            Route::Webhook { url } => {
                self.post_json(self.http.post(url), &json!({"text": text, "destination": d.destination, "project_id": d.project_id, "outbox_id": d.id})).await?;
            }
            Route::Slack {
                url,
                token_env,
                channel,
                api,
            } => {
                let blocks = structured.as_ref().and_then(|v| v.get("blocks")).cloned();
                match (url, token_env) {
                    (_, Some(_)) => {
                        let token = env(token_env)?;
                        let mut body = json!({"channel": channel.clone().ok_or_else(|| anyhow!("slack route needs a channel"))?, "text": text});
                        if let Some(b) = blocks {
                            body["blocks"] = b;
                        }
                        let v = self
                            .post_json(
                                self.http
                                    .post(format!("{api}/chat.postMessage"))
                                    .bearer_auth(token),
                                &body,
                            )
                            .await?;
                        if v.get("ok") == Some(&json!(false)) {
                            bail!("slack: {}", v["error"].as_str().unwrap_or("error"));
                        }
                    }
                    (Some(u), None) => {
                        let mut body = json!({"text": text});
                        if let Some(b) = blocks {
                            body["blocks"] = b;
                        }
                        self.post_json(self.http.post(u), &body).await?;
                    }
                    _ => bail!("slack route needs url or token_env + channel"),
                }
            }
            Route::Smtp {
                host,
                port,
                tls,
                user,
                password_env,
                from,
                to,
                subject_prefix,
            } => {
                use lettre::message::{header::ContentType, Mailbox, Message};
                use lettre::transport::smtp::authentication::Credentials;
                use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
                let mut m = Message::builder()
                    .from(from.parse::<Mailbox>().map_err(|e| anyhow!("from: {e}"))?)
                    .subject(format!("{subject_prefix} {subject}"));
                for t in to {
                    m = m.to(t.parse::<Mailbox>().map_err(|e| anyhow!("to {t}: {e}"))?);
                }
                let email = m.header(ContentType::TEXT_PLAIN).body(text.clone())?;
                let mut b = match tls.as_str() {
                    "none" => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host),
                    "tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(host)?,
                    _ => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)?,
                }
                .port(*port)
                .timeout(Some(Duration::from_secs(20)));
                if let Some(u) = user {
                    b = b.credentials(Credentials::new(u.clone(), env(password_env)?));
                }
                b.build().send(email).await?;
            }
            Route::Linear {
                api_key_env,
                team_id,
                api,
            } => {
                let key = env(&Some(api_key_env.clone()))?;
                let q = "mutation($input: IssueCreateInput!) { issueCreate(input: $input) { success issue { id identifier url } } }";
                let v = self
                    .post_json(self.http.post(api).header("Authorization", key), &json!({"query": q, "variables": {"input": {"teamId": team_id, "title": subject, "description": text}}}))
                    .await?;
                if v["data"]["issueCreate"]["success"] != json!(true) {
                    bail!("linear: {}", v["errors"]);
                }
            }
            Route::Jira {
                base,
                project,
                issue_type,
                user,
                token_env,
            } => {
                let token = env(&Some(token_env.clone()))?;
                self.post_json(
                    self.http.post(format!("{}/rest/api/2/issue", base.trim_end_matches('/'))).basic_auth(user, Some(token)),
                    &json!({"fields": {"project": {"key": project}, "summary": subject, "description": text, "issuetype": {"name": issue_type}}}),
                )
                .await?;
            }
            Route::Fix {
                dir,
                sender,
                target,
            } => {
                let order = structured
                    .as_ref()
                    .ok_or_else(|| anyhow!("an order must be JSON"))?;
                let msg = fix_new_order(order, sender, target, d.id)?;
                tokio::fs::create_dir_all(dir).await?;
                let path = std::path::Path::new(dir).join(format!("order-{:08}.fix", d.id));
                let tmp = path.with_extension("tmp");
                tokio::fs::write(&tmp, msg.as_bytes()).await?;
                tokio::fs::rename(&tmp, &path).await?; // atomic hand-off to the OMS watcher
            }
        }
        Ok(())
    }
}

/// A subject line and plain-text body for any outbox entry.
fn summarize(d: &PendingDelivery, v: Option<&Value>) -> (String, String) {
    match v {
        Some(v) if v.get("kind") == Some(&json!("approval")) => (
            format!("Approval needed: {}", v["tool"].as_str().unwrap_or("")),
            v["text"].as_str().unwrap_or("").to_string(),
        ),
        Some(v) if v.get("trade").is_some() => {
            let t = &v["trade"];
            (
                format!(
                    "Order: {} {} {}",
                    t["side"].as_str().unwrap_or(""),
                    t["quantity"],
                    t["instrument"].as_str().unwrap_or("")
                ),
                serde_json::to_string_pretty(v).unwrap_or_default(),
            )
        }
        Some(v) => (
            v["subject"]
                .as_str()
                .or(v["title"].as_str())
                .unwrap_or(&d.destination)
                .to_string(),
            v["text"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| d.body.clone()),
        ),
        None => (
            d.body
                .lines()
                .next()
                .unwrap_or(&d.destination)
                .chars()
                .take(120)
                .collect(),
            d.body.clone(),
        ),
    }
}

/// Slack Block Kit card for an approval request, with Approve and Reject buttons.
pub fn approval_card(a: &cadre_store::Approval) -> Value {
    let args = serde_json::to_string_pretty(&a.args).unwrap_or_default();
    let args: String = args.chars().take(2500).collect();
    let text = format!(
        "Approval needed for {} ({}). Task {}.",
        a.tool, a.reason, a.task_id
    );
    json!({
        "kind": "approval",
        "approval_id": a.id,
        "tool": a.tool,
        "text": text,
        "blocks": [
            {"type": "header", "text": {"type": "plain_text", "text": format!("Approval needed: {}", a.tool)}},
            {"type": "section", "text": {"type": "mrkdwn", "text": format!("*Reason:* {}\n*Task:* `{}`\n*Expires:* {}", a.reason, a.task_id, a.expires_at.format("%Y-%m-%d %H:%M UTC"))}},
            {"type": "section", "text": {"type": "mrkdwn", "text": format!("```{args}```")}},
            {"type": "actions", "block_id": format!("approval:{}", a.id), "elements": [
                {"type": "button", "action_id": "cadre_approve", "style": "primary", "text": {"type": "plain_text", "text": "Approve"}, "value": a.id.to_string()},
                {"type": "button", "action_id": "cadre_reject", "style": "danger", "text": {"type": "plain_text", "text": "Reject"}, "value": a.id.to_string()}
            ]}
        ]
    })
}

/// FIX 4.4 NewOrderSingle (35=D) from an approved order, with BodyLength and
/// CheckSum. Market order unless a limit price is given.
pub fn fix_new_order(order: &Value, sender: &str, target: &str, seq: i64) -> Result<String> {
    let t = order.get("trade").unwrap_or(order);
    let inst = t["instrument"]
        .as_str()
        .ok_or_else(|| anyhow!("order has no instrument"))?;
    let qty = t["quantity"]
        .as_f64()
        .ok_or_else(|| anyhow!("order has no quantity"))?;
    let side = match t["side"].as_str().unwrap_or("buy") {
        "buy" | "cover" => "1",
        "sell" => "2",
        "short" => "5",
        s => bail!("unknown side {s}"),
    };
    let now = chrono::Utc::now().format("%Y%m%d-%H:%M:%S%.3f").to_string();
    let limit = t["limit_price"]
        .as_f64()
        .or_else(|| t["price"].as_f64().filter(|_| t["order_type"] == "limit"));
    let mut fields: Vec<(u32, String)> = vec![
        (35, "D".into()),
        (49, sender.into()),
        (56, target.into()),
        (34, seq.to_string()),
        (52, now.clone()),
        (11, format!("CADRE-{seq}")),
        (1, t["book"].as_str().unwrap_or("main").to_string()),
        (21, "1".into()),
        (55, inst.to_uppercase()),
        (54, side.into()),
        (60, now),
        (38, format!("{}", qty.abs())),
    ];
    match limit {
        Some(px) => {
            fields.push((40, "2".into()));
            fields.push((44, format!("{px}")));
        }
        None => fields.push((40, "1".into())),
    }
    fields.push((59, "0".into()));
    let soh = '\u{1}';
    let body: String = fields
        .iter()
        .map(|(k, v)| format!("{k}={v}{soh}"))
        .collect();
    let head = format!("8=FIX.4.4{soh}9={}{soh}", body.len());
    let sum: u32 = head
        .bytes()
        .chain(body.bytes())
        .map(|b| b as u32)
        .sum::<u32>()
        % 256;
    Ok(format!("{head}{body}10={sum:03}{soh}"))
}

/// Verify a Slack request signature (v0, HMAC-SHA256 over "v0:{ts}:{body}").
pub fn verify_slack_signature(
    secret: &str,
    timestamp: &str,
    body: &[u8],
    signature: &str,
    now: i64,
) -> bool {
    use hmac::{Hmac, Mac};
    let Ok(ts) = timestamp.parse::<i64>() else {
        return false;
    };
    if (now - ts).abs() > 300 {
        return false;
    }
    let Ok(mut mac) = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(format!("v0:{timestamp}:").as_bytes());
    mac.update(body);
    let expected = format!("v0={}", hex(&mac.finalize().into_bytes()));
    expected.len() == signature.len()
        && expected
            .bytes()
            .zip(signature.bytes())
            .fold(0u8, |a, (x, y)| a | (x ^ y))
            == 0
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fix_message_has_valid_length_and_checksum() {
        let m = fix_new_order(&json!({"trade": {"instrument": "nvda", "side": "short", "quantity": 100.0, "price": 150.0}}), "CADRE", "OMS", 7).unwrap();
        let parts: Vec<&str> = m.split('\u{1}').filter(|s| !s.is_empty()).collect();
        assert_eq!(parts[0], "8=FIX.4.4");
        assert!(
            parts.contains(&"35=D")
                && parts.contains(&"55=NVDA")
                && parts.contains(&"54=5")
                && parts.contains(&"40=1")
        );
        let body_start = m.find("35=").unwrap();
        let cs_start = m.find("10=").unwrap();
        let len: usize = parts[1][2..].parse().unwrap();
        assert_eq!(len, cs_start - body_start);
        let sum: u32 = m[..cs_start].bytes().map(|b| b as u32).sum::<u32>() % 256;
        assert_eq!(&m[cs_start + 3..cs_start + 6], format!("{sum:03}"));
    }

    #[test]
    fn slack_signature() {
        // Slack's documented example.
        let body = b"token=xyzz0WbapA4vBCDEFasx0q6G&team_id=T1DC2JH3J&team_domain=testteamnow&channel_id=G8PSS9T3V&channel_name=foobar&user_id=U2CERLKJA&user_name=roadrunner&command=%2Fwebhook-collect&text=&response_url=https%3A%2F%2Fhooks.slack.com%2Fcommands%2FT1DC2JH3J%2F397700885554%2F96rGlfmibIGlgcZRskXaIFfN&trigger_id=398738663015.47445629121.803a0bc887a14d10d2c447fce8b6703c";
        assert!(verify_slack_signature(
            "8f742231b10e8888abcd99yyyzzz85a5",
            "1531420618",
            body,
            "v0=a2114d57b48eac39b9ad189dd8316235a7b4a8d21a10bd27519666489c69b503",
            1531420618
        ));
        assert!(!verify_slack_signature(
            "8f742231b10e8888abcd99yyyzzz85a5",
            "1531420618",
            body,
            "v0=a2114d57b48eac39b9ad189dd8316235a7b4a8d21a10bd27519666489c69b504",
            1531420618
        ));
        assert!(
            !verify_slack_signature(
                "8f742231b10e8888abcd99yyyzzz85a5",
                "1531420618",
                body,
                "v0=a2114d57b48eac39b9ad189dd8316235a7b4a8d21a10bd27519666489c69b503",
                1531429999
            ),
            "stale timestamp"
        );
    }

    #[test]
    fn routes_parse_strings_and_objects() {
        let r = Delivery::parse_routes(&json!({"alerts": "https://x", "oms": {"type": "fix", "dir": "/tmp/o"}, "brief": {"type": "smtp", "host": "h", "from": "a@b.c", "to": ["d@e.f"]}})).unwrap();
        assert!(matches!(r["alerts"], Route::Webhook { .. }));
        assert!(matches!(r["oms"], Route::Fix { .. }));
        assert!(matches!(r["brief"], Route::Smtp { port: 587, .. }));
    }
}
