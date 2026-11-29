# Control Room API, CLI & Configuration Reference

[← Docs Index](README.md) · [Roles & MCP](roles-and-mcp.md)

---

## HTTP JSON API

`cadre serve` binds the Control Room web UI (`/`) and JSON API (`/api/*`) to `127.0.0.1:7878` by default (`CADRE_BIND`).

### Authentication & Audit Attribution

- **Bearer auth:** If `CADRE_API_TOKEN` is set, every `/api/*` request (except `GET /api/auth`) must include:
  ```
  Authorization: Bearer <CADRE_API_TOKEN>
  ```
  Validation uses constant-time comparison and returns `401 Unauthorized` on mismatch.
- **Operator attribution:** Pass `x-cadre-user: <handle>` on mutating requests (e.g. `x-cadre-user: m.wang`). Recorded as `human:<handle>` in the append-only `events` table.

### Endpoints

#### System & Portfolio

| Method & Path | Description |
| --- | --- |
| `GET /api/auth` | Returns `{"auth_required", "mode": "operators"\|"shared_token"\|"none", "authenticated", "operator"}` (exempt from 401) |
| `GET /metrics` | Prometheus text: agents, tasks by state, spend, approvals, claims, forecasts, outbox, unsealed audit events, restricted blocks |
| `GET /api/status` | Runtime status: running agents count, model provider, sandbox mode, version |
| `GET /api/overview` | Firmwide portfolio rollup across all projects (metrics + running agent counts) |

#### Projects & Governance

| Method & Path | Request Body / Query | Description |
| --- | --- | --- |
| `GET /api/projects` | — | List all projects |
| `POST /api/projects` | `{"name", "goal", "spec", "budget_usd", "max_agents", "max_agents_cap", "repo_path", "base_branch", "test_command", "sample_rate", "restricted_names": []}` | Create a project |
| `GET /api/projects/{id}` | — | Get project details |
| `POST /api/projects/{id}/status` | `{"status": "active" \| "paused" \| "killed"}` | Pause, resume, or engage kill switch |
| `POST /api/projects/{id}/limits` | `{"budget_usd": 250.0, "max_agents": 12}` | Update budget ceiling & concurrency cap (audited) |
| `POST /api/projects/{id}/spec` | `{"spec": "Markdown spec text..."}` | Publish next version of authoritative project spec |
| `POST /api/projects/{id}/restricted` | `{"restricted_names": ["Halvorsen Devices"]}` | Replace restricted-entity screening list (audited) |
| `GET /api/projects/{id}/metrics` | — | Cost per accepted/confirmed task, cache hit rate, spend by role & model |
| `GET /api/projects/{id}/series` | — | Time-bucketed spend, model call, and completion series for charts |
| `GET /api/projects/{id}/events` | `?limit=100&kind=...&task=<uuid>&after=<id>` | Query append-only audit log |
| `GET /api/projects/{id}/agents` | — | List agent sessions with clearance, `max_label`, and `tainted` status |
| `GET /api/projects/{id}/memory` | — | List project institutional memory entries |
| `GET /api/projects/{id}/messages` | — | List channel messages (`#managers`, `#project`, `ask`) |
| `POST /api/projects/{id}/messages` | `{"channel": "managers", "body": "...", "task_id": null}` | Post an operator message to a channel |
| `GET /api/projects/{id}/outbox` | — | List approved external messages queued for delivery |
| `GET /api/projects/{id}/spawns` | — | List manager spawn requests and orchestrator decisions |

#### Tasks, Approvals, Samples & Replay

