# Operations: Deployment, Access & Records

[← Docs Index](README.md) · [Research & Decisions](research-and-decisions.md) · [API & CLI →](api-and-cli.md)

---

## Deployment

| Option | How |
| --- | --- |
| Local | `docker compose up -d` (Postgres), then `cargo build --release` and `./target/release/cadre serve` |
| Compose | `docker compose --profile app up -d --build` (Postgres plus the cadre container) |
| Kubernetes | `deploy/k8s/`: namespace (restricted pod security), ConfigMap and Secret template, Deployment (non-root, read-only root, all capabilities dropped, seccomp), Service, PodDisruptionBudget, write-once audit volume claim, default-deny NetworkPolicy |
| Research sandbox image | `docker build -t cadre-research-sandbox deploy/sandbox`, then `CADRE_SANDBOX=docker CADRE_SANDBOX_IMAGE=cadre-research-sandbox` |

**Several replicas can share one database.**
- Claims use `SKIP LOCKED`.
- Project agent caps are counted in Postgres under a per-project advisory lock, so they hold across processes.
- Scheduled triggers fire through an atomic update.
- Audit sealing takes an advisory lock.

If a pod dies, its agents come back through lease expiry and durable step replay.

**Sandboxing in Kubernetes & Warm Pools.** The `local` sandbox only isolates on macOS, where it uses `sandbox-exec`. On Linux it runs commands in the cadre process's own environment. In production, use:
- `CADRE_SANDBOX=docker-pool` (with `CADRE_SANDBOX_POOL=4`) to keep pre-warmed hardened containers ready, syncing workspaces per command and wiping/destroying containers on close;
- `CADRE_SANDBOX_RUNTIME=runsc` (gVisor) or `kata-fc` (Kata/Firecracker) on either `docker` or `docker-pool`;
- or run cadre pods under `runtimeClassName: gvisor` for pod-level isolation.

**Multi-pod isolation (Postgres Row-Level Security).** Separate teams or investment pods can share one Postgres cluster with database-enforced isolation:
```bash
cadre pod create alpha --max-agents 20
cadre pod assign <project-id> alpha
CADRE_POD=alpha CADRE_DB_ROLE=cadre_app cadre serve
```
Connect as a **non-superuser** role (`CADRE_DB_ROLE`) so Postgres RLS policies cannot be bypassed. Firm-wide projects (no pod) remain readable across pods.

**External policy hook.** Set `CADRE_POLICY=opa|cedar|rules` (`CADRE_OPA_URL`, `CADRE_CEDAR_URL`, or `CADRE_POLICY_RULES`) to evaluate firm-owned rules before every tool call. Defaults to `CADRE_POLICY_FAIL=closed` so outages refuse tool execution rather than failing open.

## Model providers

`CADRE_MODEL` takes one provider or a comma-separated failover list: `anthropic`, `bedrock`, `vertex`, `mock`. The gateway retries each provider (honoring `retry-after`) before moving to the next.

| Provider | Configuration |
| --- | --- |
| Anthropic API | `ANTHROPIC_API_KEY`, optional `ANTHROPIC_BASE_URL` |
| Amazon Bedrock | `AWS_REGION`, `AWS_BEARER_TOKEN_BEDROCK` (Bedrock API key), `CADRE_BEDROCK_MODELS` (JSON map from cadre model names to Bedrock model or inference-profile ids) |
| Google Vertex AI | `CADRE_VERTEX_PROJECT`, `CADRE_VERTEX_REGION`, `CADRE_VERTEX_MODELS`, and `CADRE_VERTEX_ACCESS_TOKEN` or a `gcloud` on PATH (the token is refreshed every 45 minutes) |

`CADRE_PLATFORM_EFFORT=1` sends `output_config.effort` to Bedrock and Vertex. `CADRE_PRICES` overrides the per-model price table (USD per million tokens), and unknown models are metered at a conservative fallback price. The Bedrock and Vertex request builders are unit-tested but have not been run against live accounts from this repository, so verify them against current platform documentation.

## Operators, roles and clearances

Create the first operator, and the control room switches from the shared token to per-person tokens:

```bash
cadre operator add alice --role admin --clearance restricted   # prints the token once
cadre operator add bob --role analyst --clearance confidential
cadre operator list
cadre operator disable bob
```

