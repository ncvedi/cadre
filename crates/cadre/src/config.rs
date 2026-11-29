//! Build the service graph from environment variables.
//!
//! | Variable | Default | Meaning |
//! | --- | --- | --- |
//! | `DATABASE_URL` | `postgres://cadre:cadre@localhost:5432/cadre` | Postgres |
//! | `CADRE_DATA_DIR` | `./.cadre` | Workspaces and local state |
//! | `CADRE_MODEL` | `anthropic` if `ANTHROPIC_API_KEY` is set, else `mock` | Model provider(s), comma-separated in failover order: `anthropic`, `bedrock`, `vertex`, `mock` |
//! | `CADRE_MOCK_LATENCY_MS` | `50` | Mock model latency |
//! | `CADRE_SANDBOX` | `auto` (Docker if it answers, else local) | `docker` or `local` |
//! | `CADRE_ROLES` | built-in roles | JSON file of role configs |
//! | `CADRE_MCP_CONFIG` | none | JSON file of MCP servers |
//! | `CADRE_MAX_AGENTS` | `200` | Concurrent agents in this process |
//! | `CADRE_FETCH_ALLOWLIST` | none | Hosts `fetch_url` may reach |
//! | `CADRE_PRICES` | built-in table | JSON file of per-model prices (USD per million tokens) |

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Result};
use cadre_agent::{Deps, Settings};
use cadre_core::{ModelProvider, Roles};
use cadre_gateway::{
    AnthropicProvider, BedrockProvider, DockerSandbox, LocalSandbox, MockProvider, ModelGateway,
    OpenAiCompatProvider, Prices, SandboxProvider, ToolConfig, ToolGateway, VertexProvider,
    Workspaces,
};
use cadre_store::Store;

pub fn database_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://cadre:cadre@localhost:5432/cadre".into())
}

pub fn data_dir() -> PathBuf {
    std::env::var("CADRE_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(".cadre"))
}

#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub model: Option<String>,
    pub sandbox: Option<String>,
    pub mock_latency: Option<Duration>,
    pub settings: Option<Settings>,
    pub pool_size: Option<u32>,
}

pub async fn connect(pool_size: u32) -> Result<Store> {
    // Migrations run on an unscoped connection; the working pool may be
    // scoped to a pod (CADRE_POD) and a non-superuser role (CADRE_DB_ROLE).
    let pod = std::env::var("CADRE_POD").ok().filter(|s| !s.is_empty());
    let role = std::env::var("CADRE_DB_ROLE")
        .ok()
        .filter(|s| !s.is_empty());
    if pod.is_none() && role.is_none() {
        let store = Store::connect(&database_url(), pool_size).await?;
        store.migrate().await?;
        return Ok(store);
    }
    Store::connect(&database_url(), 1).await?.migrate().await?;
    Store::connect_pod(&database_url(), pool_size, pod.as_deref(), role.as_deref()).await
}

pub fn model_choice(o: &Overrides) -> String {
    o.model
        .clone()
        .or_else(|| std::env::var("CADRE_MODEL").ok())
        .unwrap_or_else(|| {
            if std::env::var("ANTHROPIC_API_KEY")
                .map(|k| !k.is_empty())
                .unwrap_or(false)
            {
                "anthropic".into()
            } else {
                "mock".into()
            }
        })
}

