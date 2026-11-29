//! Domain types and service interfaces shared by every cadre service.
//!
//! Nothing in this crate talks to a database, a model or a sandbox. It holds the
//! vocabulary (tasks, labels, roles, model messages) and the traits that the
//! replaceable backends implement.

pub mod backtest;
pub mod coverage;
pub mod embed;
pub mod ensemble;
pub mod evidence;
pub mod factor;
pub mod forecast;
pub mod formula;
pub mod label;
pub mod layout;
pub mod margin;
pub mod mnpi;
pub mod model;
pub mod money;
pub mod multi_asset;
pub mod packs;
pub mod quant_guard;
pub mod redline;
pub mod risk;
pub mod role;
pub mod screen;
pub mod sheet;
pub mod task;
pub mod transcript;

pub use label::Classification;
pub use model::{
    Message, ModelError, ModelProvider, ModelRequest, ModelResponse, ToolSpec, ToolUse, Usage,
};
pub use money::{micros_to_usd, usd_to_micros};
pub use role::{ClaimClause, ClaimRule, RoleConfig, Roles};
pub use screen::{Screen, Term, TermKind};
pub use task::{NewProject, NewTask, Project, ProjectStatus, Task, TaskKind, TaskState};