| Method & Path | Request Body | Description |
| --- | --- | --- |
| `GET /api/projects/{id}/tasks` | — | List all tasks in a project |
| `POST /api/projects/{id}/tasks` | `{"title", "goal", "acceptance", "kind", "priority", "budget_usd", "parent_id", "depends_on": [], "high_stakes": false, "classification": "internal"}` | Create a task |
| `GET /api/tasks/{id}` | — | Task detail, child subtasks, dependencies, and event history |
| `POST /api/tasks/{id}/decide` | `{"approve": true, "notes": "..."}` | Decide a task in `awaiting_human` |
| `POST /api/tasks/{id}/resolve` | `{"retry": true, "note": "..."}` | Retry or cancel a task in `escalated` |
| `POST /api/tasks/{id}/cancel` | — | Cancel a task (escalates dependents) |
| `GET /api/approvals` | — | List pending held tool calls across projects |
| `POST /api/approvals/{id}` | `{"approve": true}` | Approve (executes or queues to outbox) or reject a held tool call |
| `GET /api/samples` | — | List accepted tasks pending human spot check |
| `POST /api/samples/{task_id}` | `{"agree": true, "notes": "..."}` | Record a human spot-check verdict |
| `GET /api/agents/{id}/steps` | — | Return every checkpointed step for durable session replay |
| `POST /api/agents/{id}/stop` | — | Request graceful stop of one agent at its next step |

#### Research substrate

| Method & Path | Request Body / Query | Description |
| --- | --- | --- |
| `GET /api/entities` | `?q=` | Search entities by name, ticker or alias (all entities without `q`) |
| `POST /api/entities` | `{"kind", "name", "ticker", "cik", "isin", "aliases": [], "parent_id"}` | Create or merge an entity |
| `GET /api/entities/{id}` | — | Entity, recorded metrics, and its upstream and downstream graph (two hops) |
| `GET /api/entities/{id}/metrics/{metric}` | `?as_of=RFC3339` | Bitemporal series as knowable at `as_of` |
| `POST /api/edges` | `{"src", "dst", "kind", "weight", "source_id"}` | Add a typed edge (entity references by id, ticker or name) |
| `POST /api/metrics` | `{"entity", "metric", "period_end", "value", "unit", "valid_at"}` | Feed an observation; thesis criteria watching it are re-checked at once |
| `GET`, `POST /api/projects/{id}/sources` | `?q=` / `{"kind", "title", "content", "url", "entity", "published_at", "classification", "untrusted"}` | Search or add documents (MNPI detection on add) |
| `GET /api/sources/{id}` | — | A stored document (clearance-checked) |
| `GET /api/projects/{id}/claims` | `?q=` | Claims with verification status |
| `GET /api/tasks/{id}/claims` | — | Claims a task recorded |

#### Coverage

| Method & Path | Request Body / Query | Description |
| --- | --- | --- |
| `POST /api/signals` | `{"kind", "entity", "payload", "source"}` | Inbound event; matching triggers create tasks |
| `GET`, `POST /api/projects/{id}/triggers` | `{"name", "signal_kind", "filter", "template", "cooldown_secs", "schedule_secs"}` | List or create triggers |
| `POST /api/triggers/{id}` | `{"enabled": false}` | Enable or disable a trigger |
| `GET`, `POST /api/projects/{id}/theses` | `{"title", "statement", "mechanism", "positions", "premortem", "confidence", "criteria": [...]}` | List or create theses with KPIs and kill criteria |
| `GET`, `POST /api/theses/{id}` | `{"confidence", "status", "note"}` | Read or update a thesis (audited) |
| `POST /api/theses/{id}/evaluate` | — | Re-check its criteria now |
| `GET /api/projects/{id}/changes` | `?since_hours=24` | The morning digest |

#### Decisions & risk

| Method & Path | Request Body / Query | Description |
| --- | --- | --- |
| `GET /api/projects/{id}/forecasts` | `?status=open\|resolved` | Forecast ledger |
| `GET /api/calibration` | `?project=` | Calibration by role and model |
| `GET`, `POST /api/routes` | `{"role", "task_kind", "model", "reason"}` | Model routes chosen from calibration |
| `GET`, `POST /api/books` | `{"name", "nav", "settings"}` | Books and risk settings (margin rates, participation, limits) |
| `POST /api/books/{name}/positions` | `[{"instrument", "quantity", "price", "beta", "adv", "themes", "option_type", "delta", "gamma", "vega", ...}]` | Replace a book's positions |
| `GET /api/books/{name}/risk` | — | Risk pack (JSON and rendered text) |
| `GET`, `POST /api/scenarios` | `{"name", "description", "shocks": {"market", "themes": {...}, "vol"}}` | Stress scenarios (built-in AI-infrastructure set when none are stored) |

