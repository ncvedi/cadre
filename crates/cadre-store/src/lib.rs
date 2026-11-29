//! Postgres storage for cadre.
//!
//! The board is the source of truth: tasks, their states, owners, leases,
//! dependencies and history live here, along with the append-only event log
//! and every agent step (durable execution).

use std::time::Duration;

use sqlx::postgres::{PgPool, PgPoolOptions};
use uuid::Uuid;

pub mod agents;
pub mod approvals;
pub mod board;
pub mod coverage;
pub mod decisions;
pub mod deliver;
pub mod documents;
pub mod events;
pub mod institutional;
pub mod live;
pub mod memory;
pub mod messages;
pub mod metrics;
pub mod multi_asset;
pub mod pods;
pub mod projects;
pub mod research;
mod rows;
pub mod samples;
pub mod spawn;
pub mod steps;
pub mod testing;
pub mod worm;

pub use agents::AgentRow;
pub use approvals::Approval;
pub use board::ReviewOutcome;
pub use coverage::{
    Criterion, CriterionChange, NewCriterion, NewThesis, NewTrigger, PendingDelivery, SignalResult,
    TaskTemplate, Thesis, Trigger,
};
pub use decisions::{Book, Calibration, Forecast, NewForecast, PositionIn};
pub use deliver::{ArtifactMeta, PrSettings, PullRequest};
pub use documents::{HybridHit, MatrixCell, NewMatrixColumn, NewMatrixRow, SegmentRow};
pub use events::{Event, EventFilter, NewEvent};
pub use institutional::{ChainReport, Operator};
pub use live::{BatchRequestRow, EnsembleMember, TaskOptions};
pub use memory::MemoryEntry;
pub use messages::{ChatMessage, OutboxEntry};
pub use metrics::{ProjectMetrics, RoleModelCost, Series, SeriesPoint};
pub use multi_asset::{
    CatalystRow, EnabledPackRow, HoldoutVaultRow, NewTrial, PromptVersionRow, SteeringCmd, TrialRow,
};
pub use research::{
    Claim, Edge, Entity, MetricPoint, NewClaim, NewEntity, NewMetricPoint, NewSource, Source,
    SourceHit,
};
pub use samples::Sample;
pub use spawn::SpawnRequest;
pub use steps::{Step, StepRecord};

/// The single tenant used until multi-tenancy is turned on (decision 2 in the plan).
pub const DEFAULT_TENANT: Uuid = Uuid::nil();

#[derive(Clone)]
pub struct Store {
    pub pool: PgPool,
}

impl Store {
    pub async fn connect(url: &str, max_connections: u32) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(30))
            .connect(url)
            .await?;
        Ok(Store { pool })
    }

    pub async fn migrate(&self) -> anyhow::Result<()> {
        sqlx::migrate!("./migrations").run(&self.pool).await?;
        sqlx::query("INSERT INTO tenants (id, name) VALUES ($1, 'default') ON CONFLICT DO NOTHING")
            .bind(DEFAULT_TENANT)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
