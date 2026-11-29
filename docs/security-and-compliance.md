# Security & Compliance Model

[← Docs Index](README.md) · [Architecture](architecture.md) · [Roles & MCP →](roles-and-mcp.md)

`cadre` is designed for high-trust, regulated environments — such as investment advisers, hedge funds, and quantitative research desks — where prompt instructions are **not** a security boundary. Every policy below is enforced in deterministic Rust code inside the gateways or via Postgres database triggers.

---

## Threat Model & Enforcement Layers

| Threat | Code-Enforced Mitigation |
| --- | --- |
| **Prompt injection via web/MCP/memory exfiltrating data** | Untrusted outputs are wrapped in `<untrusted>` tags and permanently taint the agent session; tainted sessions are hard-blocked from invoking any external tool — even via human approval. |
| **MNPI / confidential data leakage across clearance boundaries** | Every task, memory entry, message, event, and session carries a classification label. Session labels rise monotonically (including on initial brief/handoff injection) and propagate to every write. |
| **Unauthorized trading or external communication** | External tools (`post_external_message` and `external: true` MCP servers) are always held in `approvals`. Timeouts escalate to a human and never auto-approve. |
| **Restricted-entity / wall-cross violations** | Restricted names expand through the entity table to aliases, tickers, identifiers and subsidiaries. They are matched on word boundaries: egress tools are blocked, and internal writes wall the agent off at `restricted`. Wall crossings are per-person and audited. |
| **MNPI entering through research notes** | Expert-call and embargo-style material is labeled `restricted` at ingestion and flagged to compliance. |
| **Hallucinated or miscopied figures** | Every figure in an analysis deliverable must be a verified claim: the quote is found in the stored source, the number is found in the quote, and derived numbers are recomputed in code. Submission is refused otherwise. |
| **Unauthorized trades** | Agents can only *propose* positions. The proposal carries computed risk impact and 13D/13G flags, and only a person's approval queues an order to the outbox. |
| **Audit tampering by a superuser** | A SHA-256 hash chain over the event log plus write-once export to **S3 Object Lock (Compliance Mode)**, **GCS retention lock**, or a local WORM directory with optional **RFC 3161 TSA timestamps**. |
| **Identity spoofing in the Control Room** | **OIDC SSO** (PKCE S256, JWKS verification, group-to-role/clearance mapping, 15-minute JWTs + HttpOnly refresh cookies) or per-person SHA-256 operator tokens; client-supplied identity headers are discarded. |
| **Cross-pod data leakage in multi-manager funds** | **Postgres Row-Level Security (RLS)** scoped by `CADRE_POD` hides other pods' data and refuses cross-pod writes inside the database itself. |
| **Firm-specific compliance policy drift** | Optional external **OPA, Cedar, or local JSON rules** hook evaluated before every tool call, defaulting to **fail-closed** if the policy service is unreachable. |
| **SSRF / cloud metadata exfiltration via `fetch_url`** | Strict `url::Url` parsing (`https` only, rejects embedded credentials/userinfo and raw IPv4/IPv6 literals), explicit domain allowlist (`CADRE_FETCH_ALLOWLIST`), and per-hop redirect validation (max 5 hops). |
| **Workspace escape & host symlink writes** | File tools canonicalize the workspace root and deepest existing ancestor, rejecting `..` traversal, dangling symlinks, and symlinked write targets outside the worktree. |
| **Container breakout / network exfiltration from shell commands** | Hardened Docker sandbox or pre-warmed `docker-pool` (`--network=none`, `--cap-drop=ALL`, `--security-opt=no-new-privileges`, memory/CPU/PID caps, non-root UID, hard timeouts) with optional **gVisor (`runsc`) or Kata/Firecracker** runtimes. |
| **Runaway token spend or infinite agent loops** | Transactional nested budget rollups (`subtask → parent → project`) checked before every model call; 80% wrap-up nudge, 100% hard escalation; loop detection halts repetitive calls; instant kill switch. |
| **Audit log tampering** | Postgres trigger refuses `UPDATE`, `DELETE`, and `TRUNCATE` on `events`. |
| **Rubber-stamp AI reviewers** | Random human spot-check sampling (`sample_rate`, default 10%) tracks *confirmed acceptance rate* and *cost per human-confirmed accepted task*; mechanical claim checks run before any reviewer; forecasts are scored against outcomes. |

---

## Data Classification & Information Barriers

Four strictly ordered levels:

```
public  <  internal  <  confidential  <  restricted
```

1. **Clearance filtering:** Every role has a configured `clearance` (default: `confidential`). Queries for tasks, memory search, and task briefs automatically filter out any record above the agent's clearance.
2. **Monotonic label elevation:** An agent starts at its task's classification (or `internal`). Whenever it reads higher-classified memory, messages, or MCP tool output — **including memory injected into its initial session brief or handoff brief** — `store.raise_agent_label` monotonically elevates `agent.max_label` and logs a `label_raised` event.
3. **Write inheritance:** Every memory entry, message, and audit event produced by that session inherits `max(requested_label, agent.max_label)`.

---

