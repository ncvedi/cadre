# cadre

**The self-hosted operating system for turning financial enterprises into agent-native firms. Persistent, governed agent workforces across 11 asset classes — where every number is proved in Rust and every compliance wall is enforced in Postgres.**

[![CI](https://img.shields.io/badge/CI-GitHub%20Actions-2088FF?logo=githubactions&logoColor=white)](.github/workflows/ci.yml)
[![Website](https://img.shields.io/badge/website-live-5b8cff)](https://ncvedi.github.io/cadre/)
[![Docs](https://img.shields.io/badge/docs-mdBook-d4a853)](https://ncvedi.github.io/cadre/docs/)
[![Rust](https://img.shields.io/badge/rust-1.87%2B-orange?logo=rust)](Cargo.toml)
[![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)

`cadre` runs coordinated swarms of Claude agents on long-horizon research, analysis, and software projects. Agents operate with strict separation of duties — **managers** plan and decompose goals, **workers** execute in isolated sandboxes, and **reviewers** independently verify deliverables before anything closes. A Postgres task board is the single source of truth, and Rust gateways enforce budgets, data-classification labels, untrusted-input taint tracking, restricted-entity screening, human approval gates, and an append-only audit log in code rather than prompts.

### What a research desk gets

- **Every number is checked mechanically — down to the page, table cell, or speaker.** Analysis deliverables are refused unless each figure is a verified claim:
  - PDF, HTML, and transcript ingestion preserves pages, table cells (`page 2, table 1, row 1`), footnotes, and speaker turns;
  - the quote is found in the stored source, and the number is found in the quote (allowing for units, scale and rounding);
  - derived figures and `.xlsx` workbook outputs are recomputed in Rust (hardcoded Excel outputs are rejected; a Provenance sheet is embedded automatically).
- **Document intelligence & Research Matrix.**
  - Hybrid Postgres FTS + `pgvector` Reciprocal Rank Fusion search (synonym-aware offline `cadre-hash-v2` or neural Voyage embeddings).
  - Deterministic section-by-section 10-Q/10-K redlines with materiality scoring that automatically emit `filing_redline` signals.
  - **Research Matrix (`#/matrix`)** fans out one worker per `(row, column)` cell with verified claims clicking straight into the **side-by-side Citation Reader**.
- **A world model with time built in.** Entities, a typed supply-chain graph, layout-indexed sources, and a **bitemporal metric store**. As-of queries and walk-forward backtests never see the future, and SEC XBRL facts load point-in-time.
- **Always-on coverage, ensembles & red team.**
  - Built-in EDGAR (`8-K`, `10-Q`, `10-K`, `13D/13G`, `Form 4`), price/volume, and prime-broker pollers plus a turnkey Python MCP adapter pack (`examples/mcp/`).
  - **Best-of-N ensembles + Judge** (mechanical disagreement table across independent models/workers), an automatic adversarial **`red_team`** role, half-price **Anthropic Message Batches** sweeps, session failure-mode taxonomy, and A/B eval comparison.
- **Theses with kill criteria, forecasts & deliverables.**
  - Breached kill criteria put the thesis at risk, open an Opus review, and page the team.
  - Dated forecasts and walk-forward backtests score against first-published values (Brier, interval coverage, P&L/Sharpe).
  - Export IC memos with clickable citations to **Word (`.docx`)**, **PowerPoint (`.pptx`)**, **HTML**, **Markdown**, or **Typst**, and deliver via **Slack approval cards**, **SMTP**, **Linear**, **Jira**, **FIX 4.4**, or **GitHub/GitLab PRs**.
- **Portfolio & factor risk.**
  - Interactive **What-If trade sizing**, Ledoit-Wolf shrunk-covariance **Factor & VaR/CVaR risk**, **Reg-T vs. portfolio margin** with liquidity haircuts, **prime-broker CSV reconciliation**, AI-infrastructure options stress scenarios, and 13D/13G-checked position proposals.
- **Enterprise controls.**
  - **OIDC SSO** (PKCE + JWKS + group-to-role/clearance mapping + 15-minute JWTs), per-person tokens, and audited wall crossings.
  - **Multi-pod Postgres Row-Level Security (RLS)**, entity-expanded restricted screening, MNPI ingestion flags, quarantined-reader taint, and fail-closed **OPA / Cedar / local-rules** policy hooks.
  - Hash-chained audit log exported write-once (SEC Rule 204-2) to **S3 Object Lock / GCS** with optional **RFC 3161 timestamps**, plus a **warm Docker sandbox pool** with **gVisor / Kata** runtime support, Bedrock/Vertex residency, Kubernetes manifests, and Prometheus metrics.

See the [Platform Guide & Reference](docs/platform-guide.md), [Research, Coverage & Decisions](docs/research-and-decisions.md), and [Operations](docs/operations.md). Seed a demo desk with `./examples/research-showcase.sh` against a running server.

<p align="center">
  <img src="docs/screenshots/overview.png" alt="cadre Control Room — Command Deck Overview" width="100%">
</p>

<details>
<summary><strong>More Control Room views (Research Matrix &amp; Citation Reader, Documents &amp; Redlines, Factor Risk &amp; What-If, Research &amp; Theses, Hierarchy Board)</strong></summary>

<p align="center">
  <img src="docs/screenshots/matrix.png" alt="cadre Control Room — Research Matrix and Side-by-Side Citation Reader" width="100%">
</p>

<p align="center">
  <img src="docs/screenshots/documents.png" alt="cadre Control Room — Hybrid Search, Deliverables & Filing Redlines" width="100%">
</p>

<p align="center">
  <img src="docs/screenshots/risk-analytics.png" alt="cadre Control Room — Live What-If Sizing, Factor & VaR Risk, Margin & Prime-Broker Reconciliation" width="100%">
</p>

<p align="center">
  <img src="docs/screenshots/research.png" alt="cadre Control Room — Theses, Kill Criteria & Verified Claims" width="100%">
</p>

<p align="center">
  <img src="docs/screenshots/risk.png" alt="cadre Control Room — Portfolio Risk, Margin Drawdown & Stress Scenarios" width="100%">
</p>

<p align="center">
  <img src="docs/screenshots/board-tree.png" alt="cadre Control Room — Task Hierarchy Tree Table" width="100%">
</p>

</details>

---

## Documentation

Browse the **[Cadre Website](https://ncvedi.github.io/cadre/)** and hosted documentation at **[ncvedi.github.io/cadre/docs](https://ncvedi.github.io/cadre/docs/)**, or read the Markdown source in [`docs/`](docs/README.md):

| Guide | Topics |
| --- | --- |
| [**Getting Started**](docs/getting-started.md) | Docker/Postgres setup, demos, Control Room walkthrough, live Claude API, evals, load testing, troubleshooting |
| [**Architecture**](docs/architecture.md) | Design principles, system topology, crate layout, durable execution, and platform status |
| [**Platform Guide & Reference**](docs/platform-guide.md) | Document intelligence, Research Matrix, hybrid search, redlines, live pollers, ensembles, red team, backtests, `.xlsx`/IC memos, factor risk, SSO, RLS pods, OPA/Cedar, WORM, and known limits |
| [**Research, Coverage & Decisions**](docs/research-and-decisions.md) | Entities, sources, verified claims, bitemporal metrics, EDGAR, triggers, theses, forecasts, risk, proposals |
| [**Security & Compliance**](docs/security-and-compliance.md) | Threat model, MNPI labels, taint lockouts, restricted-entity screening, SSRF/symlink defenses, sandboxes, OIDC SSO, RLS pods, OPA/Cedar, WORM audit |
| [**Roles, Tools & MCP**](docs/roles-and-mcp.md) | Custom `CADRE_ROLES` JSON schema, built-in tool catalog, turnkey Python MCP pack (`examples/mcp/`) |
| [**Operations**](docs/operations.md) | Compose/Kubernetes, Bedrock/Vertex, SSO/operators, wall crossings, pods, audit chain, metrics, backups |
| [**Control Room API, CLI & Config**](docs/api-and-cli.md) | Full HTTP API reference with examples, CLI reference, authentication, and all `CADRE_*` env vars |
| [**Engineering Roadmap**](docs/roadmap.md) | Implementation status, harness engineering methodology, and remaining live-verification milestones |

## Contents

- [Quick start](#quick-start)
- [Architecture](#architecture)
- [Control Room UI & API](#control-room-ui--api)
- [Security & compliance model](#security--compliance-model)
- [Using real Claude models](#using-real-claude-models)
- [Configuration](#configuration)
- [Code layout](#code-layout)
- [Development & load testing](#development--load-testing)
- [Status & roadmap](#status--roadmap)
- [License](#license)

---

## Quick start

Requirements: **Rust 1.80+**, **Docker** (for Postgres and container sandboxes), and **git**.

1. **Start Postgres** (or point `DATABASE_URL` at your own Postgres 14+ instance — `cadre` applies migrations automatically on startup):

   ```bash
   docker compose up -d
   ```

2. **Build**:

   ```bash
   cargo build --release
   ```

3. **Run an end-to-end swarm with the mock model** (zero tokens spent). A manager decomposes a goal into workstreams/subtasks, workers execute them, reviewers verify them, and gate checks print at the end:

   ```bash
   ./target/release/cadre demo
   ```

   Or run the **code scenario** (isolated git worktrees, automated test gating before review, and serialized rebase-and-test merge queue onto `main`):

   ```bash
   ./target/release/cadre demo --code
   ```

4. **Launch the Control Room** and seed realistic demo projects:

   ```bash
   ./target/release/cadre serve
   # In a second terminal:
   ./examples/showcase.sh http://127.0.0.1:7878
   ./examples/research-showcase.sh http://127.0.0.1:7878   # theses, graph, metrics, a book
   ```

   Open [http://127.0.0.1:7878](http://127.0.0.1:7878).

The examples below write `cadre` for `./target/release/cadre`.

---

## Architecture

```
 people ──► Control Room: Web UI · JSON API · CLI
                         │
                         ▼
             Task Board (Postgres) ◄──── Orchestrator (deterministic Rust loop:
               ▲            │            enforces caps & budgets, reaps expired
     report    │            │ claim      leases, runs checks & merge queue)
               │            ▼
        Managers · Workers · Reviewers   (durable, replayable agent loops)
                         │
                         ▼
   Model Gateway · Tool Gateway (policy, labels, taint, approvals) · Sandboxes
                         │
                         ▼
   Claude API · MCP servers · Git worktrees · Append-only audit log
```

- **The board is the source of truth.** Agents are disposable; tasks and their full audit history are not. Claims are atomic (`FOR UPDATE SKIP LOCKED`) with heartbeat-renewed leases. If an agent crashes or stalls, its lease expires and the task returns to the board with the last handoff note.
- **Durable execution & clean context handoffs.** Every model response and tool result is checkpointed to Postgres before the next step runs. On process restart, sessions replay from stored steps without re-executing side effects. When context fills, an agent writes a structured handoff summary and continues in a fresh session from the handoff, task record, versioned project spec, and relevant memory — never from a bloated transcript.
- **No free-form worker chat.** Workers coordinate through task dependencies and deliverables on the board. Channels (`#managers`, `#project`) exist for managers and human operators, and workers request clarification via structured `ask` calls.

See [docs/architecture.md](docs/architecture.md) for the full system design.

### Task lifecycle

```
created ─► ready ─► working ─► in_review ─► done
             ▲         │            │
             │         ├─► blocked ─┘ (unblocks automatically when dependencies finish)
             │         │
             └─────────┴── changes_needed ◄── review or automated checks fail
```

Additional governance states: `merge_queue` (rebased + re-tested before fast-forward), `awaiting_human` (high-stakes sign-off or manager escalation), `awaiting_approval` (held external/high-risk tool call), `escalated` (manager triage), and `cancelled`. **Nothing reaches `done` without passing independent review.**

### Roles

Roles are data-driven (prompt, tool allowlist, primary & escalation models, step cap, clearance, and claim rules). Inspect defaults with `cadre roles` or override with `CADRE_ROLES=/path/to/roles.json`.

| Role | Model (escalation) | Claims | Core tools |
| --- | --- | --- | --- |
| `manager` | `claude-sonnet-5-5` (`claude-opus-5-5`) | `goal` and `workstream` tasks; any `escalated` task | `create_subtask`, `create_subtasks`, `wait_for_subtasks`, `update_spec`, `resolve_escalation`, `request_spawn` |
| `worker` | `claude-sonnet-5-5` (`claude-opus-5-5`) | `code`, `analysis`, `document`, `action` tasks | file/sandbox tools, `run_python`, EDGAR, `read_table`, `compare_filings`, `fill_matrix_cell`, `build_workbook`, `export_memo`, `submit_for_review` |
| `reviewer` | `claude-opus-5-5` | tasks in `in_review` whose automated checks passed | `read_file`, `run_command`, `read_table`, `compare_filings`, `approve`, `request_changes` |
| `judge` | `claude-opus-5-5` | `synthesis` tasks for Best-of-N ensembles | `ensemble_report`, `read_source`, `read_table`, `record_claim`, `submit_for_review` |
| `red_team` | `claude-sonnet-5-5` (`claude-opus-5-5`) | adversarial `red_team` tasks on confident theses & trade proposals | `search_sources`, `compare_filings`, `record_claim`, `add_thesis_evidence`, EDGAR, `submit_for_review` |

Tasks automatically escalate to the stronger model after 3 attempts or 2 failed review rounds. Managers never spawn agents directly — they submit a `request_spawn` record that the orchestrator evaluates against project concurrency caps and budgets.

---

## Control Room UI & API

`cadre serve` serves an embedded, zero-build institutional Control Room UI alongside a full JSON API:

- **Portfolio, Risk & What-If (`#/portfolio`, `#/risk`, `#/overview`):** Live telemetry ticker (`Swarm`, `Budget`, `Accepted`), KPI strip, spend vs. budget cap, throughput charts, live activity stream, interactive **What-If trade sizing**, Ledoit-Wolf **Factor & VaR/CVaR risk**, **Reg-T vs. portfolio margin**, **prime-broker reconciliation**, and emergency kill switch.
- **Research Matrix & Citation Reader (`#/matrix`, `#/research`, `#/documents`):** Parallel cross-document extraction grid where every cell is a verified claim opening a **side-by-side Citation Reader** scrolled to the exact highlighted page/table-cell/speaker span; **Hybrid `pgvector` + FTS search**; deterministic **10-Q/10-K filing redlines**; theses with kill criteria; IC memo exports (`.docx`/`.pptx`/HTML/MD/Typst) and downloadable formula-verified `.xlsx` workbooks.
- **Task Board & Inbox (`#/board`, `#/inbox`):** Switchable **Kanban** and **Hierarchy Tree Table** (`Goal → Workstream → Subtask`), plus unified queue for held external tool calls, position proposals, escalations, and reviewer spot checks (`sample_rate`).
- **Compliance & Information Barriers (`#/compliance`):** Live restricted-entity list editor, blocked-call counters, approved external outbox ledger, per-session clearance / max-label / taint matrix, and manager spawn governance log.
- **Channels, Agents & Replay (`#/channels`, `#/agents`):** Live operator/manager channels (`#managers`, `#project`, worker `ask` threads) and filterable session ledger with a slide-over **Durable Step Replay** drawer.
- **Audit Log & Memory (`#/audit`, `#/memory`):** Searchable, classification-filtered append-only audit log with **CSV** and **JSONL** export, plus versioned Authoritative Project Spec editor and typed institutional memory.
- **Authentication & Enterprise SSO:** Native **OIDC SSO** (PKCE + JWKS + group-to-role mapping + 15-minute JWTs), per-person SHA-256 operator tokens, or legacy `CADRE_API_TOKEN` bearer auth.

### CLI commands

| Command | Purpose |
| --- | --- |
| `cadre serve [--bind ADDR]` | Run orchestrator and Control Room server |
| `cadre migrate` | Apply database migrations |
| `cadre project create\|list\|pause\|resume\|kill` | Manage projects and engage/release kill switch |
| `cadre task add\|list\|show\|cancel\|decide\|resolve` | Manage tasks, inspect history, decide escalations |
| `cadre approvals list\|approve\|reject` | Inspect and decide held external/high-risk tool calls |
| `cadre samples list\|decide` | Record human spot-check verdicts on accepted tasks |
| `cadre metrics <project>` | Cost per accepted & confirmed task, spend by role/model, cache hit rate |
| `cadre events <project> [--limit N]` | Query the append-only audit log |
| `cadre roles` | Print active role definitions |
| `cadre demo [--code] [--agents N] [--items N] [--real]` | Run end-to-end scenario with gate checks |
| `cadre eval --suite FILE [--model mock\|anthropic]` | Run an evaluation suite ([`examples/eval-smoke.json`](examples/eval-smoke.json)) |
| `cadre loadtest [--agents N] [--tasks N] [--latency-ms N]` | Benchmark orchestrator & Postgres throughput |
| `cadre operator add\|list\|disable\|enable` | Per-person tokens, roles and clearances |
| `cadre wall cross\|end\|list` | Wall crossings (per person, per project, audited) |
| `cadre audit verify\|seal` | Hash-chained audit log |
| `cadre signal KIND --entity REF --payload JSON` | Fire matching triggers |
| `cadre brief <project>` | Morning brief: theses, alerts, new verified figures, what waits on people |
| `cadre risk [book]` · `cadre calibration` | Risk pack · forecast calibration by role and model |
| `cadre edgar-backfill NVDA MU ...` | Load SEC XBRL facts point-in-time into the metric store |
| `cadre docs ingest\|search\|redline\|matrix-*` | Layout-aware document ingestion, hybrid search, filing redlines, and Research Matrix |
| `cadre live poll\|ensemble\|red-team\|sweep\|backtest\|taxonomy\|compare` | Pollers, Best-of-N ensembles, red team, Message Batches sweeps, walk-forward backtests, and harness diagnostics |
| `cadre deliver workbook\|memo\|whatif\|factor\|margin\|recon\|pr-settings` | Formula-verified `.xlsx`, IC memos, what-if/factor/margin/recon, and GitHub/GitLab PR automation |
| `cadre pod create\|assign\|list` · `cadre worm export\|list` | Multi-pod Postgres RLS isolation · S3 Object Lock / GCS WORM audit archival |

### HTTP API endpoints

All `/api/*` routes (except `GET /api/auth`) require `Authorization: Bearer <token>` when `CADRE_API_TOKEN` is set, and attribute operator actions via `x-cadre-user`.

| Method & Path | Purpose |
| --- | --- |
| `GET /api/auth` | Check whether token auth is required and valid |
| `GET /api/status`, `GET /api/overview` | Runtime status and firmwide portfolio summary |
| `GET`, `POST /api/projects` | List or create projects |
| `GET /api/projects/{id}` | Project detail |
| `POST /api/projects/{id}/status` | Set `active`, `paused`, or `killed` |
| `POST /api/projects/{id}/limits` | Update `budget_usd` and `max_agents` (audited) |
| `POST /api/projects/{id}/spec` | Publish next version of authoritative project spec |
| `POST /api/projects/{id}/restricted` | Update project restricted-entity list (audited) |
| `GET`, `POST /api/projects/{id}/tasks` | List or create tasks |
| `GET /api/projects/{id}/metrics`, `/series` | Cost attribution, confirmed rates, time series |
| `GET /api/projects/{id}/events` | Append-only audit log (`limit`, `kind`, `task`, `after`) |
| `GET /api/projects/{id}/agents` | Sessions with clearance, max label, and taint |
| `GET /api/projects/{id}/memory` | Project institutional memory |
| `GET`, `POST /api/projects/{id}/messages` | Read channels or post operator directive |
| `GET /api/projects/{id}/outbox` | Approved external outbox ledger |
| `GET /api/projects/{id}/spawns` | Manager spawn request governance log |
| `GET /api/tasks/{id}` | Task detail, subtasks, dependencies, and timeline |
| `POST /api/tasks/{id}/decide`, `/resolve`, `/cancel` | Human decisions, escalation triage, cancellation |
| `GET /api/approvals`, `POST /api/approvals/{id}` | List and approve/reject held tool calls |
| `GET /api/samples`, `POST /api/samples/{task}` | List and decide reviewer spot checks |
| `GET /api/agents/{id}/steps`, `POST /api/agents/{id}/stop` | Step-by-step durable replay and graceful stop |
| Research, coverage, decisions, institutional | Entities, edges, metrics, sources, claims, signals, triggers, theses, digests, forecasts, calibration, routes, books, risk, scenarios, operators, wall crossings, audit verify, `/metrics`: see [the API reference](docs/api-and-cli.md#research-substrate) |

---

## Security & compliance model

Policy is enforced in Rust gateways and Postgres triggers, never delegated to prompt instructions:

- **Least privilege & MCP mediation:** Each role sees only its allowlisted tools. External MCP servers (`CADRE_MCP_CONFIG`) register as `mcp__<server>__<tool>` and pass through the exact same policy, restricted-entity, taint, label, and audit checks (see [`crates/cadre-gateway/src/mcp.rs`](crates/cadre-gateway/src/mcp.rs)).
- **Monotonic data classification (`public` → `internal` → `confidential` → `restricted`):** Tasks, memory, messages, events, and agent sessions carry labels. Reading higher-classified content — including via initial briefs and handoffs — monotonically raises the session's label, and all subsequent writes inherit that label.
- **Untrusted-input taint & egress lockout:** `fetch_url`, untrusted MCP tools, and tainted memory (including memory injected into a task brief) wrap content in `<untrusted>` tags and permanently taint the session. Tainted sessions are blocked in code from invoking external egress tools.
- **Restricted-entity screening:** Every external, web, and MCP tool argument is screened case-insensitively against the project's restricted list; matches are blocked immediately and audited at `restricted` classification.
- **Hardened egress & workspace sandboxing:**
  - `fetch_url` validates URLs via strict `url::Url` parsing (`https` only, rejects embedded userinfo/credentials and raw IP literals, exact/subdomain allowlist matching) and re-validates every HTTP redirect hop (max 5).
  - Workspace path resolution canonicalizes the root and deepest existing ancestor, blocking both traversal (`..`) and symlink write escapes outside the task worktree.
  - Docker sandboxes run each session with `--network=none`, `--cap-drop=ALL`, `--security-opt=no-new-privileges`, capped memory/CPU/PIDs, and non-root ownership. (macOS local development fallback uses `sandbox-exec` with no network and workspace-only writes.)
- **Human approval gates (fail-closed):** External sends and high-risk tools pause in `awaiting_approval`. Timeouts never auto-approve — they escalate to a human. Approved external sends write to the `outbox` table for downstream delivery adapters.
- **Nested transactional budgets:** Spend rolls up atomically from subtask → parent → project in one transaction before every model call. Agents receive a wrap-up nudge at 80% and tasks escalate at 100%.
- **Append-only audit trail:** A Postgres trigger blocks `UPDATE`, `DELETE`, and `TRUNCATE` on the `events` table.
- **Reviewer calibration:** Projects randomly sample accepted tasks (`sample_rate`, default 10%) for human spot checks and report **cost per confirmed accepted task**, preventing lenient reviewers from gaming metrics.

---

## Using real Claude models

Set `ANTHROPIC_API_KEY` to switch from the mock provider to the Anthropic Messages API (`anthropic-version: 2026-10-21`). Override explicitly with `CADRE_MODEL=anthropic|mock`. Start with a small project budget cap when testing live runs.

```bash
export ANTHROPIC_API_KEY=sk-ant-...
./target/release/cadre demo --real
```

The model gateway supports prompt caching on system prompts and conversation prefixes, per-role reasoning effort (`output_config.effort`) with round-tripped thinking blocks, optional refusal fallbacks (`CADRE_REFUSAL_FALLBACK=1`), retry with backoff honoring `retry-after`, pre-call nested budget enforcement, and micro-dollar cost metering. Pricing tables live in [`crates/cadre-gateway/src/model/mod.rs`](crates/cadre-gateway/src/model/mod.rs).

---

## Configuration

| Variable | Default | Description |
| --- | --- | --- |
| `DATABASE_URL` | `postgres://cadre:cadre@localhost:5432/cadre` | Postgres connection string |
| `CADRE_DATA_DIR` | `./.cadre` | Task worktrees and local runtime state |
| `CADRE_BIND` | `127.0.0.1:7878` | Control Room bind address |
| `CADRE_API_TOKEN` | none | Require `Authorization: Bearer <token>` on `/api/*` |
| `CADRE_MODEL` | `anthropic` if key set, else `mock` | Model provider (`anthropic` or `mock`) |
| `ANTHROPIC_API_KEY` | none | Anthropic API key |
| `ANTHROPIC_BASE_URL` | `https://api.anthropic.com` | Anthropic Messages API base URL |
| `CADRE_REFUSAL_FALLBACK` | `1` | Enable server-side refusal fallback header |
| `CADRE_MODEL_CONCURRENCY` | `256` | Max concurrent in-flight calls per model |
| `CADRE_MOCK_LATENCY_MS` | `50` | Simulated latency for the mock provider |
| `CADRE_SANDBOX` | `auto` | `docker`, `local`, or `auto` |
| `CADRE_SANDBOX_IMAGE` | `alpine:3.20` | Container image for Docker sandboxes |
| `CADRE_SANDBOX_MEMORY` | `1g` | Memory cap per container |
| `CADRE_SANDBOX_CPUS` | `1` | CPU cap per container |
| `CADRE_MAX_AGENTS` | `200` | Global concurrent agent cap per process |
| `CADRE_ROLES` | built-in | Path to custom role config JSON |
| `CADRE_MCP_CONFIG` | none | Path to MCP server config JSON |
| `CADRE_FETCH_ALLOWLIST` | none | Comma-separated HTTPS host allowlist for `fetch_url` |
| `CADRE_APPROVAL_TTL_SECS` | `86400` | Approval timeout before task escalates |
| `CADRE_OPERATOR` | `$USER` | Default CLI operator name for audit logs |
| `CADRE_TEST_ADMIN_URL` | `postgres://cadre:cadre@localhost:5432/postgres` | Postgres admin URL for integration test DBs |
| `CADRE_SEC_USER_AGENT` | none | Enables the EDGAR tools (the SEC requires a name and contact) |
| `CADRE_OUTBOX_WEBHOOKS` | none | Destination → webhook URL map for outbox delivery |
| `CADRE_AUDIT_SINK_DIR` | none | Write-once JSONL copies of sealed audit events |
| `CADRE_PRICES` | built-in | Per-model price overrides |

Bedrock, Vertex and the remaining variables are in [the configuration reference](docs/api-and-cli.md#environment-variables).

---

## Code layout

| Crate | Responsibility |
| --- | --- |
| [`crates/cadre-core`](crates/cadre-core) | Domain types: tasks/states, classifications, roles, micro-dollar accounting, model wire types, `ModelProvider` trait |
| [`crates/cadre-store`](crates/cadre-store) | Postgres persistence: task board, append-only event log, durable steps, memory, channels, outbox, approvals, spawns, spot checks, metrics, migrations |
| [`crates/cadre-gateway`](crates/cadre-gateway) | Model gateway (Anthropic HTTP & mock), tool gateway & built-in tools, MCP client, Docker/local sandboxes, git worktrees |
| [`crates/cadre-agent`](crates/cadre-agent) | Durable agent loop, briefs & handoffs, orchestrator, automated check runner, serialized merge queue, approval executor |
| [`crates/cadre`](crates/cadre) | CLI binary, Control Room Axum server & embedded UI, demo scenarios, eval runner, load tester |

---

## Development & load testing

### Running tests

Integration tests spin up isolated throwaway databases against real Postgres and clean them up automatically:

```bash
docker compose up -d
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Test coverage includes exclusive claims under contention, lease expiry, append-only audit triggers, nested budgets, full manager/worker/reviewer flows, review rework, human approvals & outbox, taint propagation (both runtime and via initial briefs), restricted-entity blocking, SSRF & redirect validation, symlink write-escape prevention, constant-time bearer auth, crash recovery/replay, and the git merge queue.

Set `CADRE_TEST_DOCKER=1` to also run the live Docker isolation tests.

### Load testing

`cadre loadtest` benchmarks the orchestrator, database contention, and model gateway concurrency using mock agents and a no-op sandbox (debug build on Apple Silicon + local Postgres):

| Agents | Tasks | Mock latency | Elapsed | Throughput |
| --- | --- | --- | --- | --- |
| 1,000 | 3,000 | 300 ms | 29 s | 103 tasks/s · 517 model calls/s |
| 5,000 | 10,000 | 2 s | 399 s | 25 tasks/s · 126 model calls/s |

The 5,000-agent run is bounded by the default 256 in-flight model-call semaphore (`256 / 2s = 128 calls/s`), confirming Postgres and the orchestrator loop are not the bottleneck.

---

## Status & roadmap

**Built and verified (mock model, real Postgres 19, 174 Rust + 2 Python SDK/MCP tests):**
- **Multi-asset core engine & 11 Vertical Packs** ([Multi-Asset Use Cases](docs/use-cases.md)): generalized multi-asset `positions` & tensor bitemporal `metric_points` (`dims JSONB`, `actual`/`house`/`consensus`/`whisper`), 12-profile semantic redlining (`compare_with_profile`), clause-span & structured-feed verifiers, 7 built-in roles (adding `librarian` and `auditor`), `cadre pack list|show|enable`, OPA/policy-bounded execution envelopes, catalyst calendar, prompt canary versioning, SSE live streaming (`/api/projects/{id}/stream`), interactive mid-flight agent steering (`/api/agents/{id}/steer`), and 4 new multi-asset MCP adapters (`prediction_markets.py`, `commodities.py`, `credit_macro.py`, `crypto_onchain.py`) + zero-dependency `cadre-py` SDK (`sdk/python/`) + Helm/Terraform air-gapped deployment scaffolding (`deploy/helm/`, `deploy/terraform/`)
- **Domain deterministic engines (`cadre-core::multi_asset`, `cadre-core::quant_guard`):** Prediction-market rule forensics (`rule_lawyer` ambiguity scorer), market-relative CLV & Excess-Brier calibration, combinatorial LP arbitrage solver, correlated fractional Kelly sizing; Commodities S&D conservation check, forward-curve & crack/crush/spark spread models, physical–paper recon & SPAN variation-margin squeeze; Credit LME covenant trap scanner (J.Crew/Serta/Chewy/double-dip), EV recovery waterfalls, DV01/CS01/JTD & FX CIP basis; Higher-order Black-Scholes Greeks (`vanna`/`volga`/`charm`/`speed`/`zomma`) & calendar/butterfly no-arb vol-surface verifier; PE/VC DPI-TVPI pacing, Real Estate refi-wall stress, Crypto perp-basis/liquidation/depeg, Biotech rNPV, Cat-Bond layer loss; 3-statement accounting gate, forensic short screen, pod drawdown ladders; Quant Global Trial Registry (DSR/PBO/FDR), atomic Holdout Data Vault, Python/SQL static lookahead linter, TCA capacity, and tail-latency/PCAP replay gates
- **Air-gapped inference & TOC navigation:** OpenAI-compatible private/local `ModelProvider` (`vLLM`/`SGLang`/`TensorRT-LLM`/`LiteLLM`) with `CADRE_AIRGAP=1` egress self-test, TOC/section-targeted document tools (`list_sections`, `read_section`, `search_within_source`), `patch_workbook`, in-process pure-Rust RFC 3161 `.tsr` verification, and revamped Agent-Native Financial Enterprise website (`site/`) with interactive 11-asset-class `#use-cases` showcase & desk configurator
- Document intelligence, live data, deliverables & enterprise controls ([Platform Guide](docs/platform-guide.md)): layout-preserving PDF/HTML/transcript ingestion with cell- and speaker-level citations, hybrid `pgvector` + full-text search, filing redlines, the Research Matrix and side-by-side Citation Reader; EDGAR and price pollers, a turnkey Python MCP adapter pack, Best-of-N ensembles with a Judge, the `red_team` role, Message Batches sweeps, walk-forward backtests and point-in-time fencing, session failure taxonomy and A/B eval comparison; formula-verified `.xlsx` models, IC memo export, live What-If sizing, factor and covariance risk, Reg-T and portfolio margin, PB reconciliation, Slack/SMTP/Linear/Jira/FIX delivery and GitHub/GitLab PRs; OIDC SSO with short-lived JWTs, S3 Object Lock / GCS WORM export with RFC 3161 timestamps, multi-pod Postgres row-level security, a warm sandbox pool with gVisor/Kata, and a fail-closed OPA/Cedar/rules policy hook
- Research substrate: entities and graph, sources, mechanically verified claims, citation-gated submissions, bitemporal metric store, EDGAR XBRL point-in-time loading, quarantined-reader taint
- Coverage: signals, triggers and schedules, LISTEN/NOTIFY dispatch, theses with kill criteria, the change digest, webhook delivery, fan-out
- Decisions: forecast ledger and calibration, model routing (upfront for high-stakes work, plus person-set routes), portfolio risk engine, approval-gated position proposals with 13D/13G checks
- Institutional: operators with roles and clearances, wall crossings, cross-process agent caps, entity-expanded restricted screening, MNPI detection, a hash-chained audit log with a WORM sink, Bedrock/Vertex providers, Kubernetes manifests, Prometheus metrics, exact token accounting
- Core task board, durable agent loop, context handoffs, and crash replay in Postgres
- Manager / worker / reviewer roles with automatic model escalation and spawn governance
- Model gateway (Anthropic Messages API client + mock provider), Tool gateway, MCP client, Docker & macOS sandboxes, and git worktree merge queue
- Security & compliance controls: monotonic labels, brief/runtime taint lockouts, restricted-entity screening, hardened `fetch_url` SSRF + redirect filtering, ancestor-canonicalized workspace isolation, nested budgets, human approval gates, spot-check calibration, and append-only audit log
- Institutional Control Room web UI, full JSON API, CLI, eval runner, and 5,000-agent mock load test

**Planned (see [docs/roadmap.md](docs/roadmap.md)):**
- **Live verification & core hardening:** Recorded live Anthropic/Bedrock/Vertex benchmarks on real SEC 10-Ks/10-Qs, TOC/section-targeted reading, live verification of external cloud/SaaS integrations (IdPs, S3/GCS, Slack, GitHub/GitLab, Voyage, Message Batches, RFC 3161 CMS verify, real gVisor/Kata), and live agent-mode backtests
- **Fundamental & multi-manager workflows:** Template-preserving `.xlsx` patching + LibreOffice parity + Excel add-in, Vision/OCR bounding-box citations for scanned PDFs & charts, <60s 4:05 PM Earnings War Room, first-class `actual`/`house`/`consensus` series, ambient email/SharePoint ingestion, multi-hop supply-chain propagation, forensic accounting screen, and pod drawdown-stop ladders
- **Quant & market-making workflows:** OS-isolated Holdout Data Vault + Global Trial Registry (DSR/PBO/FDR) + static lookahead linter, SLURM/Ray/K8s compute backends + Parquet/ClickHouse/kdb+ mounts, tail-latency & PCAP/ITCH replay PR gates, Mercurial/Phabricator support, and exchange protocol/fee-schedule diff automation
- **Multi-asset core & pluggable Vertical Packs:** Generalized multi-asset instruments, tensor bitemporal `metric_points` (`dims JSONB`), pluggable `RiskModel`/`MarginModel`/redline profiles, expanded mechanical claim verifiers, `cadre pack`, and OPA/Cedar pre-authorized execution envelopes
- **Prediction markets, commodities & all other asset classes:** Prediction-market rule forensics (`rule_lawyer`/UMA), superforecasting CLV/Excess-Brier ensembles, combinatorial LP arb & correlated Kelly sizing; commodities physical S&D graph/workbooks, EIA/USDA/AIS/ECMWF/ISO-RTO feeders, curves/basis/crack/spark spreads, CTRM recon, SPAN margin & CFTC/OFAC guardrails; Credit/Distressed LME covenant matrices & recovery waterfalls; Rates/Macro/FX; Volatility & Derivatives; PE/VC VDR diligence, Real Estate leases, Crypto/DeFi, and Biotech/Litigation/ILS packs
- **Website Use-Cases showcase (`site/`) & CISO/platform plane:** Interactive SaaS-style `#use-cases` asset-class tailoring showcase and desk configurator on `site/`, plus air-gapped OpenAI-compatible `vLLM`/`SGLang` provider, `cadre-py` Jupyter/Marimo SDK, live SSE streaming & mid-flight steering, time-travel debugger, native SAML 2.0 + SCIM 2.0, CMEK/Vault encryption, OTel/SIEM forwarders, and Helm/Terraform/SBOM air-gapped bundles

---

## License

MIT License — see [LICENSE](LICENSE).

*`cadre` is an independent open-source project and is not affiliated with or endorsed by any investment firm or model provider.*
