//! Domain types and service interfaces shared by every cadre service.
//!
//! Nothing in this crate talks to a database, a model or a sandbox. It holds the
//! vocabulary (tasks, labels, roles, model messages) and the traits that the
//! replaceable backends implement.

pub mod label;
pub mod model;
pub mod money;
pub mod role;
pub mod task;

pub use label::Classification;
pub use model::{
    Message, ModelError, ModelProvider, ModelRequest, ModelResponse, ToolSpec, ToolUse, Usage,
};
pub use money::{micros_to_usd, usd_to_micros};
pub use role::{ClaimClause, ClaimRule, RoleConfig, Roles};
pub use task::{NewProject, NewTask, Project, ProjectStatus, Task, TaskKind, TaskState};