| Role | May change |
| --- | --- |
| `viewer` | Nothing (reads only) |
| `analyst` | Tasks, messages, signals, sources, entities, edges, triggers, theses, specs |
| `pm` | Everything an analyst may, plus approvals (trades and external sends), task decisions, books and positions, scenarios, model routes, limits, project status |
| `compliance` | Restricted lists, wall crossings, spot checks, project status (kill switch) |
| `admin` | Everything, including operators |

**How the rules are enforced.**
- Every API read is filtered by the caller's clearance. Admin and compliance see everything.
- The server sets the identity headers (`x-cadre-user`, role, clearance) from the token. Anything a client sends in those headers is discarded.
- Only SHA-256 hashes of tokens are stored.

**OIDC SSO.** Set `CADRE_OIDC_ISSUER`, `CADRE_OIDC_CLIENT_ID`, `CADRE_OIDC_CLIENT_SECRET`, `CADRE_OIDC_REDIRECT_URL`, `CADRE_OIDC_GROUP_MAP`, and `CADRE_JWT_SECRET` (32+ bytes) to enable authorization code + PKCE sign-in (`GET /auth/oidc/login`) against Okta, Entra ID, Google Workspace, Auth0, or Keycloak. IdP groups map to operator roles and clearances; cadre issues 15-minute JWTs (`CADRE_JWT_TTL_SECS`) backed by an 8-hour HttpOnly refresh cookie (`POST /auth/refresh`). Disabled operators remain locked out.

## Wall crossings

A wall crossing raises one operator's clearance to `restricted` for one project, until it ends. Crossings and their endings are audited at `restricted`.

```bash
cadre wall cross bob --project <id> --reason "joining the Q4 deal team"
cadre wall list --project <id>
cadre wall end <crossing-id>
```

## Books and records

- **Append-only.** Postgres triggers refuse `UPDATE`, `DELETE` and `TRUNCATE` on `events` and on `event_seals`.
- **Hash chain.**
  - The serving orchestrator seals settled events, in id order, into a SHA-256 chain: `hash = sha256(prev_hash | canonical event)`.
  - `cadre audit verify` (or `GET /api/audit/verify`) recomputes the whole chain and reports the first missing or edited event.
  - That catches the one attack the triggers cannot stop: a superuser disabling them.
- **Cloud WORM export & RFC 3161 timestamps (SEC Rule 204-2).** Configure `CADRE_WORM=s3|gcs|dir` (`CADRE_WORM_BUCKET`, `CADRE_WORM_RETENTION_DAYS=2192`, optional `CADRE_TSA_URL`) to export sealed JSONL batches directly to **AWS S3 Object Lock (Compliance Mode)**, **GCS retention lock**, or a read-only directory with third-party `.tsr` timestamp tokens (`cadre worm export|list`, `GET /api/audit/exports`). Local per-day copies via `CADRE_AUDIT_SINK_DIR` also remain supported.
- **Exports.** The Audit view exports CSV and JSONL. `cadre events` prints the log. See [Phases 5–8: Guide & Reference](phases-5-8.md#phase-8-enterprise-security-identity--scale) for all enterprise flags.

## Monitoring

`GET /metrics` serves Prometheus text, behind the same auth as the API:
- running agents, tasks by project and state, spend and budget per project;
- pending approvals, verified and failed claims, open forecasts;
- the undelivered outbox, unsealed audit events, and restricted blocks.

Suggested alerts:
- `cadre_unsealed_events` growing (the sealer is not running);
- `cadre_undelivered_outbox` growing (delivery is failing);
- spend approaching budget;
- any rise in `cadre_restricted_blocks_total`.

## Backup and recovery

- Postgres holds everything that matters. Run continuous WAL archiving with point-in-time recovery (for example pgBackRest, or a managed service's PITR), plus a nightly `pg_dump` kept off-site.
- After a restore, run `cadre audit verify`. A restore to a point in time leaves a chain that verifies up to that point.
- Workspaces (`CADRE_DATA_DIR`) are scratch space. Merged code lives in its repository, and analysis lives in claims and sources.
- Test a restore once a quarter.

## Secrets

- Keep `DATABASE_URL`, model keys, `CADRE_SEC_USER_AGENT` and webhook URLs in your secret manager, mounted as the `cadre-secrets` Secret.
- Rotate operator tokens by disabling the old operator and creating a new one.
- Rotate model keys without downtime by updating the Secret and rolling the Deployment. Leases and step replay make the restart safe.