#### Institutional controls & enterprise

| Method & Path | Request Body / Query | Description |
| --- | --- | --- |
| `GET /auth/oidc/login`, `POST /auth/refresh` | OIDC PKCE flow / HttpOnly refresh cookie | SSO sign-in (Okta, Entra, Google, Auth0, Keycloak) and 15-minute JWT renewal |
| `GET`, `POST /api/operators` | `{"name", "role", "clearance"}` | List or create operators (admin); the token is returned once |
| `POST /api/operators/{name}/active` | `{"enabled": false}` | Disable or re-enable an operator |
| `GET`, `POST /api/wall-crossings` | `?project=` / `{"operator", "project_id", "reason"}` | List or record wall crossings (compliance) |
| `POST /api/wall-crossings/{id}/end` | — | End a crossing |
| `GET /api/audit/verify`, `GET /api/audit/exports` | — | Recompute the audit hash chain; list WORM S3/GCS/dir archive batches |
| `GET`, `POST /api/pods`, `POST /api/pods/{name}/assign` | `{"name", "max_agents"}` / `{"project_id"}` | Create Postgres RLS pods and assign projects |

#### Document intelligence, live harness & deliverables

| Method & Path | Purpose |
| --- | --- |
| `POST /api/projects/{id}/documents`, `GET /api/sources/{id}/segments?page=` | Layout-preserving PDF/HTML/transcript ingestion and page/table-cell/speaker segments |
| `GET /api/projects/{id}/search?q=`, `POST /api/embeddings/backfill` | Hybrid FTS + `pgvector` Reciprocal Rank Fusion search and embedding backfill |
| `POST /api/redlines`, `GET /api/redlines[/{id}]` | Deterministic section-by-section 10-Q/10-K redlines and materiality scores |
| `POST/GET /api/projects/{id}/matrices`, `GET /api/matrices/{id}`, `POST /api/matrices/{id}/run`, `GET /api/claims/{id}/citation` | Research Matrix fan-out and side-by-side Citation Reader payload |
| `GET /api/pollers`, `POST/GET /api/projects/{id}/ensembles`, `GET /api/ensembles/{id}`, `GET/POST /api/projects/{id}/red-team` | Poller status, Best-of-N ensembles with Judge, and automated Red Team runs |
| `POST /api/projects/{id}/sweeps`, `GET /api/batches[/{id}]`, `POST /api/backtests`, `GET /api/backtests/{id}`, `GET /api/projects/{id}/taxonomy` | Message Batches sweeps, walk-forward point-in-time backtests, failure-mode taxonomy |
| `POST /api/projects/{id}/workbooks`, `GET /api/projects/{id}/artifacts`, `GET /api/artifacts/{id}`, `GET /api/theses/{id}/export?format=` | Formula-verified `.xlsx` workbooks, downloadable artifacts, IC memo export (`html`/`docx`/`pptx`/`md`/`typst`) |
| `POST /api/books/{name}/whatif`, `GET /api/books/{name}/factor-risk`, `GET /api/books/{name}/margin`, `POST/GET /api/books/{name}/recon` | Live What-If sizing, Ledoit-Wolf factor/VaR risk, Reg-T vs. portfolio margin, prime-broker reconciliation |
| `GET/POST /api/projects/{id}/pr-settings`, `GET /api/projects/{id}/prs`, `POST /slack/interactions` | GitHub/GitLab PR merge-queue settings & status; signed Slack Approve/Reject callbacks |

