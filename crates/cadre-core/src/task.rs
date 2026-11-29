use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::Classification;

macro_rules! str_enum {
    ($name:ident { $($variant:ident => $s:literal),+ $(,)? }) => {
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
            pub fn as_str(&self) -> &'static str {
                match self { $($name::$variant => $s),+ }
            }
            pub fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some($name::$variant),)+ _ => None }
            }
        }
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

/// Every task moves through these states. The only way to `Done` is through
/// review (and, for code, the merge queue).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Created,
    Ready,
    Working,
    Blocked,
    InReview,
    ChangesNeeded,
    AwaitingHuman,
    AwaitingApproval,
    MergeQueue,
    Escalated,
    Done,
    Cancelled,
}

str_enum!(TaskState {
    Created => "created",
    Ready => "ready",
    Working => "working",
    Blocked => "blocked",
    InReview => "in_review",
    ChangesNeeded => "changes_needed",
    AwaitingHuman => "awaiting_human",
    AwaitingApproval => "awaiting_approval",
    MergeQueue => "merge_queue",
    Escalated => "escalated",
    Done => "done",
    Cancelled => "cancelled",
});

impl TaskState {
    pub fn is_terminal(&self) -> bool {
        matches!(self, TaskState::Done | TaskState::Cancelled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    /// A whole project goal, planned by a director or manager.
    Goal,
    /// A workstream, planned by a manager.
    Workstream,
    Code,
    Analysis,
    #[default]
    Document,
    /// Anything with side effects outside the platform.
    Action,
    /// Reconciles the answers of an ensemble's members (claimed by the judge role).
    Synthesis,
    /// Builds the case against a thesis, proposal or analysis (claimed by the red_team role).
    RedTeam,
}

str_enum!(TaskKind {
    Goal => "goal",
    Workstream => "workstream",
    Code => "code",
    Analysis => "analysis",
    Document => "document",
    Action => "action",
    Synthesis => "synthesis",
    RedTeam => "red_team",
});

impl TaskKind {
    /// Planning tasks are split into subtasks by a manager rather than done directly.
    pub fn is_planning(&self) -> bool {
        matches!(self, TaskKind::Goal | TaskKind::Workstream)
    }

    pub fn work_kinds() -> Vec<TaskKind> {
        vec![
            TaskKind::Code,
            TaskKind::Analysis,
            TaskKind::Document,
            TaskKind::Action,
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: Uuid,
    pub project_id: Uuid,
    pub parent_id: Option<Uuid>,
    pub title: String,
    pub goal: String,
    pub acceptance: String,
    pub kind: TaskKind,
    pub state: TaskState,
    pub priority: i32,
    pub classification: Classification,
    pub high_stakes: bool,
    pub budget_micros: i64,
    pub spent_micros: i64,
    pub owner_agent: Option<Uuid>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub attempts: i32,
    pub review_rounds: i32,
    pub loop_count: i32,
    pub escalated: bool,
    pub checks_passed: bool,
    pub handoff_note: String,
    pub progress_note: String,
    pub evidence: Value,
    pub review_notes: String,
    pub branch: Option<String>,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Task {
    pub fn budget_used_fraction(&self) -> f64 {
        if self.budget_micros <= 0 {
            return 1.0;
        }
        self.spent_micros as f64 / self.budget_micros as f64
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewTask {
    pub project_id: Uuid,
    pub parent_id: Option<Uuid>,
    pub title: String,
    pub goal: String,
    pub acceptance: String,
    pub kind: TaskKind,
    pub priority: i32,
    pub classification: Classification,
    pub high_stakes: bool,
    pub budget_micros: i64,
    pub depends_on: Vec<Uuid>,
    pub created_by: String,
}

impl NewTask {
    pub fn new(project_id: Uuid, title: impl Into<String>, goal: impl Into<String>) -> Self {
        NewTask {
            project_id,
            parent_id: None,
            title: title.into(),
            goal: goal.into(),
            acceptance: String::new(),
            kind: TaskKind::Document,
            priority: 0,
            classification: Classification::Internal,
            high_stakes: false,
            budget_micros: crate::usd_to_micros(2.0),
            depends_on: vec![],
            created_by: "human".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    Active,
    /// Agents stop at their next step; tasks return to the board with a handoff note.
    Paused,
    /// Kill switch: agents stop at their next step and no new agents start.
    Killed,
}

str_enum!(ProjectStatus {
    Active => "active",
    Paused => "paused",
    Killed => "killed",
});

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub name: String,
    pub goal: String,
    pub spec: String,
    pub spec_version: i32,
    pub summary: String,
    pub budget_micros: i64,
    pub spent_micros: i64,
    pub max_agents: i32,
    pub max_agents_cap: i32,
    pub status: ProjectStatus,
    pub repo_path: Option<String>,
    pub base_branch: String,
    pub test_command: Option<String>,
    pub sample_rate: f32,
    pub restricted_names: Vec<String>,
    /// Analysis and document deliverables must back their numbers with claims.
    #[serde(default = "default_true")]
    pub require_citations: bool,
    pub created_at: DateTime<Utc>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewProject {
    pub name: String,
    pub goal: String,
    pub spec: String,
    pub budget_micros: i64,
    pub max_agents: i32,
    pub max_agents_cap: i32,
    pub repo_path: Option<String>,
    pub base_branch: String,
    pub test_command: Option<String>,
    pub sample_rate: f32,
    pub restricted_names: Vec<String>,
}

impl NewProject {
    pub fn new(name: impl Into<String>, goal: impl Into<String>) -> Self {
        NewProject {
            name: name.into(),
            goal: goal.into(),
            spec: String::new(),
            budget_micros: crate::usd_to_micros(20.0),
            max_agents: 5,
            max_agents_cap: 20,
            repo_path: None,
            base_branch: "main".into(),
            test_command: None,
            sample_rate: 0.1,
            restricted_names: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_round_trip() {
        for s in TaskState::ALL {
            assert_eq!(TaskState::parse(s.as_str()), Some(*s));
        }
        for k in TaskKind::ALL {
            assert_eq!(TaskKind::parse(k.as_str()), Some(*k));
        }
        assert!(TaskKind::Goal.is_planning());
        assert!(!TaskKind::Code.is_planning());
    }
}
