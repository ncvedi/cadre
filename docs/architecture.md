# Cadre Architecture & Roadmap

[← Docs Index](README.md) · [Getting Started](getting-started.md) · [Security & Compliance →](security-and-compliance.md)

Cadre is a self-hostable orchestration platform for running persistent, multi-agent Claude swarms organized like an operating department: managers decompose goals into verifiable subtasks, workers execute in isolated sandboxes, and independent reviewers verify outputs before anything closes or merges. Every external call, data boundary, budget limit, and human approval gate is enforced in deterministic Rust code rather than prompts.

---

## Design Principles

1. **The task board is the source of truth.** Agents are disposable; tasks, dependencies, evidence, and event history are durable in Postgres. If an agent crashes or stalls, its lease expires and another agent resumes from the board and the last handoff note.
2. **Durable execution by default.** Every model completion and tool result is persisted as a sequential step before the next turn begins. A restarted process replays recorded steps without re-invoking the model or already-completed tools.
3. **Verification over trust.** No task reaches `done` without independent verification: automated test commands run before a reviewer spends tokens, reviewer agents independently verify acceptance criteria, and high-stakes tasks require explicit human sign-off.
4. **Policy in code, not prompts.** Least privilege, data classification labels (information barriers), taint tracking after untrusted input, restricted-entity screening, and approval gates are enforced inside the gateways.
5. **Budgets are first-class.** Nested budgets (`project → goal → workstream → subtask`) are checked before every model call and rolled up atomically in Postgres. Kill switches halt every agent at its next step.
6. **Pluggable interfaces.** `ModelProvider`, `SandboxProvider`, and `Tool` (including stdio MCP servers) sit behind traits so firms can swap in Bedrock, Vertex AI, Firecracker/gVisor, or internal data warehouses without rewriting orchestration logic.
7. **Humans steer from above.** Operators set goals, govern risk/compliance queues, inspect session replays, and calibrate reviewer quality via human spot-check sampling (`cost per confirmed accepted task`).

---

## System Topology

```
  Operators ──► Control Room (Web UI · JSON API · CLI)
                          │
                          ▼
            Task Board & Audit Log (Postgres) ◄── Orchestrator (deterministic Rust)
              ▲                       │           • atomic batched claims
     report   │                       │ claim     • lease reaping & stall checks
              │                       ▼           • automated checks & merge queue
       Managers · Workers · Reviewers             • spawn caps & budget enforcement
              (durable agent loops)
                          │
                          ▼
     Model Gateway · Tool Gateway (RBAC, labels, taint, approvals) · Sandboxes
                          │
                          ▼
     Claude Messages API · MCP Servers · Git Worktrees · Append-Only Event Log
```

---

## Crate Structure

| Crate | Responsibility |
| --- | --- |
| `cadre-core` | Pure domain types: tasks, state machine, data classification labels, roles, micro-dollar accounting, Messages API wire types, `ModelProvider` trait. |
| `cadre-store` | Postgres persistence: `FOR UPDATE SKIP LOCKED` batched claims, critical-path priority (`priority + dependents`), recursive budget rollups, append-only `events` trigger, durable `agent_steps`, typed project memory, channels, approvals, human sampling, and `outbox`. |
| `cadre-gateway` | Security perimeter: `ModelGateway` (retries, backoff, per-model concurrency semaphore, prompt caching, refusal fallbacks, metering), `ToolGateway` (role allowlists, restricted-entity blocking, taint enforcement, approval holds), MCP stdio client, hardened `DockerSandbox` / macOS `LocalSandbox`, and git worktree manager. |
| `cadre-agent` | Durable agent loop with step replay and context handoffs, deterministic `Orchestrator`, verification runner, serialized git merge queue, and approved-action executor. |
| `cadre` | CLI, Axum Control Room API & embedded web UI, end-to-end demo, eval suite runner, and multi-thousand-agent mock load tester. |

---

## Security & Compliance Controls (Investment Firm Fit)

