//! Verification service and merge queue.
//!
//! Automated checks (the project's test command) run in a fresh sandbox before a
//! reviewer agent spends any tokens. Reviewed code then goes through the merge
//! queue: commit, rebase onto the base branch, run the tests again, and
//! fast-forward the base branch. Any failure sends the task back with the
//! output attached.

use std::path::Path;

use anyhow::{bail, Result};
use cadre_core::{Project, Task};
use cadre_gateway::sandbox::git;
use cadre_gateway::Workspaces;

use crate::Deps;

pub async fn run_checks(deps: &Deps, task: &Task) -> Result<()> {
    let project = deps.store.get_project(task.project_id).await?;
    let Some(cmd) = project.test_command.clone() else {
        deps.store
            .record_checks(task.id, true, "no test command configured")
            .await?;
        return Ok(());
    };
    let ws = deps.workspaces.prepare(&deps.store, &project, task).await?;
    let sb = deps.sandboxes.open(&ws).await?;
    let out = sb.exec(&cmd, deps.settings.check_timeout).await;
    let _ = sb.close().await;
    let out = out?;
    deps.store
        .record_checks(task.id, out.success(), &out.render(8000))
        .await?;
    Ok(())
}

async fn merge_one(
    deps: &Deps,
    project: &Project,
    task: &Task,
) -> Result<std::result::Result<String, String>> {
    merge_steps(deps, project, task, true).await
}

