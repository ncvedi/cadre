# Platform Guide & Reference

[← Docs Index](README.md) · [Architecture](architecture.md) · [API, CLI & Config](api-and-cli.md)

This guide covers Cadre's document intelligence, multi-asset core & Vertical Packs, live data & testing harness, institutional deliverables & risk analytics, and enterprise security controls: how each capability works, how to turn it on, and its CLI, API and environment variables. Every item below is covered by tests against a real Postgres with the mock model (**174 Rust tests + 2 Python SDK/MCP tests** in total). External services (Anthropic, Voyage, identity providers, S3/GCS, GitHub, Slack, Linear, Jira, a TSA) are exercised against local mock servers and published test vectors. None has been run against the live service yet; see [Known limits](#known-limits).

---

## Document intelligence

### Layout-preserving ingestion

Documents are parsed into a flat text (which claims quote and search indexes) plus **segments**: headings, paragraphs, table cells (table, row, column), footnotes and transcript turns, each with a page number and, for PDFs, a bounding box.

| Format | Parser |
| --- | --- |
| HTML (EDGAR filings) | Tables become cell segments; CSS page breaks and `<hr>` advance pages; spacer cells (`$`, `)`) are dropped |
| PDF | Positioned text from the content stream (`Tm`/`Td`/`TJ`, font widths, ToUnicode), lines rebuilt from y, two-column gutters detected, tables from aligned x positions, small text at the foot of a page as footnotes |
| Layout text | Form-feed separated pages (as from `pdftotext -layout`), aligned numeric columns as tables |
| Transcripts | Speaker turns with role (executive, analyst, operator, expert, interviewer) and section (prepared remarks, Q&A) |

A verified claim records the **original character span** of its quote and the segment holding it, so the citation says "page 2, table 1, row 1, column 1" or "Raj Patel (executive, prepared remarks)".

- Agents: `add_source` (with `format`), `edgar_fetch_filing` (layout-aware, with `form` for auto-redlining), `read_table`
- API: `POST /api/projects/{id}/documents` (`content` or `content_base64` for PDFs, up to 64 MB), `GET /api/sources/{id}/segments?page=`
- CLI: `cadre docs ingest FILE --project P --kind filing --entity NVDA --published 2026-08-01`

### Hybrid retrieval

Sources are chunked (about 1,200 characters with 200 overlap, on paragraph and sentence boundaries) and embedded. `search_sources` fuses Postgres full-text ranking with vector similarity by **Reciprocal Rank Fusion** (k = 60) and reports how each hit matched (keyword, semantic or both).

- **Embedders:** the default `cadre-hash-v2` is a deterministic, offline embedder: signed feature hashing over stems, character n-grams and canonical finance terms ("net sales", "turnover" and "revenue" share features; "cost of revenue" does not). Set `CADRE_EMBEDDER=voyage` with `VOYAGE_API_KEY` (and optionally `CADRE_VOYAGE_MODEL`) for neural embeddings.
- **pgvector:** when the extension is available the migration adds HNSW indexes (256 and 1,024 dimensions) and search uses them; otherwise search falls back to exact cosine similarity. `docker-compose.yml` uses the `pgvector/pgvector` image.
- API: `GET /api/projects/{id}/search?q=`, `POST /api/embeddings/backfill`; CLI: `cadre docs search P "capex plans"`, `cadre docs reindex`

### Filing redlines

Consecutive filings of the same form are aligned item by item (Risk Factors, MD&A, Controls, Legal, notes, accounting policies). Within each item a longest-common-subsequence diff runs over normalised sentences, with year roll-forwards ignored, and similar removed/added pairs become word-level redlines. Each item is scored for materiality from the size of the change and the language involved: new risk factors, material weakness, going concern, impairments, covenants, export controls, concentration figures that changed. Material changes raise a `filing_redline` signal, which fires matching triggers.

- Agents: `compare_filings`; ingesting a filing whose title starts with the same form as an earlier one redlines it automatically
- API: `POST /api/redlines`, `GET /api/redlines?entity=`, `GET /api/redlines/{id}`; CLI: `cadre docs redline CURRENT [--previous ID]`

