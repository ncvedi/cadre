//! The orchestrator: deterministic scheduling code, not an agent.
//!
//! Each tick it promotes ready tasks, reaps expired leases and stalled agents,
//! expires approvals, decides spawn requests, runs automated checks, processes
//! the merge queue, and fills free capacity by claiming tasks for each role in
//! dispatch order (reviewers first, so finished work unblocks before new work
//! starts). Several orchestrator processes can share one database: claims are
//! atomic and leases recover work from a process that dies.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use cadre_core::ProjectStatus;
use cadre_store::NewEvent;
use serde::Serialize;
use serde_json::json;
use tokio::sync::{oneshot, watch, Mutex};
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::runtime::{run_agent, Outcome};
use crate::{verify, Deps};

struct Running {
    project_id: Uuid,
    handle: JoinHandle<()>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct TickReport {
    pub promoted: u64,
    pub reaped: usize,
    pub stalled: usize,
    pub expired_approvals: usize,
    pub started: usize,
    pub running: usize,
}

pub struct Orchestrator {
    pub deps: Arc<Deps>,
    running: Mutex<HashMap<Uuid, Running>>,
    checking: Mutex<HashSet<Uuid>>,
    merging: Mutex<HashSet<Uuid>>,
    /// When set, this orchestrator only dispatches, checks and merges these
    /// projects (used by demo, eval and load-test runs). `None` serves all.
    scope: Option<HashSet<Uuid>>,
    pub started_total: std::sync::atomic::AtomicU64,
}

impl Orchestrator {
    pub fn new(deps: Arc<Deps>) -> Arc<Self> {
        Self::build(deps, None)
    }

    /// An orchestrator that only works on the given projects.
    pub fn scoped(deps: Arc<Deps>, projects: impl IntoIterator<Item = Uuid>) -> Arc<Self> {
        Self::build(deps, Some(projects.into_iter().collect()))
    }

    fn build(deps: Arc<Deps>, scope: Option<HashSet<Uuid>>) -> Arc<Self> {
        Arc::new(Orchestrator {
            deps,
            running: Mutex::new(HashMap::new()),
            checking: Mutex::new(HashSet::new()),
            merging: Mutex::new(HashSet::new()),
            scope,
            started_total: Default::default(),
        })
    }

    fn in_scope(&self, project_id: Uuid) -> bool {
        self.scope
            .as_ref()
            .map(|s| s.contains(&project_id))
            .unwrap_or(true)
    }

    pub async fn running_count(&self) -> usize {
        self.running.lock().await.len()
    }

