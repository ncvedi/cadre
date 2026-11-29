# Cadre Architecture

[← Docs Index](README.md) · [Getting Started](getting-started.md) · [Security & Compliance →](security-and-compliance.md)

Cadre is a self-hostable orchestration platform for running persistent, multi-agent Claude swarms organized like an operating department: managers decompose goals into verifiable subtasks, workers execute in isolated sandboxes, judges reconcile Best-of-N ensembles, red-team agents surface contradicting evidence, and independent reviewers verify outputs before anything closes or merges. Every external call, data boundary, budget limit, and human approval gate is enforced in deterministic Rust code rather than prompts.

---

## Design Principles

1. **The task board is the source of truth.** Agents are disposable; tasks, dependencies, evidence, and event history are durable in Postgres. If an agent crashes or stalls, its lease expires and another agent resumes from the board and the last handoff note.
2. **Durable execution by default.** Every model completion and tool result is persisted as a sequential step before the next turn begins. A restarted process replays recorded steps without re-invoking the model or already-completed tools.
3. **Verification over trust.** No task reaches `done` without independent verification: mechanical quote/formula checks, formula-verified `.xlsx` recalculation, and automated test commands run before a reviewer spends tokens; reviewer agents independently verify acceptance criteria; high-stakes tasks require explicit human sign-off.
4. **Policy in code, not prompts.** Least privilege, data classification labels (information barriers), Postgres RLS pods, taint tracking after untrusted input, restricted-entity screening, OPA/Cedar policy hooks, and approval gates are enforced inside the gateways and database.
5. **Budgets are first-class.** Nested budgets (`project → goal → workstream → subtask`) are checked before every model call and rolled up atomically in Postgres. Kill switches halt every agent at its next step.
6. **Pluggable interfaces.** `ModelProvider`, `SandboxProvider`, `PolicyEngine`, and `Tool` (including stdio MCP servers) sit behind traits so firms can swap in Bedrock, Vertex AI, gVisor/Kata sandboxes, OPA/Cedar, or internal data warehouses without rewriting orchestration logic.
7. **Humans steer from above.** Operators set goals, govern risk/compliance queues, inspect session replays and side-by-side citations, and calibrate quality via spot-check sampling, walk-forward backtests, failure taxonomies, and A/B eval diffs.

---

## System Topology

```
  Operators (OIDC SSO / Personal Tokens) ──► Control Room (Web UI · JSON API · CLI)
                                                       │
                                                       ▼
        Task Board, World Model & Audit Chain (Postgres + pgvector + RLS Pods)
          ▲                                            │
   report │                                            │ claim / LISTEN-NOTIFY
          │                                            ▼
   Managers · Workers · Reviewers · Judges · Red Team  (durable, replayable loops)
          │                                            ▲
          ▼                                            │ Pollers (EDGAR · Prices · PB)
   Model Gateway (Messages + Batches) · Tool Gateway (RBAC · Labels · Taint · OPA/Cedar)
          │                                            │
          ▼                                            ▼
   Anthropic / Bedrock / Vertex · MCP Servers · Docker/gVisor/Kata Warm Pool · S3/GCS WORM
```

---

## Crate Structure

