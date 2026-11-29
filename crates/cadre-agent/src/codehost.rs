//! Code hosts for the merge queue: GitHub and GitLab pull/merge requests.
//!
//! The merge queue pushes a reviewed branch, opens a PR whose description
//! carries the task's verified evidence, then watches it: CI check results,
//! review decisions and review comments. Requested changes send the task back
//! to a worker with the comments as review notes; failing checks send it back
//! with the failures; an approved PR with green checks is merged by the queue
//! when the project allows auto-merge, otherwise by a person on the host.
//!
//! Credentials: `GITHUB_TOKEN` (API base `CADRE_GITHUB_API`, default
//! https://api.github.com) and `GITLAB_TOKEN` (`CADRE_GITLAB_API`, default
//! https://gitlab.com/api/v4).

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq)]
pub enum Checks {
    Pending,
    Success,
    Failure(String),
}

#[derive(Debug, Clone)]
pub struct Review {
    pub id: i64,
    pub changes_requested: bool,
    pub approved: bool,
    pub author: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct PrStatus {
    /// open | merged | closed
    pub state: String,
    pub head_sha: String,
    pub checks: Checks,
    pub reviews: Vec<Review>,
}

#[async_trait]
pub trait CodeHost: Send + Sync {
    fn name(&self) -> &str;
    async fn open(
        &self,
        repo: &str,
        branch: &str,
        base: &str,
        title: &str,
        body: &str,
    ) -> Result<(i64, String, String)>;
    async fn status(&self, repo: &str, number: i64) -> Result<PrStatus>;
    async fn merge(&self, repo: &str, number: i64) -> Result<()>;
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("cadre-merge-queue")
        .build()
        .expect("http client")
}

async fn json_ok(r: reqwest::Response) -> Result<Value> {
    let st = r.status();
    let text = r.text().await.unwrap_or_default();
    if !st.is_success() {
        bail!("HTTP {st}: {}", text.chars().take(400).collect::<String>());
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

pub struct GitHub {
    pub api: String,
    pub token: String,
    http: reqwest::Client,
}

impl GitHub {
    pub fn new(api: String, token: String) -> Self {
        GitHub {
            api: api.trim_end_matches('/').to_string(),
            token,
            http: http(),
        }
    }
    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.http
            .get(format!("{}{path}", self.api))
            .bearer_auth(&self.token)
            .header("Accept", "application/vnd.github+json")
    }
}

#[async_trait]
impl CodeHost for GitHub {
    fn name(&self) -> &str {
        "github"
    }

    async fn open(
        &self,
        repo: &str,
        branch: &str,
        base: &str,
        title: &str,
        body: &str,
    ) -> Result<(i64, String, String)> {
        let v = json_ok(
            self.http
                .post(format!("{}/repos/{repo}/pulls", self.api))
                .bearer_auth(&self.token)
                .header("Accept", "application/vnd.github+json")
                .json(&json!({"title": title, "head": branch, "base": base, "body": body}))
                .send()
                .await?,
        )
        .await?;
        Ok((
            v["number"]
                .as_i64()
                .ok_or_else(|| anyhow!("no PR number"))?,
            v["html_url"].as_str().unwrap_or("").to_string(),
            v["head"]["sha"].as_str().unwrap_or("").to_string(),
        ))
    }

    async fn status(&self, repo: &str, number: i64) -> Result<PrStatus> {
        let pr = json_ok(
            self.get(&format!("/repos/{repo}/pulls/{number}"))
                .send()
                .await?,
        )
        .await?;
        let sha = pr["head"]["sha"].as_str().unwrap_or("").to_string();
        let state = if pr["merged"] == json!(true) {
            "merged"
        } else {
            pr["state"].as_str().unwrap_or("open")
        }
        .to_string();
        let runs = json_ok(
            self.get(&format!("/repos/{repo}/commits/{sha}/check-runs"))
                .send()
                .await?,
        )
        .await?;
        let runs = runs["check_runs"].as_array().cloned().unwrap_or_default();
        let checks = if runs.is_empty() {
            Checks::Pending
        } else if let Some(f) = runs.iter().find(|r| {
            r["status"] == "completed"
                && !["success", "neutral", "skipped"]
                    .contains(&r["conclusion"].as_str().unwrap_or(""))
        }) {
            Checks::Failure(format!(
                "{} {}: {}",
                f["name"].as_str().unwrap_or("check"),
                f["conclusion"].as_str().unwrap_or(""),
                f["output"]["summary"].as_str().unwrap_or("")
            ))
        } else if runs.iter().all(|r| r["status"] == "completed") {
            Checks::Success
        } else {
            Checks::Pending
        };
        let reviews = json_ok(
            self.get(&format!("/repos/{repo}/pulls/{number}/reviews"))
                .send()
                .await?,
        )
        .await?;
        let comments = json_ok(
            self.get(&format!("/repos/{repo}/pulls/{number}/comments"))
                .send()
                .await?,
        )
        .await
        .unwrap_or(Value::Null);
        let line_comments: Vec<(i64, String)> = comments
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                (
                    c["pull_request_review_id"].as_i64().unwrap_or(0),
                    format!(
                        "{}:{} {}",
                        c["path"].as_str().unwrap_or(""),
                        c["line"].as_i64().unwrap_or(0),
                        c["body"].as_str().unwrap_or("")
                    ),
                )
            })
            .collect();
        let reviews = reviews
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                let id = r["id"].as_i64().unwrap_or(0);
                let mut body = r["body"].as_str().unwrap_or("").to_string();
                for (rid, c) in &line_comments {
                    if *rid == id {
                        body.push_str(&format!("\n- {c}"));
                    }
                }
                Review {
                    id,
                    changes_requested: r["state"] == "CHANGES_REQUESTED",
                    approved: r["state"] == "APPROVED",
                    author: r["user"]["login"].as_str().unwrap_or("").to_string(),
                    body,
                }
            })
            .collect();
        Ok(PrStatus {
            state,
            head_sha: sha,
            checks,
            reviews,
        })
    }

    async fn merge(&self, repo: &str, number: i64) -> Result<()> {
        json_ok(
            self.http
                .put(format!("{}/repos/{repo}/pulls/{number}/merge", self.api))
                .bearer_auth(&self.token)
                .header("Accept", "application/vnd.github+json")
                .json(&json!({"merge_method": "squash"}))
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }
}

