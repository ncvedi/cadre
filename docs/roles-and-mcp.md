# Roles, Tools & MCP Integration

[← Docs Index](README.md) · [Security & Compliance](security-and-compliance.md) · [API & CLI →](api-and-cli.md)

Every agent behavior in `cadre` — which tasks it claims, which model and reasoning effort it uses, what tools it can see, and its data clearance — is driven by configuration rather than hardcoded logic.

---

## Built-in Roles

Inspect the active role configuration at any time:

```bash
cadre roles
```

| Role | Primary Model | Escalation Model | Effort | Max Steps | Clearance | Sandbox | Claims |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `manager` | `claude-sonnet-5-5` | `claude-opus-5-5` | `medium` | 40 | `confidential` | No | `goal`/`workstream` (`ready`, `changes_needed`); any `escalated` task |
| `worker` | `claude-sonnet-5-5` | `claude-opus-5-5` | `medium` | 60 | `confidential` | Yes | `code`, `analysis`, `document`, `action` (`ready`, `changes_needed`) |
| `reviewer` | `claude-opus-5-5` | — | `high` | 30 | `confidential` | Yes | Any task in `in_review` whose automated checks passed (`require_checks: true`) |
| `judge` | `claude-opus-5-5` | — | `high` | 40 | `confidential` | Yes | `synthesis` tasks for Best-of-N ensembles (`ready`, `changes_needed`) |
| `red_team` | `claude-sonnet-5-5` | `claude-opus-5-5` | `high` | 50 | `confidential` | Yes | `red_team` adversarial reviews opened automatically on high-confidence theses & trade proposals |
| `librarian` | `claude-sonnet-5-5` | `claude-opus-5-5` | `medium` | 40 | `confidential` | No | Curates institutional memory, deduplicates entity aliases/edges, and maintains document section indexes |
| `auditor` | `claude-opus-5-5` | — | `high` | 35 | `restricted` | No | Continuous read-only compliance & provenance sampling (rule forensics, covenant traps, lookahead audits) |

### Automatic Model Escalation & Dispatch Priority
- **Model escalation:** If a task reaches **3 attempts** or **2 failed review rounds**, the runtime automatically switches the claiming role to its `escalation_model`.
- **Dispatch order:** Defaults to `["reviewer", "manager", "judge", "red_team", "worker"]` so reviews, ensemble reconciliations, and adversarial checks run ahead of new worker fan-out.

---

## Customizing Roles (`CADRE_ROLES`)

Point `CADRE_ROLES` at a JSON file matching the `Roles` schema (dump the defaults with `cadre roles > roles.json` to start from a working template):

```json
{
  "dispatch_order": ["reviewer", "manager", "quant_worker", "worker"],
  "roles": {
    "quant_worker": {
      "name": "quant_worker",
      "model": "claude-sonnet-5-5",
      "escalation_model": "claude-opus-5-5",
      "effort": "high",
      "max_tokens": 16000,
      "prompt": "You are a quantitative research engineer. Reproduce all factor numbers with Python tests.",
      "tools": [
        "get_task",
        "update_progress",
        "read_file",
        "write_file",
        "list_files",
        "run_command",
        "memory_search",
        "memory_write",
        "ask",
        "block_on",
        "escalate",
        "submit_for_review",
        "mcp__warehouse__*"
      ],
      "max_steps": 60,
      "clearance": "restricted",
      "claims": {
        "clauses": [
          { "state": "ready", "kinds": ["analysis", "code"] },
          { "state": "changes_needed", "kinds": ["analysis", "code"] }
        ],
        "require_checks": false
      },
      "uses_sandbox": true
    }
  }
}
```

### Role Configuration Fields

| Field | Type | Description |
| --- | --- | --- |
| `name` | `string` | Unique role identifier |
| `model` | `string` | Default model ID passed to the `ModelProvider` |
| `escalation_model` | `string \| null` | Stronger model used after repeated retries/rejections |
| `effort` | `string \| null` | Reasoning effort (`low`, `medium`, `high`) sent in `output_config.effort` |
| `max_tokens` | `u32` | Maximum output tokens per model turn |
| `prompt` | `string` | Role system prompt (appended with `COMMON_RULES`) |
| `tools` | `string[]` | Exact tool names or trailing-wildcard prefixes (e.g. `mcp__warehouse__*`) |
| `max_steps` | `u32` | Max model turns before the session writes a handoff note and exits cleanly |
| `clearance` | `Classification` | Maximum data label the role may read (`public`, `internal`, `confidential`, `restricted`) |
| `claims.clauses` | `{state, kinds[]}[]` | `(TaskState, TaskKind[])` pairs this role may claim (`kinds: []` matches all kinds) |
| `claims.require_checks` | `bool` | Require automated test checks to have passed before claiming (used by reviewers) |
| `uses_sandbox` | `bool` | Provision an isolated workspace/container for this role |

