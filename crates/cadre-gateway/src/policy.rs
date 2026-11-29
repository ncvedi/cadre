//! External policy engine hook.
//!
//! Before any tool runs (after the gateway's built-in checks: role allow-list,
//! restricted list, taint, time fence), the call can be put to a policy
//! engine that Legal/Compliance owns and versions outside cadre:
//!
//! - **OPA**: `CADRE_POLICY=opa`, `CADRE_OPA_URL=http://opa:8181`,
//!   `CADRE_OPA_PATH=cadre/tools` → `POST {url}/v1/data/{path}` with
//!   `{"input": ...}`; the result is `true`/`false` or
//!   `{"allow": bool, "reason": "...", "version": "..."}`.
//! - **Cedar** (via a Cedar authorization agent): `CADRE_POLICY=cedar`,
//!   `CADRE_CEDAR_URL` → `POST {url}/v1/is_authorized` with principal, action,
//!   resource and context; `{"decision": "Allow"|"Deny", "diagnostics": {...}}`.
//! - **Local rules**: `CADRE_POLICY=rules`, `CADRE_POLICY_RULES=/path/rules.json`,
//!   an ordered list of deny/allow rules matched on tool, role, label, task
//!   kind, taint and argument values; first match wins, default allow.
//!
//! If the engine cannot be reached the call is refused (`CADRE_POLICY_FAIL=closed`,
//! the default) or allowed (`open`). Every decision is logged with the policy version.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use cadre_core::Classification;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub allow: bool,
    pub reason: String,
    pub version: String,
}

#[async_trait]
pub trait PolicyEngine: Send + Sync {
    fn name(&self) -> &str;
    async fn decide(&self, input: &Value) -> Result<Decision>;
}

pub struct Opa {
    url: String,
    path: String,
    http: reqwest::Client,
}

