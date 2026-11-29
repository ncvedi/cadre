//! Sandboxes and workspaces.
//!
//! Every task gets a workspace directory: a git worktree on its own branch when
//! the project has a repository, otherwise a plain directory. Agents edit files
//! there through the file tools, and run commands in a sandbox that mounts it.
//!
//! - `DockerSandbox`: a container per agent session with no network, capped
//!   memory, CPU and processes. The production path on Linux; gVisor or
//!   Firecracker slot in behind the same trait.
//! - `LocalSandbox`: development only. Runs commands as a child process in the
//!   workspace; on macOS it is wrapped in `sandbox-exec` with network and
//!   writes outside the workspace denied.

use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use cadre_core::{Project, Task};
use cadre_store::Store;
use tokio::process::Command;

#[derive(Debug, Clone, serde::Serialize)]
pub struct ExecOutput {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

impl ExecOutput {
    pub fn success(&self) -> bool {
        self.status == 0 && !self.timed_out
    }

    pub fn render(&self, max: usize) -> String {
        let mut s = format!(
            "exit status: {}{}\n",
            self.status,
            if self.timed_out { " (timed out)" } else { "" }
        );
        if !self.stdout.is_empty() {
            s.push_str("--- stdout ---\n");
            s.push_str(&self.stdout);
            s.push('\n');
        }
        if !self.stderr.is_empty() {
            s.push_str("--- stderr ---\n");
            s.push_str(&self.stderr);
        }
        if s.len() > max {
            let mut end = max;
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            s.truncate(end);
            s.push_str("\n… [output truncated]");
        }
        s
    }
}

#[async_trait]
pub trait Sandbox: Send + Sync {
    async fn exec(&self, command: &str, timeout: Duration) -> Result<ExecOutput>;
    async fn close(&self) -> Result<()>;
}

#[async_trait]
pub trait SandboxProvider: Send + Sync {
    fn name(&self) -> &str;
    async fn open(&self, workspace: &Path) -> Result<Box<dyn Sandbox>>;
}

async fn run_with_timeout(mut cmd: Command, timeout: Duration) -> Result<ExecOutput> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd.spawn().context("could not start process")?;
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(out) => {
            let out = out?;
            Ok(ExecOutput {
                status: out.status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
                timed_out: false,
            })
        }
        Err(_) => Ok(ExecOutput {
            status: -1,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: true,
        }),
    }
}

// ---------------------------------------------------------------------------
// Local (development) sandbox
// ---------------------------------------------------------------------------

pub struct LocalSandbox;

struct LocalSession {
    workspace: PathBuf,
    seatbelt: bool,
}

fn seatbelt_profile(ws: &Path) -> String {
    let ws = ws.display().to_string().replace('"', "");
    format!(
        "(version 1)(allow default)(deny network*)(deny file-write*)\
         (allow file-write* (subpath \"{ws}\") (subpath \"/private/tmp\") (subpath \"/private/var/folders\") (literal \"/dev/null\") (literal \"/dev/tty\"))"
    )
}

#[async_trait]
impl SandboxProvider for LocalSandbox {
    fn name(&self) -> &str {
        "local"
    }

    async fn open(&self, workspace: &Path) -> Result<Box<dyn Sandbox>> {
        let workspace = tokio::fs::canonicalize(workspace).await?;
        let seatbelt = cfg!(target_os = "macos") && Path::new("/usr/bin/sandbox-exec").exists();
        Ok(Box::new(LocalSession {
            workspace,
            seatbelt,
        }))
    }
}

#[async_trait]
impl Sandbox for LocalSession {
    async fn exec(&self, command: &str, timeout: Duration) -> Result<ExecOutput> {
        let mut cmd = if self.seatbelt {
            let mut c = Command::new("/usr/bin/sandbox-exec");
            c.arg("-p")
                .arg(seatbelt_profile(&self.workspace))
                .arg("/bin/sh")
                .arg("-c")
                .arg(command);
            c
        } else {
            let mut c = Command::new("/bin/sh");
            c.arg("-c").arg(command);
            c
        };
        cmd.current_dir(&self.workspace)
            .env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOME", &self.workspace)
            .env("LANG", "C.UTF-8");
        run_with_timeout(cmd, timeout).await
    }

