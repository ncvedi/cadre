//! Minimal MCP client over stdio (newline-delimited JSON-RPC 2.0).
//!
//! Each configured MCP server's tools are registered in the tool gateway as
//! `mcp__<server>__<tool>`, so they pass through the same policy, labels,
//! approvals and audit log as built-in tools. Roles opt in by listing a tool
//! name or a wildcard such as `mcp__warehouse__*`.
//!
//! Config (`CADRE_MCP_CONFIG`, a JSON file):
//! ```json
//! [{"name": "warehouse", "command": "warehouse-mcp", "args": [],
//!   "label": "confidential", "untrusted": false, "external": false}]
//! ```

use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use cadre_core::{Classification, ToolSpec};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

use crate::tools::{Tool, ToolCx, ToolOutput};

pub const PROTOCOL_VERSION: &str = "2025-06-18";

#[derive(Debug, Clone, Deserialize)]
pub struct McpServerConfig {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Classification of data this server returns.
    #[serde(default)]
    pub label: Classification,
    /// Its output is untrusted (web, inbound email, third-party documents).
    #[serde(default)]
    pub untrusted: bool,
    /// Its tools send data outside the firm (always held for approval).
    #[serde(default)]
    pub external: bool,
}

pub fn load_config(path: &Path) -> Result<Vec<McpServerConfig>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(serde_json::from_str(&text)?)
}

struct Io {
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    _child: Child,
}

pub struct McpServer {
    pub config: McpServerConfig,
    io: Mutex<Io>,
    next_id: AtomicU64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct McpToolInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "inputSchema", default)]
    pub input_schema: Value,
}

impl McpServer {
    pub async fn spawn(config: McpServerConfig) -> Result<Arc<Self>> {
        let mut child = Command::new(&config.command)
            .args(&config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("starting MCP server {}", config.name))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = BufReader::new(child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?);
        let server = Arc::new(McpServer {
            config,
            io: Mutex::new(Io {
                stdin,
                stdout,
                _child: child,
            }),
            next_id: AtomicU64::new(1),
        });
        server
            .request(
                "initialize",
                json!({"protocolVersion": PROTOCOL_VERSION, "capabilities": {}, "clientInfo": {"name": "cadre", "version": env!("CARGO_PKG_VERSION")}}),
            )
            .await?;
        server
            .notify("notifications/initialized", json!({}))
            .await?;
        Ok(server)
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let mut io = self.io.lock().await;
        let line = json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string() + "\n";
        io.stdin.write_all(line.as_bytes()).await?;
        io.stdin.flush().await?;
        Ok(())
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut io = self.io.lock().await;
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
            .to_string()
            + "\n";
        io.stdin.write_all(line.as_bytes()).await?;
        io.stdin.flush().await?;
        let read = async {
            loop {
                let mut buf = String::new();
                if io.stdout.read_line(&mut buf).await? == 0 {
                    bail!("MCP server {} closed its output", self.config.name);
                }
                let Ok(msg) = serde_json::from_str::<Value>(buf.trim()) else {
                    continue;
                };
                if msg.get("id").and_then(Value::as_u64) != Some(id) {
                    continue; // a notification or another response
                }
                if let Some(err) = msg.get("error") {
                    bail!("MCP error from {}: {err}", self.config.name);
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
        };
        tokio::time::timeout(Duration::from_secs(120), read)
            .await
            .map_err(|_| anyhow!("MCP server {} timed out", self.config.name))?
    }

    pub async fn list_tools(&self) -> Result<Vec<McpToolInfo>> {
        let result = self.request("tools/list", json!({})).await?;
        Ok(serde_json::from_value(
            result.get("tools").cloned().unwrap_or(json!([])),
        )?)
    }

    pub async fn call_tool(&self, name: &str, args: Value) -> Result<(String, bool)> {
        let result = self
            .request("tools/call", json!({"name": name, "arguments": args}))
            .await?;
        let text = result
            .get("content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .map(|b| match b.get("text").and_then(Value::as_str) {
                        Some(t) => t.to_string(),
                        None => b.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let is_error = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok((text, is_error))
    }
}

pub struct McpTool {
    server: Arc<McpServer>,
    info: McpToolInfo,
}

#[async_trait]
impl Tool for McpTool {
    fn spec(&self) -> ToolSpec {
        let schema = if self.info.input_schema.is_object() {
            self.info.input_schema.clone()
        } else {
            json!({"type": "object"})
        };
        ToolSpec {
            name: format!("mcp__{}__{}", self.server.config.name, self.info.name),
            description: self.info.description.clone(),
            input_schema: schema,
        }
    }
    fn external(&self) -> bool {
        self.server.config.external
    }
    fn checks_restricted(&self) -> bool {
        true
    }
    async fn call(&self, _cx: &ToolCx<'_>, input: Value) -> Result<ToolOutput> {
        let (text, is_error) = self.server.call_tool(&self.info.name, input).await?;
        let mut out = if is_error {
            ToolOutput::err(text)
        } else {
            ToolOutput::ok(text)
        };
        out = out.with_label(self.server.config.label);
        if self.server.config.untrusted {
            out = out.untrusted(format!("mcp:{}", self.server.config.name));
        }
        Ok(out)
    }
}

/// Start every configured server and return its tools, ready to register.
pub async fn connect_all(configs: Vec<McpServerConfig>) -> Result<Vec<Arc<dyn Tool>>> {
    let mut tools: Vec<Arc<dyn Tool>> = vec![];
    for cfg in configs {
        let server = McpServer::spawn(cfg).await?;
        for info in server.list_tools().await? {
            tools.push(Arc::new(McpTool {
                server: server.clone(),
                info,
            }));
        }
    }
    Ok(tools)
}