### Research matrix and citation reader

A matrix has rows (entities or sources) and columns (questions with a metric). **Run** fans out one analysis task per empty or failed cell. Each worker answers with a verified claim and binds it with `fill_matrix_cell`, or marks the cell `not_found` with a reason. The Control Room's **Matrix** view shows the grid. Clicking a cell or a claim anywhere opens the **side-by-side reader**: the claim's facts on one side, the source scrolled to the highlighted passage on the other. `#/research?claim=<id>` deep-links to it, and memo citations use that link.

- API: `POST/GET /api/projects/{id}/matrices` (`run: true` to start immediately), `GET /api/matrices/{id}`, `POST /api/matrices/{id}/run`, `GET /api/claims/{id}/citation`
- CLI: `cadre docs matrix-create P spec.json --run`, `matrix-run`, `matrix-show` (see `examples/matrix-spec.json`)

---

## Live data, test-time compute & harness engineering

### Pollers

The serving orchestrator polls every `CADRE_POLL_SECS` (default 60):

- **EDGAR** (`CADRE_SEC_USER_AGENT`): submissions for every tracked entity with a CIK (held, under a live thesis, named by a trigger, or `attrs.track = true`). New 8-K, 10-Q, 10-K, SC 13D/13G and Form 4 filings raise `filing` signals (Form 4 also raises `insider_trade`). The first sight of an entity is a silent baseline. `CADRE_EDGAR_AUTOFETCH=1` downloads new 10-Q/10-K filings, parses them with layout and redlines them.
- **Prices** (`CADRE_PRICE_FEED_URL`, returning `[{"ticker", "price", "volume", "as_of"}]`): stores `close_price` and `volume`, raises `price_move` at `CADRE_PRICE_MOVE_PCT` (default 5) and `volume_spike` at 3× the trailing mean.
- **Prime broker** (`CADRE_PB_DROP_DIR`, `CADRE_PB_BOOK`): reconciles the newest `positions_*.csv` once.

CLI `cadre live poll`; API `GET /api/pollers`.

### Transcripts and expert calls

`kind: transcript` or `expert_call` (or `format: transcript`) parses speaker turns. Expert-network material is screened by the MNPI detector on upload and labelled restricted.

### MCP adapter pack

`examples/mcp/` contains stdlib-only Python MCP servers: `market_data.py` (Polygon, FMP, a FactSet/Bloomberg HTTP bridge, or a fixture), `warehouse.py` (read-only SELECT over SQLite, DuckDB, Snowflake or BigQuery), and `prime_broker.py` (PB drop files). Enable them with `CADRE_MCP_CONFIG=examples/mcp/mcp.example.json`. See [examples/mcp/README.md](../examples/mcp/README.md).

### Best-of-N ensembles and the judge

An ensemble creates N independent member tasks, each in its own workspace and sandbox, optionally pinned to different models or prompt variants, plus a **judge** task that depends on all of them. The judge's `ensemble_report` compares members' verified claims by (entity, metric, period): agreements within tolerance, disagreements with every member's value and claim id, and findings only one member made. The judge must resolve each disagreement with evidence.

API `POST /api/projects/{id}/ensembles` (`n`, `models`, `variants`, `tolerance`), `GET /api/ensembles/{id}`; CLI `cadre live ensemble P "title" "goal" --model claude-opus-5-5 --model claude-sonnet-5-5`.

### Red team

The `red_team` role claims `red_team` tasks. The serving orchestrator opens one for each active thesis at or above `CADRE_RED_TEAM_MIN_CONFIDENCE` (default 0.7), each pending position proposal, and each high-stakes analysis awaiting review (`CADRE_RED_TEAM=0` turns this off). A run is scored on verified contradicting claims (2 points each), distinct sources (1 each) and unverified "against" notes (0.5 each). API `GET/POST /api/projects/{id}/red-team`; CLI `cadre live red-team`.

### Message Batches

