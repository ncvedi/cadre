//! The gateways: nothing in the swarm reaches a model, a tool, the firm's data
//! or a computer except through this crate. This is where permissions, labels,
//! approvals, budgets and the audit trail are enforced.

pub mod ingest;
pub mod mcp;
pub mod memo;
pub mod model;
pub mod office;
pub mod pdf;
pub mod policy;
pub mod sandbox;
pub mod tools;

pub use model::{
    anthropic::AnthropicProvider,
    mock::MockProvider,
    openai_compat::{validate_airgap_endpoint, OpenAiCompatProvider},
    platforms::{BedrockProvider, VertexProvider},
    Completion, GatewayError, ModelGateway, Prices,
};
pub use sandbox::{
    DockerSandbox, ExecOutput, LocalSandbox, PooledDocker, Sandbox, SandboxProvider, Workspaces,
};
pub use tools::{AgentCtx, Tool, ToolConfig, ToolCx, ToolGateway, ToolOutput, TurnEnd};
