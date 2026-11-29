//! The agent runtime, the orchestrator, verification and the merge queue.
//!
//! The orchestrator is ordinary deterministic code: it watches the board,
//! starts agents for claimable work within concurrency and budget limits,
//! reaps expired leases and stalled agents, runs automated checks, merges
//! reviewed code, and expires approvals. Agents do the planning and the work.

pub mod approvals;
pub mod backtest;
pub mod batches;
pub mod brief;
pub mod codehost;
pub mod delivery;
pub mod orchestrator;
pub mod pollers;
pub mod recon;
pub mod riskpack;
pub mod runtime;
pub mod verify;
pub mod worm;

use std::sync::Arc;
use std::time::Duration;

use cadre_core::Roles;
use cadre_gateway::{ModelGateway, SandboxProvider, ToolConfig, ToolGateway, Workspaces};
use cadre_store::Store;

pub use orchestrator::Orchestrator;
pub use runtime::Outcome;

#[derive(Debug, Clone)]
pub struct Settings {
    /// How long a claim lasts without a heartbeat.
    pub lease_secs: f64,
    /// An agent with no recorded step for this long is stopped and its task returned.
    pub stall_secs: f64,
    pub tick: Duration,
    /// Ceiling on concurrent agents across all projects in this process.
    pub global_max_agents: usize,
    /// Approximate context size at which an agent writes a handoff note and starts fresh.
    pub context_limit_tokens: usize,
    pub check_timeout: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            lease_secs: 300.0,
            stall_secs: 900.0,
            tick: Duration::from_millis(500),
            global_max_agents: 200,
            context_limit_tokens: 150_000,
            check_timeout: Duration::from_secs(900),
        }
    }
}

/// Everything the runtime and orchestrator need. Each piece is replaceable.
pub struct Deps {
    pub store: Store,
    pub models: ModelGateway,
    pub tools: ToolGateway,
    pub sandboxes: Arc<dyn SandboxProvider>,
    pub workspaces: Workspaces,
    pub roles: Roles,
    pub tool_config: ToolConfig,
    pub settings: Settings,
}