pub struct GitLab {
    pub api: String,
    pub token: String,
    http: reqwest::Client,
}

impl GitLab {
    pub fn new(api: String, token: String) -> Self {
        GitLab {
            api: api.trim_end_matches('/').to_string(),
            token,
            http: http(),
        }
    }
    fn project(repo: &str) -> String {
        url_encode(repo)
    }
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

#[async_trait]
impl CodeHost for GitLab {
    fn name(&self) -> &str {
        "gitlab"
    }

    async fn open(
        &self,
        repo: &str,
        branch: &str,
        base: &str,
        title: &str,
        body: &str,
    ) -> Result<(i64, String, String)> {
        let v = json_ok(
            self.http
                .post(format!("{}/projects/{}/merge_requests", self.api, Self::project(repo)))
                .header("PRIVATE-TOKEN", &self.token)
                .json(&json!({"source_branch": branch, "target_branch": base, "title": title, "description": body}))
                .send()
                .await?,
        )
        .await?;
        Ok((
            v["iid"].as_i64().ok_or_else(|| anyhow!("no MR iid"))?,
            v["web_url"].as_str().unwrap_or("").to_string(),
            v["sha"].as_str().unwrap_or("").to_string(),
        ))
    }

    async fn status(&self, repo: &str, number: i64) -> Result<PrStatus> {
        let p = Self::project(repo);
        let mr = json_ok(
            self.http
                .get(format!("{}/projects/{p}/merge_requests/{number}", self.api))
                .header("PRIVATE-TOKEN", &self.token)
                .send()
                .await?,
        )
        .await?;
        let state = match mr["state"].as_str().unwrap_or("opened") {
            "merged" => "merged",
            "closed" => "closed",
            _ => "open",
        }
        .to_string();
        let checks = match mr["head_pipeline"]["status"].as_str() {
            Some("success") => Checks::Success,
            Some("failed") | Some("canceled") => Checks::Failure(format!(
                "pipeline {}",
                mr["head_pipeline"]["web_url"].as_str().unwrap_or("")
            )),
            _ => Checks::Pending,
        };
        let notes = json_ok(
            self.http
                .get(format!(
                    "{}/projects/{p}/merge_requests/{number}/notes?sort=asc",
                    self.api
                ))
                .header("PRIVATE-TOKEN", &self.token)
                .send()
                .await?,
        )
        .await?;
        let approvals = json_ok(
            self.http
                .get(format!(
                    "{}/projects/{p}/merge_requests/{number}/approvals",
                    self.api
                ))
                .header("PRIVATE-TOKEN", &self.token)
                .send()
                .await?,
        )
        .await
        .unwrap_or(Value::Null);
        let mut reviews: Vec<Review> = notes
            .as_array()
            .into_iter()
            .flatten()
            .filter(|n| n["system"] != json!(true))
            .map(|n| Review {
                id: n["id"].as_i64().unwrap_or(0),
                // Open (resolvable, unresolved) discussion threads are change requests.
                changes_requested: n["resolvable"] == json!(true) && n["resolved"] != json!(true),
                approved: false,
                author: n["author"]["username"].as_str().unwrap_or("").to_string(),
                body: n["body"].as_str().unwrap_or("").to_string(),
            })
            .collect();
        if approvals["approved"] == json!(true) {
            reviews.push(Review {
                id: 0,
                changes_requested: false,
                approved: true,
                author: "gitlab".into(),
                body: String::new(),
            });
        }
        Ok(PrStatus {
            state,
            head_sha: mr["sha"].as_str().unwrap_or("").to_string(),
            checks,
            reviews,
        })
    }

    async fn merge(&self, repo: &str, number: i64) -> Result<()> {
        json_ok(
            self.http
                .put(format!(
                    "{}/projects/{}/merge_requests/{number}/merge",
                    self.api,
                    Self::project(repo)
                ))
                .header("PRIVATE-TOKEN", &self.token)
                .json(&json!({"squash": true}))
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }
}

pub fn host_for(provider: &str) -> Result<Box<dyn CodeHost>> {
    match provider {
        "github" => Ok(Box::new(GitHub::new(
            std::env::var("CADRE_GITHUB_API").unwrap_or_else(|_| "https://api.github.com".into()),
            std::env::var("GITHUB_TOKEN").map_err(|_| anyhow!("GITHUB_TOKEN is not set"))?,
        ))),
        "gitlab" => Ok(Box::new(GitLab::new(
            std::env::var("CADRE_GITLAB_API")
                .unwrap_or_else(|_| "https://gitlab.com/api/v4".into()),
            std::env::var("GITLAB_TOKEN").map_err(|_| anyhow!("GITLAB_TOKEN is not set"))?,
        ))),
        other => bail!("unknown code host {other} (github or gitlab)"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn encodes_gitlab_paths() {
        assert_eq!(super::url_encode("group/sub/app"), "group%2Fsub%2Fapp");
        assert_eq!(super::url_encode("42"), "42");
    }
}