    async fn close(&self) -> Result<()> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Docker sandbox
// ---------------------------------------------------------------------------

pub struct DockerSandbox {
    pub docker: String,
    pub image: String,
    pub memory: String,
    pub cpus: String,
    /// OCI runtime: `runsc` (gVisor) or a Kata/Firecracker runtime such as
    /// `kata-fc`, for untrusted code near MNPI. None uses Docker's default (runc).
    pub runtime: Option<String>,
}

impl DockerSandbox {
    pub fn from_env() -> Self {
        let docker = std::env::var("CADRE_DOCKER_BIN").ok().unwrap_or_else(|| {
            for p in [
                "/usr/local/bin/docker",
                "/opt/homebrew/bin/docker",
                "/Applications/Docker.app/Contents/Resources/bin/docker",
            ] {
                if Path::new(p).exists() {
                    return p.to_string();
                }
            }
            "docker".to_string()
        });
        DockerSandbox {
            docker,
            image: std::env::var("CADRE_SANDBOX_IMAGE").unwrap_or_else(|_| "alpine:3.20".into()),
            memory: std::env::var("CADRE_SANDBOX_MEMORY").unwrap_or_else(|_| "1g".into()),
            cpus: std::env::var("CADRE_SANDBOX_CPUS").unwrap_or_else(|_| "1".into()),
            runtime: std::env::var("CADRE_SANDBOX_RUNTIME")
                .ok()
                .filter(|s| !s.is_empty()),
        }
    }
}

/// A `docker` command with the binary's own directory first on PATH, so Docker
/// Desktop's credential helpers (installed beside it) are found.
fn docker_cmd(docker: &str) -> Command {
    let mut cmd = Command::new(docker);
    if let Some(dir) = Path::new(docker)
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
    {
        let path = std::env::var("PATH").unwrap_or_default();
        cmd.env("PATH", format!("{}:{path}", dir.display()));
    }
    cmd
}

struct DockerSession {
    docker: String,
    container: String,
}

impl Drop for DockerSession {
    /// If an agent is aborted (stalled, lease lost, shutdown) before `close`,
    /// still remove its container. `rm -f` on an already-removed container is harmless.
    fn drop(&mut self) {
        let _ = std::process::Command::new(&self.docker)
            .args(["rm", "-f", &self.container])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

#[async_trait]
impl SandboxProvider for DockerSandbox {
    fn name(&self) -> &str {
        "docker"
    }

    async fn open(&self, workspace: &Path) -> Result<Box<dyn Sandbox>> {
        let container = self.start_container(workspace).await?;
        Ok(Box::new(DockerSession {
            docker: self.docker.clone(),
            container,
        }))
    }
}

impl DockerSandbox {
    /// Start a hardened, network-less container with `workspace` mounted at
    /// /work, and return its id.
    pub async fn start_container(&self, workspace: &Path) -> Result<String> {
        let ws = tokio::fs::canonicalize(workspace).await?;
        // Run as the workspace's owner, not root, so files the agent writes stay
        // owned by the host user and nothing outside /work is writable.
        let user = {
            use std::os::unix::fs::MetadataExt;
            let m = tokio::fs::metadata(&ws).await?;
            format!("{}:{}", m.uid(), m.gid())
        };
        let mut cmd = docker_cmd(&self.docker);
        cmd.args(["run", "--user", &user]);
        if let Some(rt) = &self.runtime {
            cmd.args(["--runtime", rt]);
        }
        cmd.args([
            "-d",
            "--rm",
            "--network",
            "none",
            "--memory",
            &self.memory,
            "--cpus",
            &self.cpus,
            "--pids-limit",
            "256",
            "--security-opt",
            "no-new-privileges",
            "--cap-drop",
            "ALL",
            "-v",
        ])
        .arg(format!("{}:/work", ws.display()))
        .args(["-w", "/work", &self.image, "sleep", "infinity"]);
        let out = run_with_timeout(cmd, Duration::from_secs(120)).await?;
        if !out.success() {
            bail!("docker run failed: {}", out.render(2000));
        }
        Ok(out.stdout.trim().to_string())
    }
}

#[async_trait]
impl Sandbox for DockerSession {
    async fn exec(&self, command: &str, timeout: Duration) -> Result<ExecOutput> {
        let mut cmd = docker_cmd(&self.docker);
        cmd.args(["exec", &self.container, "/bin/sh", "-c", command]);
        let out = run_with_timeout(cmd, timeout).await?;
        if out.timed_out {
            // Kill whatever is still running inside the container.
            let mut kill = docker_cmd(&self.docker);
            kill.args([
                "exec",
                &self.container,
                "/bin/sh",
                "-c",
                "kill -9 -1 || true",
            ]);
            let _ = run_with_timeout(kill, Duration::from_secs(10)).await;
        }
        Ok(out)
    }

    async fn close(&self) -> Result<()> {
        let mut cmd = docker_cmd(&self.docker);
        cmd.args(["rm", "-f", &self.container]);
        let _ = run_with_timeout(cmd, Duration::from_secs(30)).await?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Workspaces
// ---------------------------------------------------------------------------

/// Resolve a path an agent gave relative to its workspace, refusing anything
/// that would escape it — including new files created through a symlinked directory.
pub fn resolve_in(workspace: &Path, rel: &str) -> Result<PathBuf> {
    let p = Path::new(rel);
    if p.is_absolute() {
        bail!("paths must be relative to your workspace");
    }
    if p.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        bail!("paths may not leave your workspace");
    }
    let root = std::fs::canonicalize(workspace).context("workspace does not exist")?;
    let joined = root.join(p);

    // Check the target itself if it exists, or its deepest existing ancestor when
    // creating a new file/directory. This blocks symlink writes outside `root`.
    let mut existing = joined.as_path();
    while !existing.exists() {
        // Also catch dangling symlinks directly at `existing`.
        if std::fs::symlink_metadata(existing).is_ok() {
            bail!("symlinks pointing outside your workspace are not allowed");
        }
        match existing.parent() {
            Some(parent) => existing = parent,
            None => break,
        }
    }
    let real = std::fs::canonicalize(existing).context("cannot resolve path in workspace")?;
    if !real.starts_with(&root) {
        bail!("that path points outside your workspace");
    }
    // Re-attach any non-existent trailing components onto the canonical ancestor
    // so subsequent filesystem ops never traverse an unverified prefix.
    let suffix = joined
        .strip_prefix(existing)
        .unwrap_or_else(|_| Path::new(""));
    Ok(real.join(suffix))
}

pub async fn git(dir: &Path, args: &[&str]) -> Result<ExecOutput> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args);
    run_with_timeout(cmd, Duration::from_secs(300)).await
}

#[derive(Clone)]
pub struct Workspaces {
    pub root: PathBuf,
}

impl Workspaces {
    pub fn new(root: PathBuf) -> Self {
        Workspaces { root }
    }