See the [Platform Guide & Reference](platform-guide.md) for payload examples and full configuration variables. Write permissions by role are listed in [Operations](operations.md#operators-roles-and-clearances).

### Example API Calls

```bash
# Create a project with restricted entities
curl -s -X POST http://127.0.0.1:7878/api/projects \
  -H 'content-type: application/json' \
  -H 'x-cadre-user: pm-desk' \
  -d '{
    "name": "Q4 Semis Coverage",
    "goal": "Refresh post-earnings fair-value models",
    "budget_usd": 200,
    "max_agents": 10,
    "restricted_names": ["Halvorsen Devices"]
  }'

# Update authoritative project spec
curl -s -X POST http://127.0.0.1:7878/api/projects/<project-id>/spec \
  -H 'content-type: application/json' \
  -H 'x-cadre-user: pm-desk' \
  -d '{"spec": "Reconcile all revenue and GM lines to the latest 10-Q."}'
```

---

## CLI Reference

Every CLI action records the operator from `CADRE_OPERATOR`, falling back to `$USER`.

```
cadre migrate
cadre serve [--bind 127.0.0.1:7878]

cadre project create --name NAME [--goal GOAL] [--spec SPEC]
                     [--budget-usd 20] [--max-agents 5] [--max-agents-cap 20]
                     [--repo PATH] [--base main] [--test-cmd CMD]
                     [--sample-rate 0.1] [--restricted NAME]...
cadre project list
cadre project pause <project-id>
cadre project resume <project-id>
cadre project kill <project-id>

cadre task add --project <project-id> --title TITLE --goal GOAL
               [--acceptance TEXT] [--kind goal|workstream|code|analysis|document|action]
               [--priority 0] [--budget-usd 2.0] [--parent <task-id>]
               [--depends-on <task-id>]... [--high-stakes]
               [--classification public|internal|confidential|restricted]
cadre task list <project-id> [--state STATE]
cadre task show <task-id>
cadre task decide <task-id> (--approve | --reject) [--notes TEXT]
cadre task resolve <task-id> (--retry | --cancel) [--note TEXT]
cadre task cancel <task-id>

cadre approvals list
cadre approvals approve <approval-id>
cadre approvals reject <approval-id>

cadre samples list
cadre samples decide <task-id> (--agree | --disagree) [--notes TEXT]

cadre metrics <project-id>
cadre events <project-id> [--limit 50]
cadre roles

cadre demo [--code] [--agents N] [--items N] [--real]
cadre eval --suite FILE [--model mock|anthropic] [--report bench/run.json]
cadre loadtest [--agents N] [--tasks N] [--latency-ms N]

cadre operator add NAME --role viewer|analyst|pm|compliance|admin [--clearance confidential]
cadre operator list | disable NAME | enable NAME
cadre wall cross OPERATOR --project <id> --reason TEXT
cadre wall end <crossing-id>
cadre wall list [--project <id>]
cadre audit verify
cadre audit seal [--sink DIR]

cadre signal KIND [--entity REF] [--payload JSON]
cadre brief <project-id> [--since-hours 24]
cadre risk [BOOK]
cadre calibration [--project <id>]
cadre edgar-backfill TICKER... [--concept us-gaap-name]...

# Document intelligence, live data, deliverables & enterprise subcommands (see docs/platform-guide.md for full flags)
cadre docs ingest|search|reindex|redline|matrix-create|matrix-run|matrix-show ...
cadre live poll|ensemble|red-team|sweep|batch-advance|backtest|backtest-report|taxonomy|compare ...
cadre deliver workbook|memo|whatif|factor|margin|recon|pr-settings ...
cadre pod create|assign|list ...
cadre worm export|list ...
cadre pack list|show|enable ...
cadre quant lint|dsr|rule-audit|covenants ...
```

### Multi-Asset, Quant, SSE Streaming & Mid-Flight Steering Endpoints

| Method & Path | Purpose |
| --- | --- |
| `GET /api/packs`, `GET /api/packs/{id}` | List or inspect the 11 built-in asset-class Vertical Packs |
| `GET`, `POST /api/projects/{id}/packs` | List or enable Vertical Packs on a project |
| `POST /api/projects/{id}/trials` | Record an alpha trial in the Global Trial Registry and compute DSR/PBO + optional lookahead lint |
| `POST /api/projects/{id}/holdout/configure`, `/holdout/consume` | Configure or atomically consume a Holdout Data Vault query budget (fail-closed) |
| `POST /api/projects/{id}/envelopes`, `/envelopes/{name}/check` | Upsert or atomically evaluate/charge a policy-bounded execution envelope |
| `GET`, `POST /api/projects/{id}/catalysts` | List or schedule catalyst calendar events across asset classes |
| `GET`, `POST /api/prompts` | List or publish versioned role prompts with canary rollout weights |
| `GET /api/projects/{id}/stream` | Live Server-Sent Events (`text/event-stream`) feed of project metrics & audit events |
| `POST /api/agents/{id}/steer` | Issue mid-flight `pause`, `resume`, or `nudge` steering commands to a running agent |
| `POST /api/tools/multi-asset/{op}` | Direct deterministic calculations (`rule_audit`, `combinatorial_arb`, `kelly_sizing`, `sd_balance`, `curve_analysis`, `processing_margin`, `physical_paper_recon`, `covenant_scan`, `recovery_waterfall`, `fixed_income_risk`, `higher_greeks`, `vol_surface_no_arb`, `fund_pacing`, `real_estate_stress`, `crypto_risk`, `three_statements`, `forensic_screen`, `pod_drawdown`, `lookahead_lint`, `profiled_redline`, `latency_gate`, `tca_capacity`, `fdr`) |

> **Python SDK (`sdk/python/`):** `from cadre_sdk import Desk` wraps the Control Room HTTP & SSE endpoints with zero third-party dependencies.

---

## Environment Variables & Built-in Timings

### Environment Variables

| Variable | Default | Purpose |
| --- | --- | --- |
| `DATABASE_URL` | `postgres://cadre:cadre@localhost:5432/cadre` | Postgres connection URL |
| `CADRE_DATA_DIR` | `./.cadre` | Task worktrees and local state |
| `CADRE_BIND` | `127.0.0.1:7878` | Control Room bind address |
| `CADRE_API_TOKEN` | *(unset)* | Require Bearer token auth on `/api/*` |
| `CADRE_MODEL` | `anthropic` if `ANTHROPIC_API_KEY` set, else `mock` | Provider, or a comma-separated failover list: `anthropic`, `bedrock`, `vertex`, `openai_compat` (`vllm`/`local`), `mock` |
| `CADRE_OPENAI_BASE_URL`, `CADRE_OPENAI_API_KEY`, `CADRE_OPENAI_MODEL` | *(unset)* | Private OpenAI-compatible inference endpoint (`vLLM`, `SGLang`, `TensorRT-LLM`, `LiteLLM`) |
| `CADRE_AIRGAP` | `0` | When `1`, refuses any non-loopback / non-RFC1918 / non-internal VPC model endpoint at startup |
| `ANTHROPIC_API_KEY` | *(unset)* | Anthropic Messages API key |
| `ANTHROPIC_BASE_URL` | `https://api.anthropic.com` | Anthropic API endpoint |
| `CADRE_REFUSAL_FALLBACK` | `1` | Enable server-side refusal fallback header (`0` to disable) |
| `CADRE_MODEL_CONCURRENCY` | `256` | Max concurrent in-flight model calls per model |
| `CADRE_MOCK_LATENCY_MS` | `50` | Artificial latency (ms) for mock provider |
| `CADRE_MOCK_CONTEXT_TOKENS` | *(unset)* | Simulated context token count for testing handoffs |
| `CADRE_SANDBOX` | `auto` | `docker`, `local`, or `auto` |
| `CADRE_DOCKER_BIN` | *(auto-detected)* | Explicit path to `docker` binary |
| `CADRE_SANDBOX_IMAGE` | `alpine:3.20` | Container image for Docker sandboxes |
| `CADRE_SANDBOX_MEMORY` | `1g` | Memory cap per container |
| `CADRE_SANDBOX_CPUS` | `1` | CPU cap per container |
| `CADRE_MAX_AGENTS` | `200` | Global concurrent agent limit per process |
| `CADRE_ROLES` | *(built-in)* | Path to custom roles JSON file |
| `CADRE_MCP_CONFIG` | *(unset)* | Path to MCP server list JSON file |
| `CADRE_FETCH_ALLOWLIST` | *(empty — all blocked)* | Comma-separated HTTPS domains `fetch_url` may reach |
| `CADRE_APPROVAL_TTL_SECS` | `86400` | Seconds before an unreviewed approval escalates |
| `CADRE_OPERATOR` | `$USER` | Operator handle recorded by CLI commands |
| `CADRE_PRICES` | *(built-in)* | JSON file of per-model prices (USD per million tokens); a `fallback` entry prices unknown models |
| `CADRE_SEC_USER_AGENT` | *(unset: EDGAR tools disabled)* | Name and contact address the SEC requires of automated clients |
| `CADRE_EDGAR_TRUSTED` | `1` | Treat EDGAR filing text as trusted (`0` taints readers like web content) |
| `CADRE_OUTBOX_WEBHOOKS` | *(unset)* | JSON object (or file path) mapping outbox destinations to webhook URLs; `*` is the fallback (never used for `oms`) |
| `CADRE_OUTBOX_MAX_LABEL` | `confidential` | Highest label a webhook may receive |
| `CADRE_AUDIT_SINK_DIR` | *(unset)* | Directory for per-day JSONL copies of sealed audit events (mount WORM storage) |
| `AWS_REGION`, `AWS_BEARER_TOKEN_BEDROCK`, `CADRE_BEDROCK_MODELS` | *(unset)* | Amazon Bedrock provider (`CADRE_MODEL=bedrock`) |
| `CADRE_VERTEX_PROJECT`, `CADRE_VERTEX_REGION`, `CADRE_VERTEX_MODELS`, `CADRE_VERTEX_ACCESS_TOKEN` | *(unset)* | Google Vertex AI provider (`CADRE_MODEL=vertex`) |
| `CADRE_PLATFORM_EFFORT` | `0` | Send `output_config.effort` to Bedrock and Vertex |
| `CADRE_TEST_ADMIN_URL` | `postgres://cadre:cadre@localhost:5432/postgres` | Postgres admin URL used by integration tests |
| `CADRE_TEST_DOCKER` | *(unset)* | Set to `1` to run live Docker sandbox isolation tests |
| `RUST_LOG` | `cadre=info,cadre_agent=info,warn` | Tracing log filter |

> **Additional platform variables:** Embedders (`CADRE_EMBEDDER`, `VOYAGE_API_KEY`), pollers (`CADRE_POLL_SECS`, `CADRE_EDGAR_AUTOFETCH`, `CADRE_PRICE_FEED_URL`, `CADRE_PB_DROP_DIR`), red team (`CADRE_RED_TEAM`, `CADRE_RED_TEAM_MIN_CONFIDENCE`), Slack/GitHub/Typst (`CADRE_SLACK_SIGNING_SECRET`, `CADRE_SLACK_USERS`, `GITHUB_TOKEN`, `CADRE_TYPST_BIN`), OIDC SSO (`CADRE_OIDC_*`, `CADRE_JWT_SECRET`), WORM (`CADRE_WORM`, `CADRE_WORM_BUCKET`, `CADRE_TSA_URL`), pods (`CADRE_POD`, `CADRE_DB_ROLE`), sandbox pool/runtime (`CADRE_SANDBOX=docker-pool`, `CADRE_SANDBOX_RUNTIME=runsc|kata-fc`), and policy engine (`CADRE_POLICY=opa|cedar|rules`, `CADRE_POLICY_FAIL=closed`) are documented in the [Platform Guide & Reference](platform-guide.md).

### Built-in Runtime Timings

| Parameter | Value | Notes |
| --- | --- | --- |
| Task claim lease | 300 s | Renewed continuously by agent heartbeat |
| Stall limit (no recorded step) | 900 s | Reaped cleanly back to the board |
| Orchestrator tick interval | 500 ms | Drives dispatch, lease reaping, checks, and merges |
| Context handoff threshold | ~150,000 tokens | Triggers structured handoff note + fresh session |
| Automated check timeout | 900 s | Applies to pre-review and pre-merge `test_cmd` runs |
| MCP tool call timeout | 120 s | Per stdio JSON-RPC request |