Batch jobs run through the Anthropic Message Batches API (or a mock without a key) at half price. An **extraction sweep** sends one request per source. Every returned figure is recorded as a claim against its source and verified mechanically, so hallucinated quotes fail and never reach the metric store. API `POST /api/projects/{id}/sweeps`, `GET /api/batches[/{id}]`; CLI `cadre live sweep P name --metric revenue`, `cadre live batch-advance`.

### Walk-forward backtests

The baseline runner (`naive`, `trend`, `seasonal`) steps quarter by quarter. At each step it sees only what the bitemporal store knew then, so later restatements are invisible. It scores each forecast against the **first print** (MAPE, 80% interval coverage, Brier on the up/down call, hit rate) and, given a price metric, simulates long/short returns and a Sharpe ratio. **Agent mode** enqueues tasks fenced at each date: their tools see only sources published by then, `query_metric` is clamped to that date, and live-data tools (EDGAR, `fetch_url`, MCP) are refused. Their `make_forecast` records are scored afterwards. API `POST /api/backtests`, `GET /api/backtests/{id}`; CLI `cadre live backtest examples/backtest.json [--agents P]`, `cadre live backtest-report RUN`.

### Harness tooling

- **Failure taxonomy:** every finished session is tagged `looped`, `stalled`, `budget_exhausted`, `refused`, `lost_lease`, `citation_rejected`, `reviewer_rejected`, `tool_errors` or `clean`, with the tokens and dollars each mode burned and the tools that error most. API `GET /api/projects/{id}/taxonomy`; CLI `cadre live taxonomy P`.
- **A/B comparison:** `cadre live compare a.json b.json` diffs two `cadre eval --report` files (accepted and correct rates, reviewer precision, cost per correct task, attempts, review rounds) and lists tasks whose correctness flipped.

---

## Deliverables, risk & engineering loops

### Formula-verified Excel

`build_workbook` takes a workbook spec whose cells are text, formulas, claim bindings `{"claim": id}` or declared assumptions `{"value": n, "input": true, "note": "..."}`. **Hardcoded outputs are rejected**, and every number a formula reads must be claim-bound or a declared assumption. The model is recalculated in Rust (references, cross-sheet references, ranges, SUM/AVERAGE/MIN/MAX/COUNT/PRODUCT/IF/IFERROR/ROUND/ABS/SQRT/LN/EXP/AND/OR/NOT, comparison and arithmetic) with cycle and error detection. The .xlsx is written with live formulas and their cached values, styled inputs, and a **Provenance** sheet. See `examples/workbook-spec.json`. API `POST /api/projects/{id}/workbooks`; CLI `cadre deliver workbook P spec.json --out model.xlsx`.

### IC memos and tear sheets

A thesis renders as Markdown, print-ready HTML, .docx, .pptx or Typst (PDF when the `typst` binary is installed, via `CADRE_TYPST_BIN`). The memo covers the thesis, mechanism, kill criteria with live state, evidence for and against with clickable citations, red-team findings, forecasts on record and the book's risk. Citation links use `CADRE_PUBLIC_URL`. Agents use `export_memo`; the API is `GET /api/theses/{id}/export?format=docx`; CLI `cadre deliver memo THESIS --format pptx --out memo.pptx`. Artifacts are listed at `GET /api/projects/{id}/artifacts` and in the Documents view.

### What-if sizing

On the **Risk** page, edit target quantities or add a name, and leverage, margin excess and utilisation, fall-to-margin-call, exit liquidity, the worst scenario, new or cleared limit breaches, and 13D/13G proximity recompute as you type. API `POST /api/books/{name}/whatif` (any signed-in role; it changes nothing); CLI `cadre deliver whatif main --change NVDA=110000 --change AMD+=5000@150`.

### Factor and covariance risk

From `close_price` history: Ledoit-Wolf-shrunk covariance, portfolio sigma, parametric VaR/CVaR at 95% and 99%, historical VaR/CVaR, a factor model (market plus theme factors orthogonalised to market) with each name's betas and the factor/idiosyncratic split, marginal and component contributions, correlation clusters, and crowding against `CADRE_CROWDED` (`NVDA:1,MSFT:0.8` or a JSON file). API `GET /api/books/{name}/factor-risk`; CLI `cadre deliver factor main`.