    pub fn path(&self, task: &Task) -> PathBuf {
        // Subtasks of a planning task share nothing; each task has its own workspace.
        self.root.join(task.id.to_string())
    }

    pub fn branch(task: &Task) -> String {
        format!("cadre/{}", &task.id.simple().to_string()[..12])
    }

    /// Create the workspace if needed and return its path.
    pub async fn prepare(&self, store: &Store, project: &Project, task: &Task) -> Result<PathBuf> {
        let dir = self.path(task);
        if dir.exists() {
            return Ok(dir);
        }
        tokio::fs::create_dir_all(&self.root).await?;
        match &project.repo_path {
            Some(repo) => {
                let repo = Path::new(repo);
                let branch = Self::branch(task);
                let dir_s = dir.display().to_string();
                let exists = git(
                    repo,
                    &[
                        "rev-parse",
                        "--verify",
                        "--quiet",
                        &format!("refs/heads/{branch}"),
                    ],
                )
                .await?;
                let out = if exists.success() {
                    git(repo, &["worktree", "add", &dir_s, &branch]).await?
                } else {
                    git(
                        repo,
                        &[
                            "worktree",
                            "add",
                            "-b",
                            &branch,
                            &dir_s,
                            &project.base_branch,
                        ],
                    )
                    .await?
                };
                if !out.success() {
                    return Err(anyhow!("could not create worktree: {}", out.render(2000)));
                }
                store.set_branch(task.id, &branch).await?;
            }
            None => tokio::fs::create_dir_all(&dir).await?,
        }
        Ok(dir)
    }