## Taint Tracking (Prompt-Injection Containment)

An agent session becomes **tainted** (`agent.tainted = true`, irreversible for the session lifetime) whenever it consumes content from:
- `fetch_url` (all web pages are untrusted),
- any MCP server configured with `"untrusted": true`, or
- any memory entry or message previously written by a tainted session (including entries injected into the agent's initial brief or handoff brief).

Effects of taint:
- Content is wrapped in `<untrusted>…</untrusted>` XML tags before entering the model context.
- An `agent_tainted` audit event is recorded with the taint source.
- Any memory or message written by the tainted agent is flagged `tainted = true` so provenance carries across sessions.
- Any call to an external tool (`post_external_message` or an MCP server with `"external": true`) is **immediately rejected** with `denied_tainted` — it cannot even enter the human approval queue.

---

## Restricted-Entity Screening

Projects maintain a `restricted_names` list (editable via CLI, API `POST /api/projects/{id}/restricted`, or the Control Room **Compliance** view).

**Entity expansion.** Each restricted name is resolved against the entity table. A match adds the entity's name, aliases, ticker and identifiers (CIK, ISIN, CUSIP, FIGI, LEI), and those of its subsidiaries.

**Matching.** Matching works on tokens rather than substrings of serialized JSON. Only JSON string values are screened, never keys.
- Names match as case-insensitive word sequences, with legal suffixes (Inc, Corp, plc …) ignored. "Acme Corp" matches "ACME Corporation", but "Meta" never matches `metadata`.
- Tickers match only when written as tickers: `MU`, `$mu`, `NASDAQ:MU`. The word "mu" in prose does not match.
- Identifiers match as exact tokens.

**Egress tools are blocked.** This covers external sends, `fetch_url`, EDGAR, MCP servers and position proposals. Before any network or process side effect:
1. Execution is blocked.
2. A `restricted_blocked` event is written to the append-only audit log at `restricted` classification.
3. The live counter and alert badge increment in the Control Room Overview and Compliance views.

**Internal writes are walled off.** This covers memory, messages, progress notes, specs, subtasks, sources, claims, theses and forecasts. A write that mentions a restricted entity is not blocked. Instead the agent's label is raised to `restricted` first, so the write and everything after it inherit that label, and a `restricted_mention` event is logged.

## MNPI Detection at Ingestion

Documents stored through `add_source` or `POST /api/projects/{id}/sources` pass a conservative detector:
- every `expert_call` source is caught;
- so is text mentioning expert networks, channel checks, "not yet public", embargoes, NDAs, wall crossings, or draft filings.

On a match:
- the document is labeled `restricted`;
- the storing agent is walled off;
- an `mnpi_flagged` event goes to the audit log for compliance review.

False positives cost a label and a review; false negatives cost far more.

## Quarantined Readers (Taint That Does Not Spread Everywhere)

Raw untrusted text still taints whoever reads it: web pages, untrusted MCP output, and stored sources from tainted sessions or the web. **Claims are different.** A claim's typed fields (entity, metric, number, unit, period, source id, verification status) are validated data that cannot carry instructions.

Agents read claims recorded by tainted sessions **without becoming tainted**. They see only the typed fields; the free-text statement is withheld. This is the dual-model, quarantined-reader pattern: research agents can read the open web and extract facts, while privileged and egress-capable agents consume those facts without inheriting the taint. Before this, the taint spread through every shared memory entry and would eventually have blocked the whole project.

---

## Hardened Egress & Workspace Isolation

### `fetch_url` SSRF Protection
- Disabled by default unless `CADRE_FETCH_ALLOWLIST` is explicitly configured (comma-separated domains, e.g. `sec.gov,edgar.sec.gov`).
- Parsed via `url::Url::parse`:
  - Rejects any non-`https` scheme (`http`, `file`, `gopher`, etc.).
  - Rejects any URL containing userinfo (`username` or `password`), preventing `https://sec.gov:443@169.254.169.254/` parser-differential attacks.
  - Rejects raw IPv4 and IPv6 literals (`169.254.169.254`, `[::1]`, etc.).
  - Matches exact host or dot-delimited subdomain (`www.sec.gov` matches `sec.gov`; `evilsec.gov` does not).
- A custom `reqwest::redirect::Policy` re-runs the exact same `host_allowed` check on every redirect hop (maximum 5 redirects).

### Workspace Sandboxing
- **Path canonicalization (`resolve_in`):** Canonicalizes the task workspace root, walks up to the deepest existing ancestor of the requested path (rejecting dangling symlinks), verifies `ancestor.starts_with(&root)`, and re-attaches remaining path segments. This blocks both `../` traversal and writes through pre-existing symlinks pointing outside `/work`.
- **Docker sandbox (`CADRE_SANDBOX=docker` or `auto`):**
  - `--network=none` (zero outbound or loopback host networking)
  - `--cap-drop=ALL` and `--security-opt=no-new-privileges`
  - `--memory` (default `1g`), `--cpus` (default `1`), `--pids-limit`
  - Workspace mounted at `/work` with matching non-root UID/GID; root filesystem read-only outside `/work`
  - Command timeouts kill the container; container cleanup runs even if the agent task is aborted
- **Warm sandbox pool & gVisor/Kata (`CADRE_SANDBOX=docker-pool`, `CADRE_SANDBOX_RUNTIME=runsc|kata-fc`):** Keeps `CADRE_SANDBOX_POOL` (default 4) hardened containers pre-started, syncs workspaces per command, wipes and kills leftover processes on close (destroying any container whose cleanup fails), and supports microVM/gVisor isolation for untrusted code near MNPI.
- **Local sandbox (`CADRE_SANDBOX=local` — development only):** Uses macOS `sandbox-exec` with a profile denying network access and writes outside the task workspace.

---

## Enterprise Identity, Multi-Pod Isolation & External Policy (Phase 8)

- **OIDC SSO (`GET /auth/oidc/login`):** Authorization code + PKCE (S256), state, and nonce against any OIDC provider (Okta, Entra ID, Google Workspace, Auth0, Keycloak). Verifies JWKS signatures, issuer, audience, expiry, and nonce; maps IdP groups to the highest matching role/clearance via `CADRE_OIDC_GROUP_MAP` (refusing users in no mapped group); issues 15-minute HS256 JWTs (`CADRE_JWT_TTL_SECS`) paired with an 8-hour HttpOnly refresh cookie (`POST /auth/refresh`).
- **Multi-Pod Isolation (Postgres RLS):** `cadre pod create` / `cadre pod assign` paired with `CADRE_POD=<pod>` enforces tenant boundaries inside Postgres across projects and all project-scoped tables. Connect as a non-superuser (`CADRE_DB_ROLE`) so RLS policies cannot be bypassed.
- **External Policy Engine (`CADRE_POLICY=opa|cedar|rules`):** Evaluates tool name, arguments, role, label, taint, task, and project after built-in checks, logs the policy version, and defaults to fail-closed (`CADRE_POLICY_FAIL=closed`) if unreachable.
- **Cloud WORM Archive (SEC Rule 204-2):** `cadre worm export` streams sealed hash-chained JSONL batches to **AWS S3 Object Lock (Compliance Mode)**, **GCS retention lock**, or a read-only directory, with optional **RFC 3161 TSA** timestamps (`.tsr`).

See [Phases 5–8: Guide & Reference](phases-5-8.md#phase-8-enterprise-security-identity--scale) for full configuration variables.

---

## Human Approval Gates & Outbox Pattern

Tools marked `external()` or `high_risk()` never execute directly from an agent turn:
1. The gateway records a pending row in `approvals` and transitions the task to `awaiting_approval`.
2. An operator reviews the exact tool name, arguments, and classification in the Control Room **Inbox** (or `cadre approvals list`) and clicks **Approve** or **Reject**.
3. If unreviewed past `CADRE_APPROVAL_TTL_SECS` (default 24 hours), the orchestrator expires the request and **escalates** the task — timeouts never auto-approve.
4. For `post_external_message`, approval writes the payload to the Postgres `outbox` table rather than calling third-party APIs directly, allowing firms to attach their own audited delivery adapter (Slack, email, internal webhook).

---

## Control Room Authentication & Attribution

**Operators (recommended).** Once an operator exists:
- every API call needs a personal bearer token (only its SHA-256 is stored);
- the server sets the caller's name, role and clearance, and discards anything the client sent in those headers;
- writes are checked against the role (viewer, analyst, pm, compliance, admin);
- reads are filtered by clearance, raised to `restricted` for projects the operator is wall-crossed onto.

See [Operations](operations.md#operators-roles-and-clearances).

**Legacy shared token.** Without operators, the shared token below applies.

- Set `CADRE_API_TOKEN` to enforce `Authorization: Bearer <token>` on every `/api/*` endpoint (except `GET /api/auth`, which returns `{auth_required, authenticated}`).
- Token validation uses constant-time byte comparison (`ct_eq`).
- The Control Room web UI detects protected servers via `/api/auth` and gates access behind a sign-in modal (storing the token in `sessionStorage` by default, or `localStorage` only if the operator opts in).
- Every mutating request records the operator from `x-cadre-user` (UI) or `CADRE_OPERATOR` / `$USER` (CLI) as `human:<name>` in the append-only `events` table.

---

## Append-Only Audit Log

All significant actions — project creation, limit/spec/restricted-list changes, task state transitions, claims, model completions, tool calls, label raises, taint events, approvals, spot checks, and kill-switch activations — are recorded in the `events` table.

A Postgres trigger (`cadre_events_immutable`) raises an exception on any `UPDATE`, `DELETE`, or `TRUNCATE` attempt against `events`.

**Hash chain.** Settled events are sealed into a SHA-256 chain in `event_seals`, which is itself append-only. `cadre audit verify` recomputes the chain and reports the first missing or edited event, which catches even a superuser who disables the triggers. With `CADRE_AUDIT_SINK_DIR` set, each sealed event is also appended to per-day JSONL files for write-once storage. Operators can export filtered slices in **CSV** or **JSONL** directly from the Control Room **Audit log** view for external archival.