### Prime-broker margin and reconciliation

Margin under **Reg-T** (50/25 long, 150/30 short, short options) and **portfolio margin** (worst loss per underlying on a ±15% grid with delta-gamma for options, a concentration add-on), plus house liquidity (days to exit at 20% of ADV) and concentration haircuts. Reconciliation compares the book with a PB positions CSV and reports quantity and price breaks and names missing on either side. Breaks are posted to the `alerts` outbox. API `GET /api/books/{name}/margin`, `POST/GET /api/books/{name}/recon`; CLI `cadre deliver margin`, `cadre deliver recon main positions_20261128.csv`.

### Delivery adapters

`CADRE_OUTBOX_WEBHOOKS` routes may now be objects: `slack` (incoming webhook, or `token_env` + `channel` for **approval cards with Approve/Reject buttons**), `smtp` (STARTTLS, TLS or plain, for morning briefs), `linear`, `jira`, `fix` (FIX 4.4 NewOrderSingle files with BodyLength and CheckSum, written atomically to an OMS staging directory), and `webhook`. Plain URL strings still work. Slack button presses arrive at `POST /slack/interactions`, which verifies Slack's signature (`CADRE_SLACK_SIGNING_SECRET`), maps the Slack user to an operator (`CADRE_SLACK_USERS={"U0123": "alice"}`), requires pm or admin, and records the decision.

### Pull requests

With `cadre deliver pr-settings P --provider github --repo owner/app --remote origin [--auto-merge]` (or GitLab), the merge queue rebases and tests as before, then pushes the branch and opens a PR whose description carries the reviewed summary and evidence. The queue then watches the PR. Requested changes, including line comments, send the task back to a worker with the comments as review notes. Failing CI sends it back with the failure. A pushed rework updates the PR. With auto-merge, an approved PR with green checks is merged by the queue; otherwise a person merges it on the host. Tokens: `GITHUB_TOKEN` / `GITLAB_TOKEN`; API bases `CADRE_GITHUB_API` / `CADRE_GITLAB_API`.

---

## Enterprise security, identity & scale

### OIDC SSO and short-lived tokens

`GET /auth/oidc/login` runs authorization code flow with PKCE (S256), state and nonce against any OIDC provider (Okta, Entra ID, Google Workspace, Auth0, Keycloak). The ID token is verified against the provider's JWKS (RS/ES/PS algorithms), issuer, audience, expiry and nonce. Groups map to a role and clearance through `CADRE_OIDC_GROUP_MAP`; a user in several groups gets the most privileged role and the highest clearance, and a user in none is refused. cadre then issues an HS256 access token (`CADRE_JWT_TTL_SECS`, default 15 minutes) and an HttpOnly refresh cookie (default 8 hours, `POST /auth/refresh`). A disabled operator of the same name stays locked out. Settings: `CADRE_OIDC_ISSUER`, `CADRE_OIDC_CLIENT_ID`, `CADRE_OIDC_CLIENT_SECRET`, `CADRE_OIDC_REDIRECT_URL`, `CADRE_OIDC_GROUPS_CLAIM`, `CADRE_JWT_SECRET` (32+ bytes). SAML-only providers connect through their OIDC bridge.

### Write-once audit export (SEC Rule 204-2)

Sealed audit batches are exported in chain order as JSON lines. Each line carries the event, its previous hash and its hash, so the archive re-verifies on its own. Each batch is optionally timestamped by an **RFC 3161** TSA over its SHA-256 (`CADRE_TSA_URL`; the `.tsr` is stored beside the batch), then uploaded to **S3 with Object Lock** in Compliance mode (SigV4 signed, `Content-MD5`, retain-until set by `CADRE_WORM_RETENTION_DAYS`, default 2,192 days; S3-compatible stores via `CADRE_WORM_ENDPOINT`), to **GCS** with an object retention lock, or to a read-only directory. Settings: `CADRE_WORM=s3|gcs|dir`, `CADRE_WORM_BUCKET`, `CADRE_WORM_PREFIX`, `CADRE_WORM_REGION`, AWS credentials, `GCS_ACCESS_TOKEN` (else the metadata server), `CADRE_WORM_DIR`. CLI `cadre worm export|list`; API `GET /api/audit/exports`.