---

## Built-in Tool Catalog

Every tool invocation passes through `ToolGateway` for role allowlisting, restricted-name screening, label/taint tracking, approval holds, and audit logging.

| Category | Tool | Description |
| --- | --- | --- |
| **Board** | `get_task` | Fetch full metadata, acceptance criteria, and status of a task |
| | `list_tasks` | List project tasks visible within the agent's clearance |
| | `update_progress` | Post a concise progress note to the task timeline |
| | `create_subtask` | Create a child task with nested budget, kind, dependencies, and acceptance criteria |
| | `wait_for_subtasks` | Park a manager task in `blocked` until all child subtasks finish |
| | `submit_for_review` | Submit work with summary and evidence; transitions task to `in_review` (or triggers automated checks) |
| | `block_on` | Declare task dependencies and pause until they complete |
| | `escalate` | Escalate a task to a manager or human with reason |
| | `ask` | Post a structured question to a channel |
| **Review** | `approve` | Independently approve a task in `in_review` (moves to `done`, `merge_queue`, or `awaiting_human`) |
| | `request_changes` | Send a task back to `changes_needed` with actionable notes |
| **Planning** | `update_spec` | Publish a new version of the project's Authoritative Spec |
| | `resolve_escalation` | Retry an escalated task with revised guidance or cancel it |
| | `request_spawn` | File a spawn request for additional role capacity (governed by orchestrator caps/budgets) |
| **Memory & Comms** | `memory_search` | Search project institutional memory filtered by clearance |
| | `memory_write` | Persist typed decisions, conventions, known issues, or notes with provenance |
| | `send_message` | Post to `#managers` or `#project` channels |
| **Workspace** | `read_file` | Read a file inside the task's canonicalized worktree |
| | `write_file` | Write a file inside the task's canonicalized worktree |
| | `list_files` | List files in the task workspace |
| | `run_command` | Execute a command inside the isolated Docker (or local macOS) sandbox |
| **External** | `fetch_url` | HTTPS GET against `CADRE_FETCH_ALLOWLIST`; wraps output in `<untrusted>` and taints the session |
| | `post_external_message` | Always held for human approval; blocked for tainted sessions; approved payloads queue to `outbox` |
| **Research** | `find_entity`, `upsert_entity`, `link_entities`, `graph_neighbors` | Entities with identifiers and aliases; the typed, sourced supply-chain graph |
| | `add_source`, `search_sources`, `read_source`, `read_table` | Store layout-preserved PDFs/HTML/transcripts, hybrid `pgvector`+FTS search, read sources and parsed tables |
| | `list_sections`, `read_section`, `search_within_source` | TOC-level section navigation & targeted phrase search inside 150–400 page filings and indentures without blowing context |
| | `record_claim`, `search_claims` | Quoted (page/cell/speaker-attributed), clause-span, structured-feed, or derived claims, verified mechanically on record |
| | `compare_filings`, `fill_matrix_cell` | Deterministic section-by-section redlines (12 domain profiles); bind verified claims into Research Matrix cells |
| | `query_metric` | Bitemporal metric & tensor curve history as of a date (clamped automatically for point-in-time backtest tasks) |
| | `run_python` | Python in the network-less sandbox; scripts kept under `analysis/` |
| | `edgar_lookup`, `edgar_filings`, `edgar_fetch_filing`, `edgar_xbrl_facts` | SEC EDGAR (layout-aware fetch with auto-redlining; screened against restricted list; refused in backtest mode) |
| **Multi-Asset & Quant** | `audit_prediction_rule`, `solve_market_arb`, `size_kelly_book` | Prediction-market `rule_lawyer` ambiguity forensics, combinatorial LP arbitrage, and correlated fractional Kelly sizing |
| | `verify_sd_balance`, `scan_covenants`, `lint_lookahead` | Physical commodity S&D balance conservation, credit LME covenant trap scanner, and Python/SQL static lookahead linter |
| **Coverage & Ensembles** | `create_thesis`, `update_thesis`, `add_thesis_evidence` | Theses with kill criteria; audited confidence and status changes |
| | `create_subtasks` | Fan one template out over up to 200 items within budget |
| | `ensemble_report` | Mechanical comparison of Best-of-N member claims (agreements, disagreements, unique findings) for `judge` synthesis |
| **Deliverables & Decisions** | `build_workbook`, `patch_workbook`, `export_memo` | Formula-verified `.xlsx` models & template-preserving cell patching with diffs and Provenance sheet; IC memos in HTML, `.docx`, `.pptx`, MD, Typst |
| | `make_forecast` | Numeric (point + 80% interval) or binary forecasts, scored against first-published values and market CLV/Excess-Brier |
| | `risk_report` | The book's risk pack (exposures, margin-call drawdown, stress scenarios, liquidity) |
| | `propose_position` | Computes risk impact and 13D/13G compliance flags, then files an approval; only a person's approval queues the order |