impl Opa {
    pub fn new(url: String, path: String) -> Self {
        Opa {
            url: url.trim_end_matches('/').to_string(),
            path: path.trim_matches('/').to_string(),
            http: client(),
        }
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
        .expect("http client")
}

#[async_trait]
impl PolicyEngine for Opa {
    fn name(&self) -> &str {
        "opa"
    }
    async fn decide(&self, input: &Value) -> Result<Decision> {
        let r = self
            .http
            .post(format!("{}/v1/data/{}", self.url, self.path))
            .json(&json!({"input": input}))
            .send()
            .await?;
        if !r.status().is_success() {
            bail!("OPA returned HTTP {}", r.status());
        }
        let v: Value = r.json().await?;
        let res = v.get("result").ok_or_else(|| {
            anyhow!(
                "OPA returned no result (is the policy loaded at {}?)",
                self.path
            )
        })?;
        Ok(match res {
            Value::Bool(b) => Decision {
                allow: *b,
                reason: if *b {
                    String::new()
                } else {
                    "denied by policy".into()
                },
                version: v["decision_id"].as_str().unwrap_or("").to_string(),
            },
            Value::Object(o) => Decision {
                allow: o.get("allow").and_then(Value::as_bool).unwrap_or(false),
                reason: o
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                version: o
                    .get("version")
                    .and_then(Value::as_str)
                    .or(v["decision_id"].as_str())
                    .unwrap_or("")
                    .to_string(),
            },
            other => bail!("OPA result must be a bool or object, got {other}"),
        })
    }
}

pub struct Cedar {
    url: String,
    http: reqwest::Client,
}

impl Cedar {
    pub fn new(url: String) -> Self {
        Cedar {
            url: url.trim_end_matches('/').to_string(),
            http: client(),
        }
    }
}

#[async_trait]
impl PolicyEngine for Cedar {
    fn name(&self) -> &str {
        "cedar"
    }
    async fn decide(&self, input: &Value) -> Result<Decision> {
        let body = json!({
            "principal": format!("Agent::\"{}\"", input["agent"]["role"].as_str().unwrap_or("")),
            "action": format!("Action::\"{}\"", input["tool"].as_str().unwrap_or("")),
            "resource": format!("Project::\"{}\"", input["project"]["id"].as_str().unwrap_or("")),
            "context": input,
        });
        let r = self
            .http
            .post(format!("{}/v1/is_authorized", self.url))
            .json(&body)
            .send()
            .await?;
        if !r.status().is_success() {
            bail!("Cedar agent returned HTTP {}", r.status());
        }
        let v: Value = r.json().await?;
        let allow = v["decision"]
            .as_str()
            .map(|d| d.eq_ignore_ascii_case("allow"))
            .ok_or_else(|| anyhow!("Cedar response has no decision"))?;
        let reasons: Vec<String> = v["diagnostics"]["reason"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(String::from))
            .collect();
        Ok(Decision {
            allow,
            reason: reasons.join(", "),
            version: v["policy_version"].as_str().unwrap_or("").to_string(),
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Rule {
    /// deny | allow
    pub effect: String,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub label_at_least: Option<Classification>,
    #[serde(default)]
    pub task_kinds: Vec<String>,
    #[serde(default)]
    pub tainted: Option<bool>,
    /// Argument paths (dot-separated) that must contain one of the values (case-insensitive substring).
    #[serde(default)]
    pub args_contain: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RuleSet {
    #[serde(default)]
    pub version: String,
    pub rules: Vec<Rule>,
}

pub struct LocalRules {
    set: RuleSet,
}

impl LocalRules {
    pub fn new(set: RuleSet) -> Self {
        LocalRules { set }
    }
    pub fn from_file(path: &str) -> Result<Self> {
        Ok(Self::new(serde_json::from_str(&std::fs::read_to_string(
            path,
        )?)?))
    }
}

fn glob(pat: &str, s: &str) -> bool {
    match pat.strip_suffix('*') {
        Some(p) => s.starts_with(p),
        None => pat == s,
    }
}

fn path<'a>(v: &'a Value, p: &str) -> Option<&'a Value> {
    p.split('.').try_fold(v, |acc, k| acc.get(k))
}

#[async_trait]
impl PolicyEngine for LocalRules {
    fn name(&self) -> &str {
        "rules"
    }
    async fn decide(&self, input: &Value) -> Result<Decision> {
        let tool = input["tool"].as_str().unwrap_or("");
        let role = input["agent"]["role"].as_str().unwrap_or("");
        let label = input["agent"]["label"]
            .as_str()
            .and_then(Classification::parse)
            .unwrap_or(Classification::Public);
        let kind = input["task"]["kind"].as_str().unwrap_or("");
        let tainted = input["agent"]["tainted"].as_bool().unwrap_or(false);
        for r in &self.set.rules {
            let m = (r.tools.is_empty() || r.tools.iter().any(|t| glob(t, tool)))
                && (r.roles.is_empty() || r.roles.iter().any(|x| x == role))
                && r.label_at_least.is_none_or(|l| label >= l)
                && (r.task_kinds.is_empty() || r.task_kinds.iter().any(|k| k == kind))
                && r.tainted.is_none_or(|t| t == tainted)
                && r.args_contain.iter().all(|(p, vals)| {
                    let hay = path(&input["args"], p)
                        .map(|v| v.to_string().to_lowercase())
                        .unwrap_or_default();
                    vals.iter().any(|v| hay.contains(&v.to_lowercase()))
                });
            if m {
                return Ok(Decision {
                    allow: r.effect == "allow",
                    reason: r.reason.clone(),
                    version: self.set.version.clone(),
                });
            }
        }
        Ok(Decision {
            allow: true,
            reason: String::new(),
            version: self.set.version.clone(),
        })
    }
}

/// The configured engine and its failure mode (true = fail closed).
pub fn from_env() -> Option<(std::sync::Arc<dyn PolicyEngine>, bool)> {
    let closed = std::env::var("CADRE_POLICY_FAIL")
        .map(|v| v != "open")
        .unwrap_or(true);
    let engine: std::sync::Arc<dyn PolicyEngine> = match std::env::var("CADRE_POLICY")
        .ok()?
        .as_str()
    {
        "opa" => std::sync::Arc::new(Opa::new(
            std::env::var("CADRE_OPA_URL").ok()?,
            std::env::var("CADRE_OPA_PATH").unwrap_or_else(|_| "cadre/tools".into()),
        )),
        "cedar" => std::sync::Arc::new(Cedar::new(std::env::var("CADRE_CEDAR_URL").ok()?)),
        "rules" => match LocalRules::from_file(&std::env::var("CADRE_POLICY_RULES").ok()?) {
            Ok(r) => std::sync::Arc::new(r),
            Err(e) => {
                tracing::error!(error = %e, "CADRE_POLICY_RULES could not be loaded; refusing all tool calls");
                return Some((
                    std::sync::Arc::new(LocalRules::new(RuleSet {
                        version: "invalid".into(),
                        rules: vec![Rule {
                            effect: "deny".into(),
                            tools: vec![],
                            roles: vec![],
                            label_at_least: None,
                            task_kinds: vec![],
                            tainted: None,
                            args_contain: Default::default(),
                            reason: "the policy file is invalid".into(),
                        }],
                    })),
                    true,
                ));
            }
        },
        _ => return None,
    };
    Some((engine, closed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_rules_first_match_wins() {
        let set: RuleSet = serde_json::from_value(json!({"version": "2026-11-01", "rules": [
            {"effect": "allow", "tools": ["post_external_message"], "roles": ["manager"]},
            {"effect": "deny", "tools": ["post_external_message"], "label_at_least": "confidential", "reason": "no confidential material outside the firm"},
            {"effect": "deny", "tools": ["mcp__warehouse__*"], "args_contain": {"sql": ["salary", "payroll"]}, "reason": "HR tables are off limits"}
        ]})).unwrap();
        let e = LocalRules::new(set);
        let inp = |tool: &str, role: &str, label: &str, args: Value| json!({"tool": tool, "agent": {"role": role, "label": label}, "task": {"kind": "analysis"}, "args": args});
        let d = e
            .decide(&inp(
                "post_external_message",
                "worker",
                "confidential",
                json!({}),
            ))
            .await
            .unwrap();
        assert!(!d.allow && d.reason.contains("confidential") && d.version == "2026-11-01");
        assert!(
            e.decide(&inp(
                "post_external_message",
                "worker",
                "internal",
                json!({})
            ))
            .await
            .unwrap()
            .allow
        );
        assert!(
            e.decide(&inp(
                "post_external_message",
                "manager",
                "restricted",
                json!({})
            ))
            .await
            .unwrap()
            .allow
        );
        assert!(
            !e.decide(&inp(
                "mcp__warehouse__query",
                "worker",
                "internal",
                json!({"sql": "select * from payroll"})
            ))
            .await
            .unwrap()
            .allow
        );
        assert!(
            e.decide(&inp(
                "mcp__warehouse__query",
                "worker",
                "internal",
                json!({"sql": "select * from revenue"})
            ))
            .await
            .unwrap()
            .allow
        );
    }
}
