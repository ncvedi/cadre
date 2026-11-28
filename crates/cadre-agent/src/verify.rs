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

/// Merge every queued task for one project, one at a time.
pub async fn process_merges(deps: &Deps, project_id: uuid::Uuid) -> Result<usize> {
    let project = deps.store.get_project(project_id).await?;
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