### Multi-pod isolation (Postgres row-level security)

`cadre pod create alpha --max-agents 20` and `cadre pod assign PROJECT alpha`. A pod-scoped process (`CADRE_POD=alpha`) sets `cadre.pod` on every connection. Row-level security policies on projects and every project-scoped table (tasks, agents, events, sources, claims, memory, messages, outbox, approvals, triggers, theses, forecasts, matrices, artifacts, ensembles, red-team runs, batches, PRs) then hide other pods' data in the database and refuse writes into it. Firm-wide projects (no pod) are visible to every pod, and an unscoped session sees everything, so unpodded deployments behave as before. **Connect as a non-superuser** (`CADRE_DB_ROLE`), because superusers bypass row-level security. A pod-scoped orchestrator also honours the pod's fair-share agent cap.

### Warm sandbox pool, gVisor and Firecracker

`CADRE_SANDBOX=docker-pool` keeps `CADRE_SANDBOX_POOL` (default 4) hardened containers running, each with its own slot directory. A session copies the workspace in, syncs changes back after every command, and on close kills leftover processes, wipes the slot and returns the container. A container whose cleanup fails is destroyed. `CADRE_SANDBOX_RUNTIME=runsc` (gVisor) or a Kata/Firecracker runtime (`kata-fc`) applies to both the plain and pooled Docker sandboxes.

### External policy engine

Before a tool runs, after the built-in checks, the call can go to `CADRE_POLICY=opa` (`CADRE_OPA_URL`, `CADRE_OPA_PATH`), `cedar` (a Cedar authorization agent at `CADRE_CEDAR_URL`) or `rules` (an ordered JSON rule file at `CADRE_POLICY_RULES`, matched on tool globs, role, label, task kind, taint and argument contents). The engine receives the tool, arguments, agent role, label, taint, task and project. Every decision is logged with the policy version. If the engine is unreachable, calls are refused (`CADRE_POLICY_FAIL=closed`, the default) or allowed (`open`).

---

## Known limits

Run against local mocks, published test vectors or fakes only; **not yet run against the live service**:

- Anthropic Message Batches and Voyage embeddings
- Okta, Entra ID and Google OIDC
- AWS S3 Object Lock and GCS retention
- a public RFC 3161 TSA
- GitHub, Slack, Linear and Jira
- real Docker runtimes (the warm pool is tested against a fake `docker` binary; gVisor and Kata were not available)

Further gaps:

- **GitLab:** only unit-tested. The GitHub path is tested end to end against a mock API and a real local git remote.
- **RFC 3161:** cadre verifies the DER `TimeStampResp` status, CMS `SignedData` OID, and SHA-256 imprint in-process (`verify_tsr_in_process`); full X.509 certificate-chain validation against a live TSA root remains external (`openssl ts -verify`).
- **PDF:** no OCR (scanned PDFs are refused with a message). Rotated text is placed by origin only. Type3 glyph procedures are not interpreted.
- **Hashing embedder:** lexical-semantic, not neural. Use Voyage for conceptual recall across very different wording.
- **Workbook engine:** covers the functions listed above, not all of Excel. There is no LibreOffice cross-check (not installed on the build machine).
- **PDF memos:** need the `typst` binary (not installed on the build machine, so untested). HTML prints to PDF from any browser.
- **Portfolio margin:** a transparent approximation (delta-gamma on a price grid), not a regulator-certified TIMS implementation.
- **Pod fair-share caps:** enforced by pod-scoped orchestrators. A single unscoped orchestrator serving several pods enforces project caps only.
- **Agent-mode backtests:** queued and scored against the store, but not yet run with a live model.
- **Browser coverage:** the Matrix, Documents, citation reader and Risk (what-if, factor, margin, recon) views were checked in a browser. The SSO sign-in button was not tested against a real identity provider.