pub async fn docker_works() -> bool {
    let d = DockerSandbox::from_env();
    let out = tokio::process::Command::new(&d.docker)
        .args(["version", "--format", "{{.Server.Version}}"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    matches!(tokio::time::timeout(Duration::from_secs(5), out).await, Ok(Ok(s)) if s.success())
}

pub async fn sandbox_provider(o: &Overrides) -> Result<Arc<dyn SandboxProvider>> {
    let choice = o
        .sandbox
        .clone()
        .or_else(|| std::env::var("CADRE_SANDBOX").ok())
        .unwrap_or_else(|| "auto".into());
    Ok(match choice.as_str() {
        "docker" => Arc::new(DockerSandbox::from_env()),
        "local" => Arc::new(LocalSandbox),
        "docker-pool" => {
            let pool = Arc::new(cadre_gateway::PooledDocker::from_env());
            let warm = pool.clone();
            tokio::spawn(async move {
                if let Err(e) = warm.fill().await {
                    tracing::warn!(error = %e, "could not pre-warm the sandbox pool");
                }
            });
            pool
        }
        "auto" => {
            if docker_works().await {
                Arc::new(DockerSandbox::from_env())
            } else {
                tracing::warn!("Docker is not answering; using the local development sandbox");
                Arc::new(LocalSandbox)
            }
        }
        other => bail!("unknown CADRE_SANDBOX {other} (use docker, local or auto)"),
    })
}

pub async fn build(o: &Overrides) -> Result<Arc<Deps>> {
    let store = connect(o.pool_size.unwrap_or(40)).await?;

    let model = model_choice(o);
    let mut providers: Vec<Arc<dyn ModelProvider>> = vec![];
    for choice in model.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        match choice {
            "anthropic" => match AnthropicProvider::from_env() {
                Some(p) => providers.push(Arc::new(p)),
                None => bail!("CADRE_MODEL includes anthropic but ANTHROPIC_API_KEY is not set"),
            },
            "bedrock" => match BedrockProvider::from_env() {
                Some(p) => providers.push(Arc::new(p)),
                None => bail!("CADRE_MODEL includes bedrock but AWS_REGION or AWS_BEARER_TOKEN_BEDROCK is not set"),
            },
            "vertex" => match VertexProvider::from_env() {
                Some(p) => providers.push(Arc::new(p)),
                None => bail!("CADRE_MODEL includes vertex but CADRE_VERTEX_PROJECT is not set"),
            },
            "openai_compat" | "vllm" | "local" => match OpenAiCompatProvider::from_env()? {
                Some(p) => providers.push(Arc::new(p)),
                None => bail!(
                    "CADRE_MODEL includes {choice} but CADRE_OPENAI_BASE_URL is not set"
                ),
            },
            "mock" => {
                let ms = std::env::var("CADRE_MOCK_LATENCY_MS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(50);
                providers.push(Arc::new(MockProvider::new(
                    o.mock_latency.unwrap_or(Duration::from_millis(ms)),
                )));
            }
            other => bail!("unknown model provider {other} (use anthropic, bedrock, vertex or mock)"),
        }
    }
    if providers.is_empty() {
        bail!("no model provider configured");
    }
    let mut prices = Prices::defaults();
    if let Ok(path) = std::env::var("CADRE_PRICES") {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| anyhow::anyhow!("could not read CADRE_PRICES {path}: {e}"))?;
        prices = prices.with_overrides_json(&text)?;
    }
    let models = ModelGateway::new(providers, prices).with_concurrency(
        std::env::var("CADRE_MODEL_CONCURRENCY")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(256),
    );

    let roles = match std::env::var("CADRE_ROLES") {
        Ok(path) => match Roles::from_json_file(path.as_ref()) {
            Ok(r) => r,
            Err(e) => bail!("could not load roles from {path}: {e}"),
        },
        Err(_) => Roles::defaults(),
    };

    for role in roles.roles.values() {
        for m in std::iter::once(&role.model).chain(role.escalation_model.iter()) {
            if !models.prices().knows(m) {
                tracing::warn!(role = %role.name, model = %m,
                    "no price for this model; spend is metered at the conservative fallback price (set CADRE_PRICES)");
            }
        }
    }

    let mut tools = ToolGateway::builtin();
    if let Ok(path) = std::env::var("CADRE_MCP_CONFIG") {
        let configs = cadre_gateway::mcp::load_config(path.as_ref())?;
        for t in cadre_gateway::mcp::connect_all(configs).await? {
            tools.register(t);
        }
    }

    let mut settings = o.settings.clone().unwrap_or_default();
    if let Some(n) = std::env::var("CADRE_MAX_AGENTS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        settings.global_max_agents = n;
    }

    let data = data_dir();
    tokio::fs::create_dir_all(&data).await?;
    let data = tokio::fs::canonicalize(&data).await?;
    Ok(Arc::new(Deps {
        store,
        models,
        tools,
        sandboxes: sandbox_provider(o).await?,
        workspaces: Workspaces::new(data.join("workspaces")),
        roles,
        tool_config: ToolConfig::from_env(),
        settings,
    }))
}