| Crate | Responsibility |
| --- | --- |
| `cadre-core` | Pure domain types & deterministic engines: tasks/states, classifications, roles (`manager`, `worker`, `reviewer`, `judge`, `red_team`), mechanical quote & formula verification (`evidence`, `formula`), layout/PDF/transcript models (`layout`, `transcript`), deterministic 10-Q/10-K redlines (`redline`), hashing embedder (`embed`), ensemble disagreement comparison (`ensemble`), walk-forward backtest scoring (`backtest`), formula-verified spreadsheet engine (`sheet`), portfolio/factor/margin risk (`risk`, `factor`, `margin`), restricted screening & MNPI (`screen`, `mnpi`). |
| `cadre-store` | Postgres persistence & migrations (`0001`–`0010`): `FOR UPDATE SKIP LOCKED` batched claims, `LISTEN/NOTIFY` wake-ups, recursive budget rollups, append-only `events` & `event_seals` hash chain, durable `agent_steps`, entity graph, bitemporal metrics, layout segments & `pgvector` HNSW hybrid search, research matrices, filing redlines, ensembles, red-team runs, batches, backtests, artifacts, PR state, WORM export watermarks, and Postgres Row-Level Security pods. |
| `cadre-gateway` | Security perimeter & I/O: `ModelGateway` (Anthropic Messages & Message Batches, Bedrock, Vertex, prompt caching, metering), `ToolGateway` (role allowlists, restricted-entity blocking, taint enforcement, approval holds, point-in-time backtest fence, OPA/Cedar/rules policy hook), PDF/HTML/transcript ingestion (`pdf`, `ingest`), `.xlsx`/`.docx`/`.pptx`/Typst exporters (`office`, `memo`), EDGAR client, stdio MCP client, warm Docker/gVisor/Kata sandbox pool (`sandbox`), and git worktree manager. |
| `cadre-agent` | Durable agent loop with step replay and context handoffs, deterministic `Orchestrator`, EDGAR/price/PB pollers (`pollers`), batch sweep runner (`batches`), walk-forward backtest runner (`backtest`), verification & GitHub/GitLab PR merge queue (`verify`, `codehost`), multi-channel outbox delivery (`delivery`: Slack cards, SMTP, Linear, Jira, FIX 4.4), PB reconciliation (`recon`), WORM archiver (`worm`), and risk pack scheduler (`riskpack`). |
| `cadre` | Single binary CLI (`docs`, `live`, `deliver`, `pod`, `worm`, `eval`, `loadtest`, `demo`), Axum Control Room API & embedded web UI (Matrix, Citation Reader, Documents, What-If/Factor Risk, OIDC SSO), and Prometheus `/metrics`. |

---

## Security & Compliance Controls (Investment Firm Fit)

Cadre is designed for high-trust, regulated environments (such as investment advisers and quantitative research teams) where auditability and information barriers are non-negotiable:

- **OIDC SSO & Per-Person RBAC:** Authorization code + PKCE login against Okta, Entra ID, Google Workspace, Auth0, or Keycloak with JWKS verification, group-to-role/clearance mapping, 15-minute JWTs, and HttpOnly refresh cookies — alongside per-person SHA-256 operator tokens and audited wall crossings.
- **Information barriers (MNPI / data labels & RLS pods):** Tasks, sources, memory, messages, events, and agents carry monotonic classifications (`public` → `restricted`). Separate investment pods can share one cluster with database-enforced **Postgres Row-Level Security (RLS)** and per-pod fair-share agent caps.
- **Restricted-entity list & external policy hooks:** Projects define `restricted_names`, expanded automatically across tickers, identifiers, aliases, and subsidiaries. Optional **OPA, Cedar, or local JSON rule** hooks enforce firm-specific tool policies fail-closed.
- **Prompt-injection containment (taint tracking):** Untrusted outputs (web fetches, untrusted MCP servers, or tainted memory) are wrapped in `<untrusted>` tags and permanently taint the agent session. Tainted agents cannot invoke any `external()` tool—even for approval—while quarantined readers consume typed verified claims safely.
- **Hardened egress & isolated sandboxes:** `fetch_url` enforces strict `https://` allowlisting and per-hop redirect validation. File tools canonicalize ancestors against symlink escapes. Commands run in a pre-warmed Docker sandbox pool (`--network=none`, `--cap-drop=ALL`, `no-new-privileges`, CPU/memory/PID caps) with optional **gVisor (`runsc`) or Kata/Firecracker** runtimes.
- **Books-and-records WORM archive (SEC Rule 204-2):** Append-only Postgres triggers protect `events` and `event_seals`; settled events seal into a verifiable SHA-256 hash chain and export with optional **RFC 3161 timestamps** to **AWS S3 Object Lock (Compliance Mode)** or **GCS retention lock**.
- **No autonomous trading or external sends:** External actions and position proposals pause in `approvals` (with interactive Slack Approve/Reject cards or Control Room Inbox sign-off) and escalate on timeout. Approved orders write FIX 4.4 / outbox drops for human-operated OMS adapters.
- **Human spot-check & forecast calibration:** Random spot-check sampling (`sample_rate`), walk-forward point-in-time backtests, automated red-team scoring, failure-mode taxonomy, and A/B harness comparison keep quality empirical.

---

## Platform Capabilities & Status

Every core layer below is implemented and verified by **174 Rust tests + 2 Python SDK/MCP tests** against real Postgres with the mock model. See the **[Platform Guide & Reference](platform-guide.md)**, **[Multi-Asset Use Cases](use-cases.md)**, and **[Engineering Roadmap](roadmap.md)** for full details.

