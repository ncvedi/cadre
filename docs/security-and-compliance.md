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
| **Restricted-entity / wall-cross violations** | Arguments to external, web, and MCP tools are screened case-insensitively against `project.restricted_names`; matches are immediately denied and logged at `restricted` classification. |
| **SSRF / cloud metadata exfiltration via `fetch_url`** | Strict `url::Url` parsing (`https` only, rejects embedded credentials/userinfo and raw IPv4/IPv6 literals), explicit domain allowlist (`CADRE_FETCH_ALLOWLIST`), and per-hop redirect validation (max 5 hops). |
| **Workspace escape & host symlink writes** | File tools canonicalize the workspace root and deepest existing ancestor, rejecting `..` traversal, dangling symlinks, and symlinked write targets outside the worktree. |
| **Container breakout / network exfiltration from shell commands** | Docker sandbox runs per-session containers with `--network=none`, `--cap-drop=ALL`, `--security-opt=no-new-privileges`, memory/CPU/PID caps, non-root UID, and hard timeouts. |
| **Runaway token spend or infinite agent loops** | Transactional nested budget rollups (`subtask → parent → project`) checked before every model call; 80% wrap-up nudge, 100% hard escalation; loop detection halts repetitive calls; instant kill switch. |
| **Audit log tampering** | Postgres trigger refuses `UPDATE`, `DELETE`, and `TRUNCATE` on `events`. |
| **Rubber-stamp AI reviewers** | Random human spot-check sampling (`sample_rate`, default 10%) tracks *confirmed acceptance rate* and *cost per human-confirmed accepted task*. |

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

Before executing any external, web (`fetch_url`), or MCP tool call, `ToolGateway` serializes the tool arguments and checks for case-insensitive matches against every restricted name. On a match:
1. Execution is blocked before any network or process side effect occurs.
2. A `restricted_blocked` event is written to the append-only audit log at `restricted` classification.
3. The live counter and alert badge increment immediately in the Control Room Overview and Compliance views.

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
- **Local sandbox (`CADRE_SANDBOX=local` — development only):** Uses macOS `sandbox-exec` with a profile denying network access and writes outside the task workspace.

---

## Human Approval Gates & Outbox Pattern

Tools marked `external()` or `high_risk()` never execute directly from an agent turn:
1. The gateway records a pending row in `approvals` and transitions the task to `awaiting_approval`.
2. An operator reviews the exact tool name, arguments, and classification in the Control Room **Inbox** (or `cadre approvals list`) and clicks **Approve** or **Reject**.
3. If unreviewed past `CADRE_APPROVAL_TTL_SECS` (default 24 hours), the orchestrator expires the request and **escalates** the task — timeouts never auto-approve.
4. For `post_external_message`, approval writes the payload to the Postgres `outbox` table rather than calling third-party APIs directly, allowing firms to attach their own audited delivery adapter (Slack, email, internal webhook).

---

## Control Room Authentication & Attribution

- Set `CADRE_API_TOKEN` to enforce `Authorization: Bearer <token>` on every `/api/*` endpoint (except `GET /api/auth`, which returns `{auth_required, authenticated}`).
- Token validation uses constant-time byte comparison (`ct_eq`).
- The Control Room web UI detects protected servers via `/api/auth` and gates access behind a sign-in modal (storing the token in `sessionStorage` by default, or `localStorage` only if the operator opts in).
- Every mutating request records the operator from `x-cadre-user` (UI) or `CADRE_OPERATOR` / `$USER` (CLI) as `human:<name>` in the append-only `events` table.

---

## Append-Only Audit Log

All significant actions — project creation, limit/spec/restricted-list changes, task state transitions, claims, model completions, tool calls, label raises, taint events, approvals, spot checks, and kill-switch activations — are recorded in the `events` table.

A Postgres trigger (`cadre_events_immutable`) raises an exception on any `UPDATE`, `DELETE`, or `TRUNCATE` attempt against `events`. Operators can export filtered slices in **CSV** or **JSONL** directly from the Control Room **Audit log** view for external archival.