/// Commit, rebase onto the base branch and re-run the tests; then, when
/// `fast_forward` is set, fast-forward the base branch. With a code host the
/// queue stops before the fast-forward and opens a pull request instead.
async fn merge_steps(
    deps: &Deps,
    project: &Project,
    task: &Task,
    fast_forward: bool,
) -> Result<std::result::Result<String, String>> {
    let Some(repo) = project.repo_path.as_deref() else {
        return Ok(Ok("no repository: nothing to merge".into()));
    };
    let repo = Path::new(repo);
    let ws = deps.workspaces.path(task);
    if !ws.exists() {
        return Ok(Err("the task's workspace no longer exists".into()));
    }
    let branch = task
        .branch
        .clone()
        .unwrap_or_else(|| Workspaces::branch(task));
    let base = &project.base_branch;

    // 1. Commit whatever the worker left uncommitted.
    git(&ws, &["add", "-A"]).await?;
    let status = git(&ws, &["status", "--porcelain"]).await?;
    if !status.stdout.trim().is_empty() {
        let msg = format!("{}\n\ncadre task {}", task.title, task.id);
        let out = git(
            &ws,
            &[
                "-c",
                "user.name=cadre",
                "-c",
                "user.email=cadre@localhost",
                "commit",
                "-q",
                "-m",
                &msg,
            ],
        )
        .await?;
        if !out.success() {
            return Ok(Err(format!("commit failed:\n{}", out.render(4000))));
        }
    }

    // 2. Rebase onto the latest base branch.
    let out = git(
        &ws,
        &[
            "-c",
            "user.name=cadre",
            "-c",
            "user.email=cadre@localhost",
            "rebase",
            base,
        ],
    )
    .await?;
    if !out.success() {
        let _ = git(&ws, &["rebase", "--abort"]).await;
        return Ok(Err(format!(
            "merge conflict while rebasing onto {base}:\n{}",
            out.render(4000)
        )));
    }

    // 3. Run the tests on the rebased code.
    if let Some(cmd) = &project.test_command {
        let sb = deps.sandboxes.open(&ws).await?;
        let out = sb.exec(cmd, deps.settings.check_timeout).await;
        let _ = sb.close().await;
        let out = out?;
        if !out.success() {
            return Ok(Err(format!(
                "tests failed after rebasing onto {base}:\n{}",
                out.render(6000)
            )));
        }
    }

    if !fast_forward {
        let sha = git(&ws, &["rev-parse", "HEAD"]).await?;
        return Ok(Ok(sha.stdout.trim().to_string()));
    }

    // 4. Fast-forward the base branch.
    let head = git(repo, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
    let out = if head.stdout.trim() == base {
        let dirty = git(repo, &["status", "--porcelain", "--untracked-files=no"]).await?;
        if !dirty.stdout.trim().is_empty() {
            bail!(
                "the main checkout of {} has uncommitted changes; refusing to merge",
                repo.display()
            );
        }
        git(repo, &["merge", "--ff-only", "-q", &branch]).await?
    } else {
        let ancestor = git(repo, &["merge-base", "--is-ancestor", base, &branch]).await?;
        if !ancestor.success() {
            return Ok(Err(format!(
                "{base} moved and {branch} is not a fast-forward of it"
            )));
        }
        let old = git(repo, &["rev-parse", base]).await?;
        let new = git(repo, &["rev-parse", &branch]).await?;
        git(
            repo,
            &[
                "update-ref",
                &format!("refs/heads/{base}"),
                new.stdout.trim(),
                old.stdout.trim(),
            ],
        )
        .await?
    };
    if !out.success() {
        return Ok(Err(format!(
            "fast-forward of {base} failed:\n{}",
            out.render(4000)
        )));
    }
    let sha = git(repo, &["rev-parse", "--short", base]).await?;
    Ok(Ok(format!("merged into {base} at {}", sha.stdout.trim())))
}

pub enum PrOutcome {
    Waiting(String),
    Merged(String),
    Failed(String),
}

/// The PR description: the task, its reviewed summary and evidence.
fn pr_body(task: &Task) -> String {
    format!(
        "{}\n\n**Goal**\n{}\n\n**Acceptance**\n{}\n\n**Summary (independently reviewed)**\n{}\n\n**Evidence**\n```json\n{}\n```\n\n---\nOpened by the cadre merge queue for task `{}`. Automated checks passed before review; the reviewer approved it.",
        task.title,
        task.goal,
        if task.acceptance.is_empty() { "-" } else { &task.acceptance },
        task.progress_note,
        serde_json::to_string_pretty(&task.evidence).unwrap_or_default(),
        task.id
    )
}

/// One step of the pull-request merge path for a queued task.
pub async fn pr_step(
    deps: &Deps,
    project: &Project,
    task: &Task,
    host: &dyn crate::codehost::CodeHost,
) -> Result<PrOutcome> {
    use crate::codehost::Checks;
    let s = deps.store.pr_settings(project.id).await?;
    let repo = s
        .repo
        .clone()
        .ok_or_else(|| anyhow::anyhow!("pr_repo is not set for this project"))?;
    let remote = s.remote.clone().unwrap_or_else(|| "origin".into());
    let branch = task
        .branch
        .clone()
        .unwrap_or_else(|| Workspaces::branch(task));
    let ws = deps.workspaces.path(task);
    let existing = deps
        .store
        .get_pr(task.id)
        .await?
        .filter(|p| p.state == "open");
    // Bring the branch up to date (commit, rebase, test) and push it when it moved.
    let local = git(&ws, &["rev-parse", "HEAD"])
        .await?
        .stdout
        .trim()
        .to_string();
    let dirty = !git(&ws, &["status", "--porcelain"])
        .await?
        .stdout
        .trim()
        .is_empty();
    if existing.is_none() || dirty || existing.as_ref().is_some_and(|p| p.head_sha != local) {
        let sha = match merge_steps(deps, project, task, false).await? {
            Ok(sha) => sha,
            Err(detail) => return Ok(PrOutcome::Failed(detail)),
        };
        let out = git(
            &ws,
            &[
                "push",
                "-f",
                &remote,
                &format!("{branch}:refs/heads/{branch}"),
            ],
        )
        .await?;
        if !out.success() {
            return Ok(PrOutcome::Failed(format!(
                "push to {remote} failed:\n{}",
                out.render(3000)
            )));
        }
        match &existing {
            None => {
                let (number, url, _) = host
                    .open(
                        &repo,
                        &branch,
                        &project.base_branch,
                        &task.title,
                        &pr_body(task),
                    )
                    .await?;
                deps.store
                    .record_pr(
                        task.id,
                        project.id,
                        host.name(),
                        number,
                        &url,
                        &branch,
                        &sha,
                    )
                    .await?;
                return Ok(PrOutcome::Waiting(format!("opened {url}")));
            }
            Some(p) => {
                deps.store
                    .record_pr(
                        task.id,
                        project.id,
                        host.name(),
                        p.number,
                        &p.url,
                        &branch,
                        &sha,
                    )
                    .await?;
                return Ok(PrOutcome::Waiting(format!("pushed {sha} to {}", p.url)));
            }
        }
    }
    let pr = existing.expect("checked above");
    let st = host.status(&repo, pr.number).await?;
    let newest = st.reviews.iter().map(|r| r.id).max();
    match st.state.as_str() {
        "merged" => {
            deps.store
                .update_pr(task.id, "merged", "success", newest)
                .await?;
            return Ok(PrOutcome::Merged(format!(
                "merged on {} via {}",
                host.name(),
                pr.url
            )));
        }
        "closed" => {
            deps.store
                .update_pr(task.id, "closed", "pending", newest)
                .await?;
            return Ok(PrOutcome::Failed(format!(
                "{} was closed without merging",
                pr.url
            )));
        }
        _ => {}
    }
    let fresh: Vec<_> = st
        .reviews
        .iter()
        .filter(|r| r.changes_requested && r.id > pr.last_review_id.unwrap_or(0))
        .collect();
    if !fresh.is_empty() {
        deps.store
            .update_pr(task.id, "open", "pending", newest)
            .await?;
        let notes = fresh
            .iter()
            .map(|r| format!("{} requested changes:\n{}", r.author, r.body))
            .collect::<Vec<_>>()
            .join("\n\n");
        return Ok(PrOutcome::Failed(format!("Review on {}:\n{notes}", pr.url)));
    }
    match st.checks {
        Checks::Failure(why) => {
            deps.store
                .update_pr(task.id, "open", "failure", newest)
                .await?;
            Ok(PrOutcome::Failed(format!("CI failed on {}: {why}", pr.url)))
        }
        Checks::Pending => {
            deps.store
                .update_pr(task.id, "open", "pending", newest)
                .await?;
            Ok(PrOutcome::Waiting("checks running".into()))
        }
        Checks::Success => {
            let approved = st.reviews.iter().any(|r| r.approved)
                && !st
                    .reviews
                    .iter()
                    .any(|r| r.changes_requested && r.id > pr.last_review_id.unwrap_or(0));
            deps.store
                .update_pr(task.id, "open", "success", newest)
                .await?;
            if approved && s.auto_merge {
                host.merge(&repo, pr.number).await?;
                deps.store
                    .update_pr(task.id, "merged", "success", newest)
                    .await?;
                Ok(PrOutcome::Merged(format!(
                    "checks green and approved; merged {}",
                    pr.url
                )))
            } else if approved {
                Ok(PrOutcome::Waiting(
                    "approved and green; waiting for a person to merge".into(),
                ))
            } else {
                Ok(PrOutcome::Waiting(
                    "checks green; waiting for review".into(),
                ))
            }
        }
    }
}

/// Merge every queued task for one project, one at a time.
pub async fn process_merges(deps: &Deps, project_id: uuid::Uuid) -> Result<usize> {
    let project = deps.store.get_project(project_id).await?;
    let pr = deps.store.pr_settings(project_id).await?;
    if let Some(provider) = pr.provider.as_deref() {
        let host = crate::codehost::host_for(provider)?;
        return process_prs(deps, &project, host.as_ref()).await;
    }
    let queued: Vec<Task> = deps
        .store
        .merge_queue()
        .await?
        .into_iter()
        .filter(|t| t.project_id == project_id)
        .collect();
    let mut merged = 0;
    for task in queued {
        match merge_one(deps, &project, &task).await {
            Ok(Ok(detail)) => {
                deps.store.merge_result(task.id, true, &detail).await?;
                deps.workspaces.remove(&project, &task).await?;
                if let (Some(repo), Some(branch)) = (&project.repo_path, &task.branch) {
                    let _ = git(Path::new(repo), &["branch", "-D", branch]).await;
                }
                merged += 1;
            }
            Ok(Err(detail)) => {
                deps.store.merge_result(task.id, false, &detail).await?;
            }
            Err(e) => {
                deps.store
                    .merge_result(task.id, false, &format!("merge queue error: {e}"))
                    .await?;
            }
        }
    }
    Ok(merged)
}

/// The pull-request merge path for every queued task of a project.
pub async fn process_prs(
    deps: &Deps,
    project: &Project,
    host: &dyn crate::codehost::CodeHost,
) -> Result<usize> {
    let queued: Vec<Task> = deps
        .store
        .merge_queue()
        .await?
        .into_iter()
        .filter(|t| t.project_id == project.id)
        .collect();
    let mut merged = 0;
    for task in queued {
        match pr_step(deps, project, &task, host).await {
            Ok(PrOutcome::Merged(detail)) => {
                deps.store.merge_result(task.id, true, &detail).await?;
                deps.workspaces.remove(project, &task).await?;
                merged += 1;
            }
            Ok(PrOutcome::Failed(detail)) => {
                deps.store.merge_result(task.id, false, &detail).await?;
            }
            Ok(PrOutcome::Waiting(_)) => {}
            Err(e) => tracing::warn!(task = %task.id, error = %e, "pull request step failed"),
        }
    }
    Ok(merged)
}