Cadre is designed for high-trust, regulated environments (such as investment advisers and quantitative research teams) where auditability and information barriers are non-negotiable:

- **Information barriers (MNPI / data labels):** Tasks, memory entries, messages, events, and agents carry a classification (`public`, `internal`, `confidential`, `restricted`). Queries filter by role clearance. An agent's `max_label` only rises—including on initial brief injection—and every downstream artifact inherits the elevated label.
- **Restricted-entity list:** Projects define `restricted_names`. External tools, web fetches, and MCP calls are screened case-insensitively before execution; matches are denied and logged as `restricted_blocked` at `restricted` classification.
- **Prompt-injection containment (taint tracking):** Untrusted outputs (web fetches, untrusted MCP servers, or memory authored by a tainted session) are wrapped in `<untrusted>` tags and permanently taint the agent session. Tainted agents cannot invoke any `external()` tool—even for approval.
- **Strict egress & workspace isolation:** `fetch_url` validates parsed `https://` URLs with strict host allowlisting (rejecting userinfo tricks, non-HTTPS schemes, and unsafe redirects). File tools canonicalize existing ancestors to prevent host symlink escapes. Sandboxed commands run with `--network none`, `--cap-drop ALL`, `no-new-privileges`, CPU/memory/PID limits, and non-root UID mapping.
- **Books-and-records audit trail:** Every state transition, model call, tool call, label raise, taint event, and human decision lands in `events`. A Postgres trigger rejects `UPDATE`, `DELETE`, and `TRUNCATE`.
- **No autonomous trading or external sends:** External actions are always held in `approvals` with a TTL that escalates on expiration (timeouts never auto-approve). Approved outbound messages land in `outbox` for explicit delivery adapters.
- **Human spot-check calibration:** A configurable `sample_rate` flags accepted work for human verification so teams track both *cost per accepted task* and *cost per human-confirmed accepted task*.

---

## Phased Roadmap

| Phase | Scope | Status |
| --- | --- | --- |
| **Phase 0 — Foundations** | Postgres task board, durable agent loop on Claude Messages API, Docker & local sandboxes, model & tool gateways, append-only event log, data labels, mock model | **Implemented** |
| **Phase 1 — Small Team** | Manager/worker/reviewer roles, context handoffs, typed project memory & versioned spec, git worktree merge queue, human sampling, eval runner, Control Room UI | **Implemented** |
| **Phase 2 — Department Scale** | Goal/workstream hierarchy, spawn requests, nested budgets, batched claims, MCP gateway, restricted lists, approval gates, 5,000-agent mock load test, Bedrock & Vertex providers, cross-process agent caps, LISTEN/NOTIFY dispatch; *remaining: warm sandbox pool, live multi-agent behavioral benchmarks* | **Mostly implemented** |
| **Research substrate** | Entities and graph, sources with full-text search, mechanically verified claims (quote location, unit-aware number matching, formula recomputation), citation-gated submissions, bitemporal metric store, EDGAR XBRL point-in-time loading, quarantined-reader taint | **Implemented** (see [Research & Decisions](research-and-decisions.md)) |
| **Coverage & decisions** | Signals and triggers, schedules, theses with kill criteria, the "what changed" digest, webhook delivery, fan-out, forecast ledger and calibration, model routing, portfolio risk engine, approval-gated position proposals with 13D/13G checks | **Implemented** |
| **Phase 3 — Enterprise** | Per-person operator tokens with roles and clearances, wall crossings, hash-chained audit log with a write-once sink, Kubernetes manifests, Prometheus metrics; *remaining: OIDC/SSO, OPA/Cedar policy engine, multi-tenant isolation, Firecracker sandboxes, Terraform* | **Partially implemented** (see [Operations](operations.md)) |
| **Phase 4 — Full Scale** | Fair-share cross-tenant scheduler, cross-swarm channels, embedding search (`pgvector`) alongside full-text search, librarian & auditor agents, 10,000-agent production runs | **Planned** |