    pub async fn remove(&self, project: &Project, task: &Task) -> Result<()> {
        let dir = self.path(task);
        if let Some(repo) = &project.repo_path {
            let _ = git(
                Path::new(repo),
                &["worktree", "remove", "--force", &dir.display().to_string()],
            )
            .await;
        }
        if dir.exists() {
            tokio::fs::remove_dir_all(&dir).await?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Warm sandbox pool
// ---------------------------------------------------------------------------

/// A pool of pre-started containers, so a session starts in milliseconds
/// instead of paying container (or microVM) cold start. Each container has
/// its own slot directory mounted at /work. A session copies the workspace
/// into its slot, runs commands, and copies changes back after every command;
/// closing it wipes the slot, kills anything still running, and returns the
/// container to the pool. Containers are never shared between sessions while
/// in use, and a container whose cleanup fails is destroyed, not reused.
///
/// `CADRE_SANDBOX=docker-pool`, `CADRE_SANDBOX_POOL=<size>` (default 4),
/// `CADRE_SANDBOX_POOL_DIR` (default the system temp dir), plus every
/// `DockerSandbox` setting including `CADRE_SANDBOX_RUNTIME`.
pub struct PooledDocker {
    pub docker: DockerSandbox,
    pub size: usize,
    pub root: PathBuf,
    idle: std::sync::Arc<tokio::sync::Mutex<Vec<Slot>>>,
    counter: std::sync::atomic::AtomicU64,
}

struct Slot {
    container: String,
    dir: PathBuf,
}

impl PooledDocker {
    pub fn new(docker: DockerSandbox, size: usize, root: PathBuf) -> Self {
        PooledDocker {
            docker,
            size,
            root,
            idle: Default::default(),
            counter: Default::default(),
        }
    }

    pub fn from_env() -> Self {
        Self::new(
            DockerSandbox::from_env(),
            std::env::var("CADRE_SANDBOX_POOL")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(4),
            std::env::var("CADRE_SANDBOX_POOL_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|_| std::env::temp_dir().join("cadre-sandbox-pool")),
        )
    }

    async fn start_slot(&self) -> Result<Slot> {
        let n = self
            .counter
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = self.root.join(format!("slot-{}-{n}", std::process::id()));
        tokio::fs::create_dir_all(&dir).await?;
        let container = self.docker.start_container(&dir).await?;
        Ok(Slot {
            container,
            dir: tokio::fs::canonicalize(&dir).await?,
        })
    }

    /// Start containers until `size` are idle.
    pub async fn fill(&self) -> Result<usize> {
        let mut started = 0;
        while self.idle.lock().await.len() < self.size {
            let s = self.start_slot().await?;
            self.idle.lock().await.push(s);
            started += 1;
        }
        Ok(started)
    }

    pub async fn idle_count(&self) -> usize {
        self.idle.lock().await.len()
    }
}

#[async_trait]
impl SandboxProvider for PooledDocker {
    fn name(&self) -> &str {
        "docker-pool"
    }

    async fn open(&self, workspace: &Path) -> Result<Box<dyn Sandbox>> {
        let ws = tokio::fs::canonicalize(workspace).await?;
        let slot = match self.idle.lock().await.pop() {
            Some(s) => s,
            None => self.start_slot().await?,
        };
        copy_tree(&ws, &slot.dir).await?;
        Ok(Box::new(PooledSession {
            docker: self.docker.docker.clone(),
            slot: tokio::sync::Mutex::new(Some(slot)),
            ws,
            pool: self.idle.clone(),
            size: self.size,
        }))
    }
}

struct PooledSession {
    docker: String,
    slot: tokio::sync::Mutex<Option<Slot>>,
    ws: PathBuf,
    pool: std::sync::Arc<tokio::sync::Mutex<Vec<Slot>>>,
    size: usize,
}

#[async_trait]
impl Sandbox for PooledSession {
    async fn exec(&self, command: &str, timeout: Duration) -> Result<ExecOutput> {
        let guard = self.slot.lock().await;
        let slot = guard
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox already closed"))?;
        // The agent may have edited files through the file tools since the last command.
        copy_tree(&self.ws, &slot.dir).await?;
        let mut cmd = docker_cmd(&self.docker);
        cmd.args([
            "exec",
            "-w",
            "/work",
            &slot.container,
            "/bin/sh",
            "-c",
            command,
        ]);
        let out = run_with_timeout(cmd, timeout).await?;
        copy_tree(&slot.dir, &self.ws).await?;
        Ok(out)
    }

    async fn close(&self) -> Result<()> {
        let Some(slot) = self.slot.lock().await.take() else {
            return Ok(());
        };
        // Kill anything left running inside the container, then wipe the slot.
        let mut kill = docker_cmd(&self.docker);
        kill.args([
            "exec",
            &slot.container,
            "/bin/sh",
            "-c",
            "kill -9 -1 2>/dev/null; true",
        ]);
        let killed = run_with_timeout(kill, Duration::from_secs(10))
            .await
            .map(|o| !o.timed_out)
            .unwrap_or(false);
        let wiped = clear_dir(&slot.dir).await.is_ok();
        let mut pool = self.pool.lock().await;
        if killed && wiped && pool.len() < self.size {
            pool.push(slot);
        } else {
            drop(pool);
            let mut rm = docker_cmd(&self.docker);
            rm.args(["rm", "-f", &slot.container]);
            let _ = run_with_timeout(rm, Duration::from_secs(30)).await;
            let _ = tokio::fs::remove_dir_all(&slot.dir).await;
        }
        Ok(())
    }
}

async fn clear_dir(dir: &Path) -> Result<()> {
    let mut rd = tokio::fs::read_dir(dir).await?;
    while let Some(e) = rd.next_entry().await? {
        let p = e.path();
        if e.file_type().await?.is_dir() {
            tokio::fs::remove_dir_all(&p).await?;
        } else {
            tokio::fs::remove_file(&p).await?;
        }
    }
    Ok(())
}

/// Mirror `src` into `dst`: copy files whose size or modification time differ,
/// remove what no longer exists in `src`. Symlinks are not followed or copied.
pub async fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    let src = src.to_path_buf();
    let dst = dst.to_path_buf();
    tokio::task::spawn_blocking(move || mirror(&src, &dst)).await?
}

fn mirror(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    let mut seen = std::collections::HashSet::new();
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let name = e.file_name();
        seen.insert(name.clone());
        let ft = e.file_type()?;
        let (s, d) = (e.path(), dst.join(&name));
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if d.exists() && !d.is_dir() {
                std::fs::remove_file(&d)?;
            }
            mirror(&s, &d)?;
        } else if ft.is_file() {
            let sm = e.metadata()?;
            let same = std::fs::metadata(&d).ok().is_some_and(|dm| {
                dm.is_file() && dm.len() == sm.len() && dm.modified().ok() == sm.modified().ok()
            });
            if !same {
                if d.is_dir() {
                    std::fs::remove_dir_all(&d)?;
                }
                std::fs::copy(&s, &d)?;
                if let Ok(t) = sm.modified() {
                    let _ = std::fs::File::options()
                        .write(true)
                        .open(&d)
                        .and_then(|f| f.set_modified(t));
                }
            }
        }
    }
    for e in std::fs::read_dir(dst)? {
        let e = e?;
        if !seen.contains(&e.file_name()) {
            let p = e.path();
            if e.file_type()?.is_dir() {
                std::fs::remove_dir_all(&p)?;
            } else {
                std::fs::remove_file(&p)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_escapes() {
        let ws = std::env::temp_dir();
        assert!(resolve_in(&ws, "a/b.txt").is_ok());
        assert!(resolve_in(&ws, "../x").is_err());
        assert!(resolve_in(&ws, "/etc/passwd").is_err());
        assert!(resolve_in(&ws, "a/../../x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_write_escape() {
        let base = std::env::temp_dir().join(format!("cadre-sym-{}", uuid::Uuid::new_v4()));
        let ws = base.join("ws");
        let outside = base.join("outside");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, ws.join("escape")).unwrap();
        std::os::unix::fs::symlink(outside.join("dangling.txt"), ws.join("dangling")).unwrap();

        assert!(resolve_in(&ws, "escape/new-file.txt").is_err());
        assert!(resolve_in(&ws, "escape/nested/file.txt").is_err());
        assert!(resolve_in(&ws, "dangling").is_err());
        assert!(resolve_in(&ws, "safe/new-file.txt").is_ok());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn local_sandbox_runs_and_times_out() {
        let dir = std::env::temp_dir().join(format!("cadre-sbx-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let sb = LocalSandbox.open(&dir).await.unwrap();
        let out = sb
            .exec("echo hello > f.txt && cat f.txt", Duration::from_secs(10))
            .await
            .unwrap();
        assert!(out.success(), "{}", out.render(1000));
        assert_eq!(out.stdout.trim(), "hello");
        let out = sb
            .exec("sleep 5", Duration::from_millis(200))
            .await
            .unwrap();
        assert!(out.timed_out);
        if cfg!(target_os = "macos") {
            // Writes outside the workspace are denied by the seatbelt profile.
            let out = sb
                .exec(
                    "touch /Users/Shared/cadre-should-not-exist",
                    Duration::from_secs(10),
                )
                .await
                .unwrap();
            assert!(!out.success());
        }
        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }
    /// Runs only with CADRE_TEST_DOCKER=1 and a working Docker.
    #[tokio::test]
    async fn docker_sandbox_isolates() {
        if std::env::var("CADRE_TEST_DOCKER").as_deref() != Ok("1") {
            return;
        }
        let dir = std::env::temp_dir().join(format!("cadre-dkr-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let provider = DockerSandbox::from_env();
        let sb = provider.open(&dir).await.expect("docker sandbox opens");
        let t = Duration::from_secs(30);

        let out = sb
            .exec("echo hi > from-container.txt && cat from-container.txt", t)
            .await
            .unwrap();
        assert!(out.success(), "{}", out.render(1000));
        let host = tokio::fs::read_to_string(dir.join("from-container.txt"))
            .await
            .unwrap();
        assert_eq!(host.trim(), "hi", "workspace is shared with the host");

        let out = sb
            .exec("wget -q -T 3 -O- http://1.1.1.1 >/dev/null 2>&1", t)
            .await
            .unwrap();
        assert!(!out.success(), "no network access");

        let out = sb.exec("touch /etc/cadre-escape", t).await.unwrap();
        assert!(!out.success(), "nothing outside /work is writable");

        let out = sb.exec("id -u", t).await.unwrap();
        assert_ne!(out.stdout.trim(), "0", "not running as root");

        let out = sb
            .exec("sleep 30", Duration::from_millis(500))
            .await
            .unwrap();
        assert!(out.timed_out);
        let out = sb.exec("echo still-alive", t).await.unwrap();
        assert!(out.success(), "container survives a timed-out command");

        sb.close().await.unwrap();
        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }
}