| Layer | Scope | Status |
| --- | --- | --- |
| **Core Swarm & Durability** | Postgres `SKIP LOCKED` task board, `LISTEN/NOTIFY` dispatch, durable step replay, context handoffs, 7 built-in roles (`manager`, `worker`, `reviewer`, `judge`, `red_team`, `librarian`, `auditor`), nested budgets, git worktree merge queue, Anthropic/Bedrock/Vertex/OpenAI-compat (`vLLM`/`SGLang` + `CADRE_AIRGAP=1`) providers, 5,000-agent mock load test | **Implemented** |
| **Research OS & Coverage** | Entity & supply-chain graph, bitemporal tensor metrics (`dims JSONB`, `actual`/`house`/`consensus`/`whisper`), mechanical quote/clause/feed claim verification & citation gate, EDGAR XBRL, signals/triggers/schedules, catalyst calendar, theses with kill criteria, market-relative CLV/Excess-Brier forecasts, portfolio risk & 13D/13G proposals, RBAC/wall crossings, hash-chained audit, K8s/Helm/Terraform & Prometheus | **Implemented** ([Research & Decisions](research-and-decisions.md)) |
| **Multi-Asset Core & Vertical Packs** | 11 built-in Vertical Packs (`equities`, `quant`, `prediction-markets`, `commodities`, `credit`, `macro-fx`, `volatility`, `private-equity`, `real-estate`, `crypto`, `alternatives`), pure-Rust engines (rule forensics, combinatorial arb, Kelly sizing, S&D balance, curves/crack/spark spreads, SPAN squeeze, LME covenant traps, EV waterfalls, higher-order Greeks, 3-statement & forensic screens), Quant Trial Registry (DSR/PBO/FDR), Holdout Data Vault, static lookahead linter, TCA/latency/replay gates, policy-bounded execution envelopes, SSE live stream, mid-flight steering, and `cadre-py` SDK | **Implemented** ([Multi-Asset Use Cases](use-cases.md)) |
| **Document Intelligence** | Layout-preserving PDF/HTML/transcript ingestion with page/table-cell/speaker citations, TOC section navigation (`list_sections`/`read_section`/`search_within_source`), hybrid FTS + `pgvector` RRF search, 12-profile semantic redlining with materiality signals, Research Matrix fan-out & side-by-side Citation Reader | **Implemented** ([Platform Guide](platform-guide.md#document-intelligence)) |
| **Live Data & Testing Harness** | EDGAR (`8-K`/`10-Q`/`10-K`/`13D/G`/`Form 4`) & price/volume pollers, 7 stdlib Python MCP adapters (equities, warehouse, PB, prediction markets, commodities, credit/macro, crypto), Best-of-N ensembles + Judge, automated `red_team` role, Message Batches sweeps, prompt canary versions, point-in-time walk-forward backtests, failure taxonomy & A/B eval diff | **Implemented** ([Platform Guide](platform-guide.md#live-data-test-time-compute--harness-engineering)) |
| **Deliverables, Risk & PRs** | Formula-verified `.xlsx` workbooks & `patch_workbook` with provenance sheet, IC memo export (`.docx`/`.pptx`/HTML/MD/Typst), live What-If sizing, shrunk-covariance factor/VaR risk, Reg-T vs portfolio margin & PB reconciliation, Slack/SMTP/Linear/Jira/FIX delivery, GitHub/GitLab PR merge queue | **Implemented** ([Platform Guide](platform-guide.md#deliverables-risk--engineering-loops)) |
| **Enterprise Security & Scale** | OIDC SSO (PKCE + JWKS + 15m JWTs), S3 Object Lock / GCS WORM archive + in-process RFC 3161 `.tsr` verification, multi-pod Postgres RLS isolation, warm Docker sandbox pool + gVisor/Kata runtime option, OPA / Cedar / local-rules fail-closed policy hook | **Implemented** ([Platform Guide](platform-guide.md#enterprise-security-identity--scale)) |
| **Live Cloud Verification** | Recorded live production Anthropic API benchmark, live verification of external cloud/SaaS integrations (Bedrock, Vertex, IdPs, S3/GCS, Slack, GitHub, Voyage), scanned-PDF OCR, native SAML, LibreOffice/Typst cross-check | **Open** ([Roadmap](roadmap.md)) |