Analysis and document submissions are refused unless every claim is verified and every figure in the summary is backed by one (see [Research & Decisions](research-and-decisions.md), [Multi-Asset Use Cases](use-cases.md), and the [Platform Guide](platform-guide.md)).

### Turnkey Python MCP Adapter Pack (`examples/mcp/`)

Ready-to-run, stdlib-only Python MCP servers ship in [`examples/mcp/`](https://github.com/ncvedi/cadre/tree/main/examples/mcp):
- `market_data.py` — `quote`, `daily_bars`, `fundamentals` (Polygon, FMP, FactSet/Bloomberg HTTP bridge, or offline fixture)
- `warehouse.py` — read-only `SELECT`/`WITH` queries over SQLite, DuckDB, Snowflake, or BigQuery
- `prime_broker.py` — `list_files`, `positions`, `cash`, `margin` from prime-broker drop directories
- `prediction_markets.py` — `list_markets`, `resolution_rules`, `orderbook` (Polymarket Gamma/CLOB, Kalshi, or offline fixture)
- `commodities.py` — `forward_curve`, `inventory_report`, `facility_outages`, `ais_chokepoint_queues`
- `credit_macro.py` — `vintage_series`, `central_bank_statement`, `covenant_excerpt`
- `crypto_onchain.py` — `funding_and_basis`, `token_unlocks`, `governance_proposal`

Enable all three with `CADRE_MCP_CONFIG=examples/mcp/mcp.example.json`.

---

## MCP Servers (`CADRE_MCP_CONFIG`)

`cadre` includes a built-in stdio MCP client (newline-delimited JSON-RPC 2.0, protocol `2025-06-18`) so you can expose internal databases, filing stores, market-data APIs, or ticketing systems without modifying Rust code.

Each server's tools are registered in `ToolGateway` as:

```
mcp__<server_name>__<tool_name>
```

Roles opt in explicitly via exact tool names or wildcards (`mcp__warehouse__*`).

### Configuration Schema

Set `CADRE_MCP_CONFIG=/path/to/mcp.json`:

```json
[
  {
    "name": "warehouse",
    "command": "/usr/local/bin/warehouse-mcp",
    "args": ["--read-only"],
    "label": "confidential",
    "untrusted": false,
    "external": false
  },
  {
    "name": "filings",
    "command": "npx",
    "args": ["-y", "@firm/edgar-mcp"],
    "label": "public",
    "untrusted": true,
    "external": false
  },
  {
    "name": "slack_egress",
    "command": "/usr/local/bin/slack-mcp",
    "args": [],
    "label": "internal",
    "untrusted": false,
    "external": true
  }
]
```

### MCP Security Attributes

| Field | Default | Security Behavior |
| --- | --- | --- |
| `name` | *(required)* | Namespace prefix (`mcp__<name>__<tool>`) |
| `command` / `args` | *(required)* / `[]` | Executable and arguments spawned over stdio (`kill_on_drop`) |
| `label` | `internal` | Classification of returned data; reading raises the calling session's `max_label` monotonically |
| `untrusted` | `false` | When `true`, wraps tool output in `<untrusted>` tags and permanently taints the session |
| `external` | `false` | When `true`, tool calls are blocked for tainted sessions, screened against `restricted_names`, and always held in `approvals` for human sign-off |

All MCP tool calls are subject to a 120-second request timeout, restricted-entity argument screening, and full payload auditing in `events`.
