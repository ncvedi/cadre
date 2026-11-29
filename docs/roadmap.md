# Cadre Product & Engineering Roadmap

[← Docs Index](README.md) · [Architecture](architecture.md) · [Research OS History](roadmap-superpowered.md)

This roadmap tracks what `cadre` ships today (Phases 0–4) and the next four horizons (Phases 5–8) benchmarked against leading institutional finance AI platforms, general durable agent orchestrators, and internal multi-manager hedge-fund platforms.

## Implementation status (29 November 2026)

Phases 5–8 are implemented and covered by tests against real Postgres with the mock model (152 tests, up from 82). How each feature works and how to configure it is in the **[Platform Guide & Reference](platform-guide.md)**.

| Phase | Shipped | Not done / not yet verified live |
| --- | --- | --- |
| **5** | HTML/PDF/layout-text ingestion with page and table-cell segments; claims cite page, cell and speaker; hybrid FTS + vector search with RRF (pgvector HNSW or exact fallback); deterministic 10-Q/10-K redlines with materiality scoring and `filing_redline` signals; research matrix fan-out with verified-claim cells; side-by-side citation reader (Matrix and Documents views) | OCR for scanned PDFs; neural embeddings tested only against a mock (Voyage client ready) |
| **6** | EDGAR submissions poller (8-K, 10-Q, 10-K, 13D/G, Form 4) with auto-fetch and redline; price/volume poller; transcript and expert-call parsing; MCP pack (market data, warehouse, PB drops); Best-of-N ensembles with a judge and mechanical disagreement report; red-team role with auto-open and scoring; Message Batches with verified extraction sweeps; walk-forward backtests (first-print scoring, P&L, Sharpe) and point-in-time-fenced agent tasks; failure taxonomy; A/B eval comparison | Live Anthropic batch run; agent-mode backtest with a live model |
| **7** | Formula-verified `.xlsx` builder (hardcoded outputs rejected, claim-bound inputs, Rust recalculation, provenance sheet); IC memo export (md, html, docx, pptx, typst); live what-if sizing on the Risk page; factor and covariance risk (shrunk covariance, VaR/CVaR, factor split, clusters, crowding); Reg-T and portfolio margin with house haircuts; PB reconciliation; Slack approval cards, SMTP, Linear, Jira and FIX 4.4 drops; GitHub/GitLab PR merge path | PDF via typst untested (binary absent); GitLab only unit-tested; no LibreOffice cross-check |
| **8** | OIDC SSO with PKCE and JWKS verification, group-to-role mapping, short-lived JWTs and refresh; S3 Object Lock / GCS / directory WORM export with RFC 3161 timestamps; pods isolated by Postgres row-level security with fair-share caps; warm sandbox pool and gVisor/Kata runtime option; OPA, Cedar-agent or local-rules policy hook | SAML (use the IdP's OIDC bridge); RFC 3161 CMS signature verification; live IdP, S3, GCS, Slack, GitHub runs; real gVisor/Kata |

The prerequisite below, a recorded live run against the production Anthropic API, is still open.

---

## Current Baseline (Implemented — Phases 0–4)

| Layer | Shipped Capabilities |
| --- | --- |
| **Orchestration & Durability** | Postgres `FOR UPDATE SKIP LOCKED` batched claims, `LISTEN/NOTIFY` dispatch, cross-process project agent caps, durable step replay, ~150k-token context handoffs, nested transactional budgets, kill switch, git worktree merge queue, 5,000-agent mock load test |
| **Research OS** | Typed entity & supply-chain graph, full-text sources, mechanical claim verification (quote matching + unit/scale normalization + Rust formula recomputation), citation-gated submissions, bitemporal `as_of` metrics, SEC EDGAR filings & XBRL loader, sandboxed `run_python` |
| **Coverage & Decisions** | Signals, filtered triggers with cooldowns, cron schedules, `create_subtasks` fan-out, theses with automated kill-criterion breach escalation, `cadre brief` digest, dated forecasts + Brier/interval calibration + model routing, first-order portfolio risk engine (`ΔΓν` scenarios, margin-call drawdown, ADV liquidity, 13D/13G trade proposals) |
| **Governance & Operations** | Per-person SHA-256 operator tokens with RBAC & clearances, wall crossings, ticker/alias/subsidiary restricted screening, MNPI ingestion flags, quarantined-reader taint lockout, append-only PG trigger + SHA-256 hash chain + local WORM sink, Anthropic / Bedrock / Vertex providers, Docker/K8s manifests, Prometheus `/metrics`, Swiss Archival Control Room UI |

*Immediate prerequisite before Phase 5:* Record a live multi-agent benchmark run against the production Anthropic API (real 10-K filings → verified claims → thesis check) to calibrate prompt/tool friction, real cache hit rates, and real dollar cost per verified note.

---

## Phase 5 — Document Intelligence, Matrix UX & Citation Reader

*Inspired by the strongest document-intelligence workflows (Hebbia Matrix, AlphaSense, Brightwave), backed by Cadre's deterministic Rust verification engine.*

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Research Matrix View (`#/matrix`)** | `cadre-store`, `cadre` | Spreadsheet grid where rows = entities or stored documents (e.g., 40 10-Ks or 25 expert calls) and columns = structured questions/metrics. Fan-out workers populate cells in parallel; every cell stores a mechanically verified `claim_id` rather than unverified text. |
| **Interactive Citation Side-by-Side Reader** | `cadre` (`ui.html`, `api.rs`) | Clicking any verified claim in `#/research`, `#/matrix`, or a deliverable opens a split-pane drawer showing the full source document scrolled and highlighted to the verified byte/page span. |
| **Layout-Preserving PDF & Table Ingestion** | `cadre-gateway`, `cadre-store` | Parse multi-column PDFs, financial statement tables, footnotes, and slide decks while preserving page numbers and bounding-box/cell coordinates so citations point to exact table cells. |
| **Hybrid Semantic + Lexical Retrieval (`pgvector`)** | `cadre-store`, `cadre-gateway` | Add `pgvector` embeddings alongside Postgres FTS on `sources`, `claims`, and `memory`, fused via Reciprocal Rank Fusion (RRF), so conceptual queries match synonymous disclosures across filings. |
| **10-Q / 10-K Redline Diff Engine** | `cadre-core`, `cadre-gateway` | Deterministic section-by-section diffing across consecutive filings (Risk Factors, MD&A, Footnotes, accounting policies) that automatically emits `signals` when material language changes. |

---

## Phase 6 — Live Data Pollers, Test-Time Compute & Harness Engineering

*Turning reactive plumbing into an always-on research machine with systematic evals and empirical compute scaling.*

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Live SEC EDGAR & Market Pollers** | `cadre-agent`, `cadre-gateway` | Built-in background pollers watching EDGAR submissions/RSS (`8-K`, `10-Q`, `10-K`, `13D/13G`, `Form 4` insider trades) and price/volume feeds for tracked entities, pushing `signals` automatically within seconds of publication. |
| **Transcript & Expert-Call Pipeline** | `cadre-store`, `cadre-gateway` | Speaker-attributed ingestion for earnings transcripts (prepared remarks vs. Q&A vs. analyst) and expert-network calls, with automatic `mnpi.rs` screening and clearance/taint tagging on upload. |
| **Turnkey MCP Adapter Pack** | `examples/mcp-*` | Reference stdio/HTTP MCP servers for market/fundamental APIs (Polygon, FMP, FactSet/Bloomberg bridge), internal warehouses (Snowflake, BigQuery, DuckDB), and prime-broker position drop files. |
| **Native Best-of-N & Multi-Model Ensembling** | `cadre-core`, `cadre-agent` | Task option (`ensemble: N`) that spawns N independent workers in isolated sandboxes (optionally across distinct models/prompts) and routes outputs to a **Judge / Synthesizer** agent that reconciles discrepancies and flags disagreements explicitly. |
| **First-Class Red-Team / Bear-Case Role** | `cadre-core` (`role.rs`), `cadre-agent` | Dedicated adversarial `red_team` role triggered automatically on high-stakes theses and position proposals, explicitly scored on surfacing contradicting `sources` and disconfirming `thesis_evidence`. |
| **Anthropic Message Batches API** | `cadre-gateway` | Asynchronous batch provider path (50% lower token cost) for non-urgent overnight sweeps (historical filing extraction, 500-company sweeps, large eval runs). |
| **Walk-Forward Historical Backtest Harness** | `cadre` (`eval.rs`), `cadre-store` | Automated simulation harness that steps a synthetic `as_of` clock quarter-by-quarter over historical filings/metrics, runs research + `make_forecast` + `propose_position` with strict point-in-time isolation, and outputs out-of-sample Brier scores and simulated P&L. |

---

## Phase 7 — Analyst Deliverables, Factor Risk & Engineering Loops

*Bridging verified research directly into PM decision artifacts, risk tickets, and production software workflows.*

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Formula-Verified Excel (`.xlsx`) Builder** | `cadre-gateway`, `cadre-core` | Worker tool for creating/updating `.xlsx` models with live Excel formulas (rejecting hardcoded outputs), verified by deterministic recalculation in sandboxed Python/LibreOffice and binding input cells to verified `claim_id`s. |
| **IC Memo & Tear-Sheet Exporter** | `cadre` | One-click export of a thesis, verified claims, sensitivity tables, and risk impact into institutional PDF (Typst/HTML), `.docx`, or `.pptx` with clickable footnote citations back to the Control Room. |
| **Interactive "What-If" Trade Sizing Simulator** | `cadre` (`ui.html`), `cadre-core` | Live sizing ticket inside `#/risk` where a PM adjusts proposed share/option quantities and sees leverage, theme concentration, 1/5/20-day exit liquidity, 13D/13G flags, and margin-call drawdown recompute instantaneously before approval. |
| **Factor & Covariance Risk Model** | `cadre-core` (`risk.rs`) | Extend first-order beta/theme risk to covariance and factor exposures (VaR/CVaR, idiosyncratic vs. factor risk decomposition, correlation clusters, and crowding overlap). |
| **Prime-Broker Margin Schedules & OMS Reconciliation** | `cadre-core`, `cadre-store` | Configurable PB margin profiles (Reg-T, portfolio margin, liquidity haircuts) plus automated daily position/cash reconciliation against prime-broker drop files. |
| **Production Outbox Delivery Adapters** | `cadre-agent` (`delivery.rs`) | First-class consumers of `outbox` for interactive Slack approval cards, SMTP/MIME `cadre brief` morning emails, Linear/Jira tickets, and FIX/OMS staging drops. |
| **GitHub / GitLab PR & CI Integration** | `cadre-agent` (`verify.rs`) | Allow the merge queue to push feature branches, open PRs with verified evidence summaries, wait on live GitHub Actions checks, and auto-reclaim tasks on human PR review comments. |

---

## Phase 8 — Enterprise Security, Identity & Multi-Pod Scale

*Hardening for multi-manager funds, CISO reviews, and SEC Rule 204-2 compliance audits.*

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **OIDC / SAML SSO + Short-Lived JWTs** | `cadre` (`server.rs`), `cadre-store` | Native Okta / Microsoft Entra / Google Workspace integration mapping IdP groups directly to `cadre` operator roles (`viewer`, `analyst`, `pm`, `compliance`, `admin`) and clearances. |
| **Cloud WORM Object-Lock Sink (SEC Rule 204-2)** | `cadre-store` (`institutional.rs`) | Stream sealed SHA-256 audit batches directly to **AWS S3 Object Lock (Compliance Mode)** or **GCS Bucket Lock** with RFC 3161 external timestamps. |
| **Multi-Pod Isolation via Postgres RLS** | `cadre-store` | Row-Level Security policies per fund/pod so separate investment teams share one cluster with database-enforced information barriers and fair-share concurrency scheduling. |
| **Warm Sandbox Pool & Firecracker / gVisor** | `cadre-gateway` (`sandbox.rs`) | Pre-warmed container/microVM pool eliminating cold-start latency for `run_python`/`run_command`, plus Firecracker or gVisor (`runsc`) backends for untrusted code near MNPI. |
| **OPA / Cedar External Policy Engine** | `cadre-gateway` (`tools/mod.rs`) | Optional policy hook delegating bespoke compliance rules to versioned Open Policy Agent or AWS Cedar policies owned by Legal/Compliance. |

---

## Harness Engineering

In multi-agent systems, the **harness** is everything wrapped around the raw LLM: how context is constructed and compacted, which tools exist and how errors feed back to the model, how work is decomposed and verified, when retries or stronger models trigger, and how outputs are scored against ground truth. At frontier scale, two firms running the exact same Claude model get radically different accuracy and cost depending on harness quality.

`cadre` treats harness engineering as an empirical discipline rather than prompt guesswork:

1. **Deterministic feedback loops:** Instead of asking an LLM to "be careful," the harness rejects uncited figures (`evidence.rs`), broken formulas (`formula.rs`), and failing tests (`verify.rs`) automatically with exact machine-readable error messages so the model self-corrects before a human or reviewer sees it.
2. **Replayable traces (`agent_steps`):** Every failure can be inspected step-by-step in Durable Step Replay and turned into a permanent regression case.
3. **Versioned eval suites (`cadre eval --report`):** Changes to role prompts, tool schemas, context handoff thresholds, or model routing rules are measured quantitatively on accepted rate, ground-truth accuracy, Brier calibration, and cost per verified deliverable.
4. **Harness tooling (Implemented in Phase 6):**
   - **A/B harness comparison (`cadre live compare`):** Diffs two `cadre eval --report` files side-by-side on accepted rate, correct rate, reviewer precision, cost per correct task, attempts, review rounds, and flipped tasks.
   - **Failure-mode taxonomy (`cadre live taxonomy`):** Auto-tags finished sessions (`looped`, `stalled`, `budget_exhausted`, `refused`, `lost_lease`, `citation_rejected`, `reviewer_rejected`, `tool_errors`, `clean`) with exact tokens and dollars burned per mode.

---

## Next Milestones (Live Verification & Remaining Gaps)

Phases 5–8 are implemented and passing 152 Postgres-backed tests with the mock model. Remaining milestones focus on live external validation and the final gaps listed in [Known Limits](platform-guide.md#known-limits):

1. **Live Anthropic API Benchmark Run** — Execute 3–5 real SEC 10-Ks end-to-end through EDGAR → layout ingestion → verified claims → Research Matrix → thesis check and record real cost, cache hit rate, and rejection-loop telemetry.
2. **Live Cloud & SaaS Integration Runs** — Verify Bedrock, Vertex, Voyage embeddings, Anthropic Message Batches, Okta/Entra/Google OIDC, AWS S3 Object Lock / GCS retention, a public RFC 3161 TSA, Slack interactive cards, and GitHub/GitLab PR flows against live accounts.
3. **Real Container Runtime Verification** — Run the warm sandbox pool under real Docker with `runsc` (gVisor) and `kata-fc` (Kata/Firecracker).
4. **Scanned PDF OCR & Cross-Check Tooling** — Add OCR for scanned dataroom PDFs, LibreOffice formula cross-checking, and Typst PDF binary verification.
5. **Native SAML & RFC 3161 CMS Verification** — Native SAML IdP binding (beyond OIDC bridges) and in-process CMS signature verification on `.tsr` timestamp tokens.
