# Cadre Documentation

**Self-hosted Rust orchestration platform for persistent multi-agent Claude departments — built for regulated environments.**

`cadre` organizes agent swarms like an operating department: **managers** decompose goals into verifiable subtasks, **workers** execute in isolated sandboxes, and **reviewers** independently verify deliverables before anything closes or merges. Every budget cap, information barrier, taint lockout, restricted-entity check, approval hold, and append-only audit record is enforced in Rust code and Postgres triggers rather than prompts.

![cadre Control Room — Command Deck Overview](screenshots/overview.png)

## Documentation Index

| Guide | Audience | What you'll find |
| --- | --- | --- |
| [**Getting Started**](getting-started.md) | Everyone | Docker/Postgres setup, building from source, mock & code demos, Control Room walkthrough, live Claude API runs, eval suites, and troubleshooting |
| [**Architecture & Roadmap**](architecture.md) | Engineers & Architects | System topology, Postgres task board & `SKIP LOCKED` claims, durable step replay, context handoffs, crate map, and phased roadmap |
| [**Security & Compliance**](security-and-compliance.md) | Compliance, Risk & SecOps | Threat model, monotonic MNPI labels, brief & runtime taint lockouts, restricted-entity screening, SSRF & symlink defenses, Docker sandboxing, fail-closed approvals, and append-only audit logs |
| [**Roles, Tools & MCP**](roles-and-mcp.md) | Platform Engineers | Built-in role design, custom `CADRE_ROLES` JSON schema, built-in tool catalog, and integrating internal data sources via stdio MCP servers (`CADRE_MCP_CONFIG`) |
| [**Control Room API, CLI & Config**](api-and-cli.md) | Operators & Integrators | Full HTTP JSON API reference with curl examples, CLI command & flag reference, authentication (`CADRE_API_TOKEN`), and environment variable reference |

---

## Quick Navigation by Task

- **Spin up a local demo in 2 minutes:** [Getting Started — Quick Start](getting-started.md#quick-start)
- **Connect an internal data warehouse or CRM over MCP:** [Roles, Tools & MCP — MCP Servers](roles-and-mcp.md#mcp-servers-cadre_mcp_config)
- **Review information barriers, taint rules, and audit guarantees:** [Security & Compliance](security-and-compliance.md)
- **Automate project creation or wire external delivery from the `outbox` table:** [Control Room API, CLI & Config](api-and-cli.md)
- **Run a multi-thousand-agent load test or eval suite:** [Getting Started — Evals & Load Testing](getting-started.md#evals-and-load-testing)
