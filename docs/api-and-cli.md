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
| `GET /api/auth` | Returns `{"auth_required": bool, "authenticated": bool}` (exempt from 401) |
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
cadre eval --suite FILE [--model mock|anthropic]
cadre loadtest [--agents N] [--tasks N] [--latency-ms N]
```

---

## Environment Variables & Built-in Timings

### Environment Variables

| Variable | Default | Purpose |
| --- | --- | --- |
| `DATABASE_URL` | `postgres://cadre:cadre@localhost:5432/cadre` | Postgres connection URL |
| `CADRE_DATA_DIR` | `./.cadre` | Task worktrees and local state |
| `CADRE_BIND` | `127.0.0.1:7878` | Control Room bind address |
| `CADRE_API_TOKEN` | *(unset)* | Require Bearer token auth on `/api/*` |
| `CADRE_MODEL` | `anthropic` if `ANTHROPIC_API_KEY` set, else `mock` | Model provider override |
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
| `CADRE_TEST_ADMIN_URL` | `postgres://cadre:cadre@localhost:5432/postgres` | Postgres admin URL used by integration tests |
| `CADRE_TEST_DOCKER` | *(unset)* | Set to `1` to run live Docker sandbox isolation tests |
| `RUST_LOG` | `cadre=info,cadre_agent=info,warn` | Tracing log filter |

### Built-in Runtime Timings

| Parameter | Value | Notes |
| --- | --- | --- |
| Task claim lease | 300 s | Renewed continuously by agent heartbeat |
| Stall limit (no recorded step) | 900 s | Reaped cleanly back to the board |
| Orchestrator tick interval | 500 ms | Drives dispatch, lease reaping, checks, and merges |
| Context handoff threshold | ~150,000 tokens | Triggers structured handoff note + fresh session |
| Automated check timeout | 900 s | Applies to pre-review and pre-merge `test_cmd` runs |
| MCP tool call timeout | 120 s | Per stdio JSON-RPC request |