    fn spawn_agent(
        self: &Arc<Self>,
        agent_id: Uuid,
        role: String,
        task_id: Uuid,
    ) -> (JoinHandle<()>, oneshot::Sender<()>) {
        let me = self.clone();
        let (go_tx, go_rx) = oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            let _ = go_rx.await; // wait until registered, so finishing can't race registration
            let outcome = run_agent(me.deps.clone(), agent_id, role, task_id).await;
            me.on_finish(agent_id, task_id, outcome).await;
        });
        (handle, go_tx)
    }

    async fn on_finish(&self, agent_id: Uuid, task_id: Uuid, outcome: Outcome) {
        let store = &self.deps.store;
        if outcome == Outcome::Looped {
            if let Ok(n) = store.bump_loop_count(task_id).await {
                if n >= 2 {
                    let _ = store
                        .force_escalate(task_id, "Two agents in a row looped on this task.")
                        .await;
                }
            }
        }
        let reason = format!("{outcome:?}");
        let _ = store
            .set_agent_status(agent_id, outcome.agent_status(), Some(&reason))
            .await;
        self.running.lock().await.remove(&agent_id);
    }

    /// Resume agents that were running when this process last stopped.
    pub async fn resume(self: &Arc<Self>) -> Result<usize> {
        let agents = self
            .deps
            .store
            .list_agents(None, Some("running"), 0)
            .await?;
        let mut resumed = 0;
        for a in agents {
            let Some(task_id) = a.task_id else { continue };
            let task = self.deps.store.get_task(task_id).await?;
            if task.owner_agent == Some(a.id)
                && self
                    .deps
                    .store
                    .heartbeat(task_id, a.id, self.deps.settings.lease_secs)
                    .await?
            {
                let (handle, go) = self.spawn_agent(a.id, a.role.clone(), task_id);
                self.running.lock().await.insert(
                    a.id,
                    Running {
                        project_id: a.project_id,
                        handle,
                    },
                );
                let _ = go.send(());
                resumed += 1;
            } else {
                self.deps
                    .store
                    .set_agent_status(
                        a.id,
                        "failed",
                        Some("lost its task while the process was down"),
                    )
                    .await?;
            }
        }
        Ok(resumed)
    }

    pub async fn tick(self: &Arc<Self>) -> Result<TickReport> {
        let store = &self.deps.store;
        let s = &self.deps.settings;
        let mut report = TickReport {
            promoted: store.promote_ready().await?,
            ..Default::default()
        };

        // Expired leases: the agent is gone or stuck; the task is back on the board.
        for (_task, agent) in store.reap_leases().await? {
            report.reaped += 1;
            if let Some(agent) = agent {
                if let Some(r) = self.running.lock().await.remove(&agent) {
                    r.handle.abort();
                }
                store
                    .set_agent_status(agent, "failed", Some("lease expired"))
                    .await?;
            }
        }

        // Stalled agents: no recorded step for too long.
        for a in store.stalled_agents(s.stall_secs).await? {
            report.stalled += 1;
            if let Some(r) = self.running.lock().await.remove(&a.id) {
                r.handle.abort();
            }
            if let Some(task_id) = a.task_id {
                store
                    .release(
                        task_id,
                        a.id,
                        cadre_core::TaskState::Ready,
                        Some("The previous agent stalled and was stopped."),
                        "stalled",
                    )
                    .await?;
            }
            store
                .set_agent_status(a.id, "failed", Some("stalled"))
                .await?;
        }

        report.expired_approvals = store.expire_approvals().await?.len();

        for req in store.pending_spawn_requests().await? {
            let project = store.get_project(req.project_id).await?;
            let ok = self.deps.roles.get(&req.role).is_some()
                && project.status == ProjectStatus::Active
                && project.spent_micros < project.budget_micros;
            let note = if ok {
                "within cap and budget"
            } else {
                "unknown role, inactive project, or no budget left"
            };
            store.decide_spawn_request(req.id, ok, note).await?;
        }

        // Automated checks, one background job per task.
        for task in store.tasks_needing_checks().await? {
            if !self.in_scope(task.project_id) || !self.checking.lock().await.insert(task.id) {
                continue;
            }
            let me = self.clone();
            tokio::spawn(async move {
                if let Err(e) = verify::run_checks(&me.deps, &task).await {
                    tracing::warn!(task = %task.id, error = %e, "checks failed to run");
                    let _ = me
                        .deps
                        .store
                        .record_checks(task.id, false, &format!("checks could not run: {e}"))
                        .await;
                }
                me.checking.lock().await.remove(&task.id);
            });
        }

        // Merge queue, serialized per project.
        let queued: HashSet<Uuid> = store
            .merge_queue()
            .await?
            .into_iter()
            .map(|t| t.project_id)
            .filter(|p| self.in_scope(*p))
            .collect();
        for project_id in queued {
            if !self.merging.lock().await.insert(project_id) {
                continue;
            }
            let me = self.clone();
            tokio::spawn(async move {
                if let Err(e) = verify::process_merges(&me.deps, project_id).await {
                    tracing::warn!(project = %project_id, error = %e, "merge queue error");
                }
                me.merging.lock().await.remove(&project_id);
            });
        }

        report.started = self.dispatch().await?;
        report.running = self.running_count().await;
        Ok(report)
    }

    /// Fill free capacity in every active project.
    async fn dispatch(self: &Arc<Self>) -> Result<usize> {
        let store = &self.deps.store;
        let s = &self.deps.settings;
        let mut started = 0;
        let projects = store.list_projects().await?;
        for project in projects
            .into_iter()
            .filter(|p| p.status == ProjectStatus::Active && self.in_scope(p.id))
        {
            // Roles fill capacity in dispatch order, each with one batched claim.
            for role_name in &self.deps.roles.dispatch_order {
                let Some(role) = self.deps.roles.get(role_name) else {
                    continue;
                };
                let free = {
                    let running = self.running.lock().await;
                    let in_project = running
                        .values()
                        .filter(|r| r.project_id == project.id)
                        .count();
                    let by_project =
                        (project.max_agents.max(0) as usize).saturating_sub(in_project);
                    by_project.min(s.global_max_agents.saturating_sub(running.len()))
                };
                if free == 0 {
                    break;
                }
                let tasks = store
                    .claim_batch(
                        project.id,
                        &role.claims,
                        role.clearance,
                        free as i64,
                        s.lease_secs,
                    )
                    .await?;
                if tasks.is_empty() {
                    continue;
                }
                let agents: Vec<(Uuid, Uuid, cadre_core::Classification)> = tasks
                    .iter()
                    .filter_map(|t| t.owner_agent.map(|a| (a, t.id, t.classification)))
                    .collect();
                store
                    .insert_agents(project.id, role_name, role.clearance, &role.model, &agents)
                    .await?;
                let mut running = self.running.lock().await;
                for (agent_id, task_id, _) in agents {
                    let (handle, go) = self.spawn_agent(agent_id, role_name.clone(), task_id);
                    running.insert(
                        agent_id,
                        Running {
                            project_id: project.id,
                            handle,
                        },
                    );
                    let _ = go.send(());
                    started += 1;
                }
            }
        }
        self.started_total
            .fetch_add(started as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(started)
    }

    /// Whether any active project still has work agents can pick up or that is in flight.
    pub async fn has_active_work(&self) -> Result<bool> {
        let scope: Option<Vec<Uuid>> = self.scope.as_ref().map(|s| s.iter().copied().collect());
        let n = self
            .deps
            .store
            .claimable_or_in_flight(scope.as_deref())
            .await?;
        Ok(n > 0
            || self.running_count().await > 0
            || !self.checking.lock().await.is_empty()
            || !self.merging.lock().await.is_empty())
    }

    /// Tick until nothing is running and nothing claimable is left (or the timeout).
    pub async fn run_until_idle(self: &Arc<Self>, timeout: Duration) -> Result<bool> {
        let start = Instant::now();
        loop {
            self.tick().await?;
            if !self.has_active_work().await? {
                return Ok(true);
            }
            if start.elapsed() > timeout {
                return Ok(false);
            }
            tokio::time::sleep(self.deps.settings.tick).await;
        }
    }

    /// The main loop for `cadre serve`.
    pub async fn run(self: Arc<Self>, mut shutdown: watch::Receiver<bool>) -> Result<()> {
        let resumed = self.resume().await?;
        if resumed > 0 {
            tracing::info!(resumed, "resumed agents from the previous run");
        }
        self.deps
            .store
            .log(
                NewEvent::new("orchestrator_started", "orchestrator")
                    .payload(json!({"resumed": resumed})),
            )
            .await?;
        loop {
            if let Err(e) = self.tick().await {
                tracing::error!(error = %e, "orchestrator tick failed");
            }
            tokio::select! {
                _ = tokio::time::sleep(self.deps.settings.tick) => {}
                _ = shutdown.changed() => break,
            }
        }
        // Leave running agents to be resumed by the next process: their steps are recorded.
        let running = std::mem::take(&mut *self.running.lock().await);
        for (_, r) in running {
            r.handle.abort();
        }
        Ok(())
    }
}
