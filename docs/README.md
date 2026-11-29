# Cadre Documentation

**Self-hosted Rust orchestration platform for persistent multi-agent Claude departments — built for regulated environments.**

`cadre` organizes agent swarms like an operating department: **managers** decompose goals into verifiable subtasks, **workers** execute in isolated sandboxes, and **reviewers** independently verify deliverables before anything closes or merges. Every budget cap, information barrier, taint lockout, restricted-entity check, approval hold, and append-only audit record is enforced in Rust code and Postgres triggers rather than prompts.

![cadre Control Room — Command Deck Overview](screenshots/overview.png)

![cadre Control Room — Research Matrix & Side-by-Side Citation Reader](screenshots/matrix.png)

## Documentation Index

| Guide | Audience | What you'll find |
| --- | --- | --- |
| [**Getting Started**](getting-started.md) | Everyone | Docker/Postgres setup, building from source, mock & code demos, Control Room walkthrough, live Claude API runs, eval suites, and troubleshooting |
| [**Multi-Asset Use Cases**](use-cases.md) | CIOs, PMs, Traders & CTOs | How Cadre turns financial enterprises agent-native across all 11 Vertical Packs (Equities, Quant, Prediction Markets, Commodities, Credit, Macro/FX, Vol, PE/VC, Real Estate, Crypto, Biotech/Litigation/ILS) |
| [**Architecture**](architecture.md) | Engineers & Architects | System topology, Postgres task board & `SKIP LOCKED` claims, durable step replay, context handoffs, and crate map |
| [**Platform Guide & Reference**](platform-guide.md) | Everyone | Document intelligence (layout ingestion, hybrid search, redlines, research matrix, citation reader), live pollers, ensembles and red team, batches, backtests, verified workbooks and memos, what-if and factor risk, margin and recon, delivery adapters and PRs, SSO, WORM export, pods, sandbox pool, policy engine, and known limits |
| [**Research, Coverage & Decisions**](research-and-decisions.md) | Research & Investment Teams | Entities and the supply-chain graph, sources, mechanically verified claims, the bitemporal metric store, EDGAR XBRL, triggers, theses with kill criteria, forecasts and calibration, the portfolio risk engine, and position proposals |
| [**Security & Compliance**](security-and-compliance.md) | Compliance, Risk & SecOps | Threat model, monotonic MNPI labels, brief & runtime taint lockouts, restricted-entity screening, SSRF & symlink defenses, Docker/gVisor sandboxing, OIDC SSO, Postgres RLS pods, OPA/Cedar policy hooks, and WORM audit logs |
| [**Roles, Tools & MCP**](roles-and-mcp.md) | Platform Engineers | Built-in role design (`manager`, `worker`, `reviewer`, `judge`, `red_team`), custom `CADRE_ROLES` JSON schema, built-in tool catalog, and integrating internal data sources via stdio MCP servers (`CADRE_MCP_CONFIG`) |
| [**Operations**](operations.md) | Platform & Compliance | Compose and Kubernetes deployment, Bedrock/Vertex providers, OIDC SSO, operators and roles, wall crossings, pods, the hash-chained audit log and S3/GCS WORM archive, metrics, backup and recovery |
| [**Control Room API, CLI & Config**](api-and-cli.md) | Operators & Integrators | Full HTTP JSON API reference with curl examples, CLI command & flag reference, authentication, and environment variable reference |
| [**Engineering Roadmap**](roadmap.md) | Contributors & CTOs | Unimplemented roadmap only: live-service verification, Fundamental/Multi-Manager workflows (Track A), Quant/Market-Making workflows (Track B), and Cross-Cutting platform & CISO hardening |

---

## Quick Navigation by Task

- **Spin up a local demo in 2 minutes:** [Getting Started — Quick Start](getting-started.md#quick-start)
- **Connect an internal data warehouse or CRM over MCP:** [Roles, Tools & MCP — MCP Servers](roles-and-mcp.md#mcp-servers-cadre_mcp_config)
- **Review information barriers, taint rules, and audit guarantees:** [Security & Compliance](security-and-compliance.md)
- **Automate project creation or wire external delivery from the `outbox` table:** [Control Room API, CLI & Config](api-and-cli.md)
- **Run a multi-thousand-agent load test or eval suite:** [Getting Started — Evals & Load Testing](getting-started.md#evals-and-load-testing)
