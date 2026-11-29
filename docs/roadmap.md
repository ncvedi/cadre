# Cadre Engineering Roadmap

[← Docs Index](README.md) · [Architecture](architecture.md) · [Platform Guide & Reference](platform-guide.md)

This document tracks **only unimplemented work** — every capability already built and verified (152 Postgres-backed tests with the mock model) is documented in the **[Platform Guide & Reference](platform-guide.md)**, **[Research, Coverage & Decisions](research-and-decisions.md)**, and **[Architecture](architecture.md)**.

The roadmap is organized around four workstreams:
- **Live Verification & Core Hardening** — closing the gap between mock-verified correctness and real production runs across live models, messy filings, and real external services.
- **Track A — Fundamental, Multi-Manager & Thematic Desks** *(Citadel Equities, Point72, Situational Awareness, Millennium, Coatue)*
- **Track B — Quant Trading, Market Making & Systematic Desks** *(Jane Street, HRT, Optiver, Citadel Securities, Jump, Two Sigma)*
- **Cross-Cutting Platform Plane** — air-gapped inference, SDKs, streaming ergonomics, harness engineering, and CISO/enterprise hardening.

---

## Live Verification & Core Hardening

*Closing every known mock-only verification gap before firm-wide production deployment.*

| Item | Target Crates | Specification |
| --- | --- | --- |
| **Live Production Anthropic API Benchmark** | `cadre`, `cadre-core`, `cadre-gateway` | Execute 5–10 real public SEC 10-Ks/10-Qs end-to-end (EDGAR → layout ingestion → Research Matrix → redline → formula-verified Excel → thesis check), record real cost/cell, cache hit rate, and first-pass verification rate, and tune `evidence.rs` / `pdf.rs` for messy real-world iXBRL tables, footnote superscripts, non-breaking spaces, and bps/percentage wording. |
| **TOC & Section-Targeted Document Navigation** | `cadre-gateway`, `cadre-store` | Add `list_sections`, `read_section`, and `search_within_source` tools so agents navigate 150–400 page filings by table of contents and item headers without dumping raw chunks or burning context before the 150k handoff threshold. |
| **Live Cloud Model Provider Runs (Bedrock & Vertex)** | `cadre-gateway` | Run and record end-to-end live sessions against Amazon Bedrock and Google Vertex AI (including prompt caching, extended thinking, and `CADRE_PLATFORM_EFFORT=1`). |
| **Live Batch & Neural Embedding Runs** | `cadre-gateway`, `cadre-agent` | Run and verify live Anthropic Message Batches sweeps and live Voyage neural embeddings (`CADRE_EMBEDDER=voyage`) over real filing corpora. |
| **Live Enterprise SaaS & Cloud Integration Runs** | `cadre`, `cadre-agent`, `cadre-gateway` | Run end-to-end verification against live Okta, Microsoft Entra ID, and Google Workspace OIDC (including Control Room SSO UI flow), AWS S3 Object Lock (Compliance Mode), GCS retention lock, Slack interactive Approve/Reject cards, Linear, Jira, SMTP, and GitHub PRs. |
| **End-to-End GitLab PR Automation** | `cadre-agent` (`codehost.rs`) | Expand GitLab PR/MR path from unit tests to full end-to-end integration tests covering branch push, MR creation, review comment rework loops, pipeline checks, and auto-merge. |
| **RFC 3161 TSA Live Run & In-Process CMS Verification** | `cadre-agent` (`worm.rs`) | Verify against a live public RFC 3161 TSA and implement in-process cryptographic CMS signature verification on stored `.tsr` timestamp tokens (removing external `openssl ts -verify` dependency). |
| **Real Docker, gVisor & Kata Sandbox Verification** | `cadre-gateway` (`sandbox.rs`) | Validate the pre-warmed `docker-pool` against a real Docker daemon, real `runsc` (gVisor), and real `kata-fc` (Kata/Firecracker) runtimes under load and crash recovery. |
| **Live Agent-Mode Walk-Forward Backtests** | `cadre-agent` (`backtest.rs`) | Execute full multi-quarter agent-mode backtests against a live LLM under point-in-time tool fencing and publish out-of-sample calibration and P&L telemetry. |
| **Typst PDF Binary & LibreOffice Formula Cross-Check** | `cadre-gateway` (`memo.rs`, `office.rs`) | Verify native PDF IC memo rendering with the `typst` binary installed and add headless LibreOffice recalculation cross-checking alongside the Rust spreadsheet engine. |
| **PDF Parser Completeness** | `cadre-gateway` (`pdf.rs`) | Support rotated text placement beyond origin-only coordinates and interpret Type3 glyph procedures (in addition to scanned-PDF OCR under Track A4). |
| **Unscoped Multi-Pod Fair-Share Caps** | `cadre-agent` (`orchestrator.rs`) | Enforce per-pod fair-share concurrency caps even when a single unscoped orchestrator serves multiple pods simultaneously. |
| **Regulator-Certified Portfolio Margin Parity** | `cadre-core` (`margin.rs`) | Upgrade portfolio margin beyond the delta-gamma price-grid approximation to support full TIMS / OCC / SPAN / ISDA SIMM margin methodologies. |
| **Librarian & Dedicated Auditor Roles** | `cadre-core` (`role.rs`), `cadre-agent` | Add built-in `librarian` (curating, deduplicating, and verifying institutional memory/entity aliases) and `auditor` (continuous compliance/evidence sampling) roles. |

---

## Track A — Fundamental, Multi-Manager & Thematic Desks
*Built for equity/credit analysts, sector PMs, thematic researchers, forensic analysts, and central risk teams at multi-manager and fundamental L/S funds.*

### A1. Financial Modeling & Excel-Native Workflows

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Template-Preserving Excel Patcher (`patch_workbook`)** | `cadre-gateway` (`office.rs`), `cadre-core` (`sheet.rs`) | Open an analyst's *existing* multi-tab `.xlsx` operating model, patch only designated cells/periods from verified claims, preserve all styles, colors, charts, macros, named ranges, and formulas, write the `claim_id` + Control Room deep-link into each Excel cell comment/note, and output a cell-by-cell diff. |
| **LibreOffice Headless Parity & Formula Audit Gate** | `cadre-gateway` (`sandbox.rs`, `office.rs`) | Evaluate full Excel function coverage (`XLOOKUP`, `INDEX/MATCH`, `IRR`, `XNPV`, `SUMIFS`, `OFFSET`, dynamic arrays) inside a networkless sandbox container, verify zero `#REF!`/`#DIV/0!`/`#VALUE!`/`#NAME?` errors, and diff old vs. new output tabs. |
| **Excel Add-In & Live Provenance Functions** | `integrations/excel-addin` | Office.js / xlwings add-in providing `=CADRE.METRIC("NVDA","revenue","2026-Q3")` and `=CADRE.CLAIM(id)` with a right-hand Excel task pane opening Cadre's highlighted source citation directly inside Excel. |
| **Automated 3-Statement Consistency Gate** | `cadre-core` (`sheet.rs`) | Mechanical pre-review verifier asserting accounting identities: Balance Sheet balances (`Assets == Liabilities + Equity`), Cash Flow ending cash reconciles to BS cash, Net Income ties across IS/CF/Retained Earnings, and share count reconciles diluted EPS. |
| **GAAP ↔ Non-GAAP & Accounting Bridge Extractor** | `cadre-core` (`evidence.rs`), `cadre-gateway` | Automatically extract and reconcile management's Non-GAAP adjustments (SBC, amortization, restructuring, one-time legal charges) across quarters so recurring add-backs surface immediately. |
| **Multi-Scenario Sensitivity & Football-Field Generator** | `cadre-gateway` (`office.rs`, `memo.rs`) | Build live 2-way sensitivity tables (WACC vs. terminal growth; ASP vs. wafer capacity) and valuation football fields (DCF, EV/EBITDA, P/E, Sum-of-the-Parts) bound to verified comps and declared assumptions. |
| **Cap Table, Debt Maturity & Covenant Waterfall** | `cadre-core` (`layout.rs`), `cadre-store` | Extract every debt tranche from 10-K footnotes and credit agreements (coupon, floating spread, maturity, seniority, maintenance covenants, change-of-control triggers) into a verified credit waterfall. |
| **Calendarization & Point-in-Time FX Normalization** | `cadre-core`, `cadre-store` | Automatically align mismatched fiscal calendars (e.g., Jan FY vs. Sep FY vs. Dec FY) and convert non-USD figures (TWD/JPY/EUR) using point-in-time FX rates inside every Research Matrix. |

### A2. Earnings Night & Event-Driven "4:05 PM War Room"

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **<60-Second Beat / Miss / Guidance Flash Engine** | `cadre-agent` (`pollers.rs`), `cadre-gateway` | Poll EDGAR 8-K (Item 2.02) and IR press-release feeds at 5-second cadence during earnings windows; emit a verified **Actual vs. House vs. Consensus** flash table (revenue, segments, margins, EPS, next-quarter & FY guidance) straight to Slack/Teams in under a minute. |
| **Live Earnings Call Streaming Fact-Checker** | `cadre-gateway`, `cadre-store` | Ingest live audio/transcript streams (Whisper/Deepgram or vendor websocket), attribute speakers in real time, and flag in-flight whenever management contradicts prior-quarter statements, changes KPI definitions, or evades analyst questions. |
| **Guidance Track-Record & Management Credibility Ledger** | `cadre-store`, `cadre-core` | Track every historical management guidance range against eventual actuals (beat %, raise/lower cadence, sandbagging ratio) per issuer and per CEO/CFO. |
| **Earnings Tone, Q&A Evasion & Topic-Omission Scorer** | `cadre-core` (`redline.rs`, `transcript.rs`) | Compare prepared remarks vs. Q&A sentiment, hedging frequency, analyst follow-up intensity, and KPIs dropped after consecutive quarters of disclosure. |
| **Instant Overnight "What Changed" Deck & Morning Tear Sheet** | `cadre-gateway` (`memo.rs`), `cadre` | Auto-generate a 2-page morning tear sheet for every covered issuer that reported overnight, combining the flash table, 10-Q redlines, updated kill-criterion statuses, and Excel model diff. |

### A3. Variant Perception, Consensus & Valuation Ledger

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **First-Class `actual` / `house` / `consensus` / `whisper` Series** | `cadre-store`, `cadre-gateway` | Extend `metric_points` with a `series_kind` dimension (`actual`, `consensus_mean`, `consensus_high/low`, `house`, `guidance_mid`, `whisper`) so every query, matrix cell, and thesis natively computes `% vs. Street`. |
| **Visible Alpha / FactSet / Bloomberg / CapIQ Adapters** | `examples/mcp/` | Production MCP connectors for granular consensus KPIs, estimate revision velocity, and multi-broker estimate dispersion. |
| **Probability-Weighted Bull / Base / Bear Valuation Engine** | `cadre-store`, `cadre-core` | Attach scenario probabilities, target multiples, upside/downside skew, IRR, and risk/reward ratios to every thesis, recomputing expected value automatically as prices or verified KPIs change. |
| **Catalyst Calendar & Pre/Post-Event Automation** | `cadre-store`, `cadre-agent` | Track earnings, investor days, FDA PDUFA dates, FERC rulings, product launches, and lockups; auto-schedule T-5 pre-catalyst prep and T+0 post-catalyst debrief tasks. |
| **Sell-Side Revision & Narrative Drift Tracker** | `cadre-store`, `cadre-gateway` | Track broker target prices, ratings, and bull/bear debates across ingested sell-side PDFs and alert when axed analysts flip stance or revise outer-year estimates. |

### A4. Multimodal Primary Research, Alt-Data & Supply-Chain Propagation

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Vision + OCR PDF & Chart Citation Pipeline** | `cadre-gateway` (`pdf.rs`), `cadre` (`ui.html`) | Render scanned PDFs, investor-day slide decks, broker charts, and engineering diagrams to PNGs; extract tables/series via OCR + multimodal models; store normalized page bounding boxes so the Citation Reader highlights the exact chart/table region visually on the rendered page. |
| **Ambient Email / IMAP / Box / SharePoint Ingestion Drop** | `cadre-agent` (`pollers.rs`) | Dedicated firm address (`research@cadre.firm`) and Box/SharePoint watcher that auto-ingests forwarded broker PDFs and transcripts, runs MNPI/restricted screening, tags entities, indexes into `pgvector`, and fires triggers. |
| **Expert-Network Lifecycle & Cross-Examination Matrix** | `cadre-core` (`transcript.rs`), `cadre-store` | Ingest Tegus, AlphaSense, Third Bridge, and GLG transcripts with mandatory MNPI chaperone workflow and generate Cross-Expert Contradiction Matrices comparing claims across 20+ industry experts. |
| **Automated Multi-Hop Supply-Chain Shock Propagation** | `cadre-store`, `cadre-agent` | When a supplier, customer, or competitor reports a material shift, automatically walk `entity_edges` (up to 6 hops), identify impacted holdings/watchlist names, and fan out read-through analysis tasks. |
| **Physical-World & Non-US Filing Connectors** | `cadre-agent` (`pollers.rs`), `examples/mcp/` | Pollers and parsers for **Taiwan MOPS monthly revenue reports**, **FERC / ERCOT / PJM interconnection queues**, **EPA/state data-center power permits**, **FDA / ClinicalTrials.gov**, **USPTO patents**, and **customs/bill-of-lading manifests**. |
| **Alt-Data MCP Connectors** | `examples/mcp/` | Read-only adapters for credit-card panels, web/app traffic, job-posting velocity, GitHub/cloud pricing trackers, and satellite/AIS imagery feeds — with automatic point-in-time publication lag enforcement for backtests. |

### A5. Forensic Accounting, Idea Generation & PM Behavioral Analytics

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Automated Forensic Accounting & Short-Screen Suite** | `cadre-core` (`redline.rs`), `cadre-agent` | Scan every 10-K/10-Q for DSO/inventory vs. revenue divergence, cash conversion deterioration, capitalized-cost spikes, off-balance-sheet leases, related-party footnotes, auditor switches, CFO/CAO departures, and deleted risk disclosures. |
| **Idiosyncratic Alpha vs. Factor Attribution** | `cadre-core` (`factor.rs`), `cadre-store` | Decompose proposed trades, live books, and historical theses into market/sector/style/crowding factor P&L vs. pure stock-selection **idiosyncratic Sharpe**. |
| **PM & Analyst Skill Attribution Ledger** | `cadre-store`, `cadre` | Separate research accuracy (KPI forecast Brier/MAPE), idea selection (alpha of recommended names), sizing skill (conviction-weighted vs. equal-weight), and entry/exit timing across both humans and agent roles. |
| **Interactive Mid-Flight Matrix & Thesis Steering** | `cadre` (`ui.html`, `api_docs.rs`) | Select specific matrix cells or a thesis section in the UI and issue a natural-language correction (*"exclude SBC from operating margin and re-run for TSM and MU"*) to patch only those cells. |
| **Structured Pre-Mortem & Mandatory Red-Team IC Gate** | `cadre-store`, `cadre-agent` | Enforce IC governance where theses cannot advance to `conviction` or attach to trade proposals above a configured NAV threshold until a `red_team` run completes and the PM explicitly addresses every verified bear claim. |

### A6. Multi-Manager Pod Risk, Borrow & Regulatory Surveillance

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Pod Drawdown-Stop Governance** | `cadre-core` (`risk.rs`), `cadre-store` | Encode mechanical pod drawdown ladders (e.g., `-3%` alert + review, `-5%` gross cap cut 50%, `-7%` freeze proposals) directly into risk checks and `propose_position` gates. |
| **Short Borrow, Locate Cost & Squeeze Risk** | `cadre-agent` (`recon.rs`), `cadre-core` (`risk.rs`) | Ingest daily prime-broker borrow-rate / availability CSVs (`GC` vs. `HTB`, borrow bps, recall risk, short interest % of float, days-to-cover) and surface squeeze/recall exposure on `#/risk` and every short proposal. |
| **Earnings-Gap & Binary Event Stress Grid** | `cadre-core` (`risk.rs`) | Compute implied single-day earnings moves (from ATM straddle pricing) across every holding reporting in the next 14 days to quantify simultaneous gap risk. |
| **Global Cross-Pod Ownership & Short-Disclosure Guard** | `cadre-store`, `cadre-core` | Aggregate ownership firm-wide across all pods to enforce US 13D/13G/Section 16, **13F**, **HSR antitrust thresholds**, **EU/UK 0.1%/0.5% net short-position reporting**, and issuer poison-pill caps. |
| **Soft-Dollar / Research-Vote / Broker Attribution Ledger** | `cadre-store`, `cadre` | Track which sell-side research inputs and expert calls actually contributed verified claims to profitable theses to inform quarterly broker vote allocations. |

---

## Track B — Quant Trading, Market Making & Systematic Desks
*Built for quant researchers, quant developers, options/ETF/delta-one traders, and trading-systems engineers at market-making and systematic trading firms.*

### B1. Anti-Overfitting Research Harness & Experiment Governance

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **OS / Cryptographic Holdout Data Vault** | `cadre-agent`, `cadre-gateway` (`sandbox.rs`) | Restrict agent sandboxes strictly to `train`/`validation` partitions with zero filesystem, network, or SQL visibility into `holdout`. A privileged deterministic Rust evaluator runs submitted signal artifacts on `holdout`, returns bounded summary metrics, and decrements a strict per-project holdout-query budget. |
| **Global Trial Registry & Multiple-Testing Accounting** | `cadre-core` (`backtest.rs`), `cadre-store` | Log every hypothesis, parameter sweep, and feature trial run under a project (human or agent) and automatically compute **effective independent trial count**, **Deflated Sharpe Ratio (DSR)**, **Probability of Backtest Overfitting (PBO)**, and **Benjamini-Hochberg FDR**. |
| **Static Lookahead & Data-Leakage Linter** | `cadre-gateway` | AST and SQL static analyzer run mechanically before every backtest to reject non-causal operations (`shift(-1)`, centered rolling windows, full-sample normalization/PCA, unlagged fundamentals, future join timestamps). |
| **Point-in-Time Universe & Survivorship-Bias Enforcer** | `cadre-store`, `cadre-gateway` | Enforce survivorship-bias-free universes (delisted equities, historical index constituents, ticker reuses, splits/dividends, exchange halts) automatically at the data-loader boundary. |
| **Feature Lineage DAG & Orthogonalization Checker** | `cadre-store`, `cadre-core` | Track candidate and production alpha features as a versioned DAG and compute marginal Sharpe, correlation to existing production signals, and net portfolio contribution prior to promotion. |
| **Transaction-Cost, Slippage & Capacity Simulator** | `cadre-core` (`backtest.rs`) | Score every candidate alpha net of half-spread + queue-position fill probability (passive/MM) or square-root market impact + borrow + exchange fees across multiple AUM / notional tiers. |
| **Automated Regime, Tail & Latency-Jitter Stress Slicing** | `cadre-agent` (`backtest.rs`) | Automatically slice every backtest across volatility deciles, FOMC/CPI days, open/close auctions, quarter-end rebalances, historical vol shocks, and synthetic latency-jitter injection (+50µs / +1ms / +10ms). |

### B2. Distributed High-Performance Compute & Quant Data Planes

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Pluggable Cluster `SandboxProvider` (SLURM / Ray / K8s Jobs / Nomad)** | `cadre-gateway` (`sandbox.rs`) | Dispatch heavy agent compute (tick backtests, ML training, large C++ builds) to SLURM, Ray, Kubernetes GPU/CPU Jobs, or Nomad with resource quotas, preemption handling, and live log streaming into Durable Step Replay. |
| **Zero-Copy Read-Only Quant Data Mounts** | `cadre-gateway`, `examples/mcp/` | Mount petabyte-scale read-only **Parquet / Apache Arrow** lakes, **ClickHouse**, **kdb+/q**, **ArcticDB**, and **DuckDB** views into worker sandboxes with strict row/byte scan caps and query timeouts. |
| **Bit-Reproducible Experiment Fingerprinting** | `cadre-store`, `cadre-agent` | Stamp every run with `(git_sha, container_digest, uv/nix_lock_hash, data_snapshot_id, rng_seed, hardware_arch)` for bit-exact reproducibility years later. |
| **Multi-Resource Compute Budgets** | `cadre-store` (`board.rs`) | Extend atomic nested dollar budgets (`project → goal → subtask`) to also meter and enforce caps on **GPU-hours, CPU-core-hours, and warehouse bytes scanned**. |

### B3. Ultra-Low-Latency Production Code & Release Safety

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Microbenchmark & Tail-Latency Regression Gate** | `cadre-agent` (`verify.rs`) | Run pinned-CPU microbenchmarks (`criterion`, Google Benchmark, `perf stat`) on base vs. branch before review/merge and auto-reject regressions in **p50/p99/p99.9 latency, hot-path heap allocations, L1/LLC cache misses, or binary size**. |
| **Historical Market-Data Replay Diff Gate (PCAP / ITCH / OUCH)** | `cadre-agent` (`verify.rs`) | Replay full historical exchange captures through base vs. candidate binaries and mechanically diff every emitted order, cancel, fill, state transition, and theoretical mark before human review. |
| **Formal Verification, Sanitizers & Fuzzing Gate** | `cadre-agent` (`verify.rs`) | First-class pre-review verification steps for **ASan/TSan/UBSan/MSan**, **libFuzzer/AFL++**, **Kani/Prusti (Rust)**, **CBMC**, and **Hypothesis/QuickCheck**, returning minimized counterexamples to the worker. |
| **Numerical Stability & Arbitrage-Free Surface Verifier** | `cadre-core`, `cadre-agent` | Automated checks for pricing/options code: analytic vs. bump-and-revalue Greeks, put-call parity, **calendar and butterfly arbitrage-free** vol surfaces, and extreme-input fuzzing (near-zero expiry, zero/negative rates, `NaN`/`Inf`/subnormals). |
| **VCS & Code-Review Diversity (Mercurial, Phabricator, Gerrit, Air-Gapped GitLab)** | `cadre-gateway`, `cadre-agent` (`codehost.rs`) | Abstract workspace branching (`GitWorktree` / `HgShare` with feature trees) and code-review loops beyond GitHub to support **Mercurial (`hg`)**, **Phabricator/Differential**, **Gerrit**, and self-hosted GitLab. |
| **C++ / OCaml / Rust LSP & Remote Build-Cache Tools** | `cadre-gateway` (`tools/`) | Expose structured `clangd`, `rust-analyzer`, and `ocaml-lsp` tools (go-to-definition, find-references, type diagnostics) plus shared `sccache`/`bazel`/`dune` remote build caches for multi-million-line monorepos. |

### B4. Exchange Specs, Microstructure & Live Desk Ops Automation

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Exchange Protocol Spec Diff & Parser PR Engine** | `cadre-core` (`redline.rs`), `cadre-agent` (`codehost.rs`) | Watch exchange spec updates (**CME MDP3/iLink3, Nasdaq ITCH/OUCH, CBOE BOE/PITCH, Eurex EOBI/ETI, ICE, FIX/SBE**), diff new message types/fields/enums, open automated parser PRs with wire-level replay tests, and route to QDs for review. |
| **Monthly Exchange Fee & Rebate Impact Simulator** | `cadre-gateway` (`pdf.rs`), `cadre-core` (`redline.rs`) | Ingest updated exchange fee-schedule PDFs, redline maker/taker tiers and volume add-ons, simulate new rates against the firm's last 30 days of actual drop-copy fills, and output exact dollar impact per strategy and venue. |
| **Live Desk Incident & P&L Break Triage Swarm** | `cadre-agent`, `cadre-gateway` | Trigger on order-reject spikes, risk-gateway trips, inventory skew, or unexplained P&L residuals; read-only swarm correlates recent deploys, exchange status feeds, drop-copy logs, and market ticks to deliver a ranked root-cause brief + minimal repro test. |
| **Options Corporate-Action, OCC Memo & Dividend/Borrow Guard** | `cadre-agent` (`pollers.rs`), `cadre-store` | Watch OCC memos, spin-offs, special dividends, rights offerings, and borrow spikes; verify contract multiplier/strike adjustments and flag unadjusted marks prior to market open. |
| **Market-Making Regulatory & Surveillance Audit** | `cadre-agent` (`worm.rs`), `cadre-core` | Daily checks for **SEC Rule 15c3-5** pre-trade risk limit coverage, self-trade/wash-trade/layering pattern alerts, and **CAT / MiFID II RTS 25** order-audit completeness and clock-sync drift sealed into the WORM archive. |

---

## Cross-Cutting Platform Plane

### C1. Air-Gapped Model & Inference Plane

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **OpenAI-Compatible Private / Local `ModelProvider`** | `cadre-gateway` (`model/`) | First-class provider for self-hosted **vLLM, SGLang, TensorRT-LLM, NIM, or internal LiteLLM proxies** on private GPU clusters with tool-calling, reasoning token capture, and custom pricing tables. |
| **Zero-Egress Air-Gap Self-Test Mode (`CADRE_AIRGAP=1`)** | `cadre`, `cadre-gateway` | Startup self-test and runtime egress guard proving zero public DNS or non-allowlisted VPC endpoints are reachable. |
| **Dynamic Cost / Latency / Complexity Model Router** | `cadre-gateway`, `cadre-agent` | Route boilerplate extraction/triage to fast/local models, modeling/coding to mid-tier models, and final judgment/review to frontier models — tuned empirically from calibration and failure taxonomy telemetry. |
| **Grammar / Schema-Constrained Structured Decoding** | `cadre-gateway` (`model/`) | Enforce JSON Schema / regex grammars on extraction, matrix-cell, and redline outputs on supported backends to eliminate malformed tool calls. |
| **Prompt-Cache Prefix Optimizer & Telemetry** | `cadre-gateway`, `cadre` | Pin stable system prompts, entity context, and large document prefixes for maximum KV-cache reuse across Anthropic, Bedrock, Vertex, and vLLM, exposing per-role cache hit rates and effective $/task. |

### C2. Analyst, Quant & Developer Ergonomics

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Native Python SDK (`cadre-py`) & Jupyter / Marimo Widgets** | `sdk/python/` | `from cadre import Desk` — launch matrices, ensembles, backtests, or workbook patches from Python notebooks and return Pandas/Polars DataFrames with embedded `claim_id`s and clickable provenance widgets. |
| **TypeScript & Rust Client SDKs** | `sdk/ts/`, `crates/cadre-client` | Typed API clients for embedding Cadre workflows inside internal firm portals, OMS UIs, and automation pipelines. |
| **Real-Time WebSocket / SSE Streaming Control Room UI** | `cadre` (`server.rs`, `ui.html`) | Replace polling with server-sent events / WebSockets so operators watch agent reasoning, tool calls, matrix cells, and backtest curves stream live. |
| **Interactive Mid-Flight Steering ("Pause / Nudge / Inject")** | `cadre` (`api.rs`, `ui.html`), `cadre-agent` | Pause any running agent session, inject a mid-flight course correction or approve/modify a tool call live, and resume without losing checkpoints or context. |
| **Zero-CLI Drag-and-Drop Intake & Playbook Builder** | `cadre` (`ui.html`, `api_docs.rs`) | Drag PDFs/Excel/CSVs directly into the browser; create Matrices, Ensembles, Backtests, and Pollers from UI forms; ship reusable one-click Playbooks (*Earnings Flash*, *10-K Forensic Deep Dive*, *Alpha Holdout Validation*, *Exchange Spec Upgrade*). |
| **Microsoft Teams & Bloomberg IB Adapters** | `cadre-agent` (`delivery.rs`) | Interactive **Microsoft Teams Adaptive Cards** for approvals/briefs and compliance-archived **Bloomberg IB** alert bridges. |

### C3. Harness Engineering, Institutional Memory & Self-Improving Loops

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **One-Click Failure-to-Regression Eval Mining** | `cadre` (`eval.rs`, `ui.html`), `cadre-store` | Convert any human-rejected deliverable, failed citation, spot-check disagreement, or resolved desk incident into a permanent `cadre eval` regression case in one click. |
| **Versioned Prompts & Tool Schemas with Canary A/B Rollouts** | `cadre-store`, `cadre-agent` | Store role prompts and tool descriptions as versioned rows; route a configurable canary percentage (e.g., 10%) to `vN+1` and auto-diff cost, accepted rate, Brier score, and failure taxonomy via `cadre live compare`. |
| **Time-Travel Deterministic Session Debugger** | `cadre`, `cadre-agent` | Fork any historical `agent_steps` trace at step `k` in a local sandbox with a modified prompt, model, or tool — replaying steps `0..k` from Postgres at zero cost and re-executing only from `k` onward. |
| **Curated Institutional Memory with Decay & Citations** | `cadre-store`, `cadre-gateway` | Attach owners, expiry/review dates, and verified citation links to project memory entries so stale desk conventions are refreshed or pruned automatically. |
| **Cross-Swarm Channels & 10,000-Agent Production Load Tests** | `cadre-store`, `cadre` (`loadtest.rs`) | Enable controlled cross-project/cross-swarm channels (respecting clearance and RLS pods) and benchmark 10,000-agent concurrent throughput on production-sized Postgres topologies. |

### C4. Enterprise Hardening, Scale & CISO Readiness

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Native SAML 2.0 + SCIM 2.0 Instant Offboarding** | `cadre` (`sso.rs`, `server.rs`) | Native SAML 2.0 assertion support (removing the OIDC bridge requirement) plus SCIM 2.0 provisioning so disabling a user in Okta/Entra immediately revokes their operator account, active JWTs, refresh cookies, and wall crossings within seconds. |
| **Customer-Managed Encryption Keys (CMEK / KMS / Vault) & Secret Redaction** | `cadre-store`, `cadre-gateway` | Envelope encryption for sensitive `sources`, `memory`, `artifacts`, and `events` payloads backed by AWS KMS, GCP KMS, or HashiCorp Vault with zero-downtime key rotation and automatic secret redaction in recorded steps/logs. |
| **OpenTelemetry Distributed Tracing & SIEM Forwarders** | `cadre`, `cadre-agent` | Native OTel span export across model calls, tool executions, sandbox runs, and DB transactions, plus structured CEF/JSON SIEM forwarders to **Splunk, Datadog, Microsoft Sentinel, and Google SecOps** for all security events. |
| **High-Availability Scale Architecture** | `cadre-store`, `deploy/` | Verified **PgBouncer** transaction-pooling compatibility, read-replica routing for heavy UI/search/analytics queries, time-based table partitioning for `events` and `agent_steps`, and active-passive multi-region DR runbooks. |
| **Air-Gapped Deployment Bundle (Helm + Terraform + SBOM)** | `deploy/` | Production **Helm chart** and **Terraform modules** (AWS/GCP/on-prem), SLSA-signed container images with **CycloneDX SBOM**, single-tarball offline air-gapped installer, and SOC 2 / SEC Rule 204-2 / MiFID II control-mapping matrix. |

---

## Prioritized Execution Order

| Tier | Focus | Highest-Leverage Deliverables |
| --- | --- | --- |
| **Tier 0 — Credibility Cliff** | Real-model proof | Live Anthropic 10-K/10-Q benchmark + real-world `evidence.rs`/`pdf.rs` tuning · TOC/section navigation · Live verification of Bedrock, Vertex, Okta/Entra, S3 Object Lock, RFC 3161 CMS verify, and real gVisor |
| **Tier 1 — Daily Habit Wedge** | Zero-friction adoption | SSE streaming & drag-and-drop Control Room UX · `cadre-py` Jupyter/Marimo SDK · OpenAI-compatible local `vLLM`/`SGLang` provider + `CADRE_AIRGAP=1` |
| **Tier 2A — Fundamental Moat** | Citadel / Point72 / SA | Template-preserving `.xlsx` patcher + LibreOffice parity + Excel add-in · Vision/OCR bounding-box Citation Reader · 4:05 PM Earnings War Room + `actual`/`house`/`consensus` series + Email PDF drop · Supply-chain shock propagation + pod drawdown stops + forensic screen |
| **Tier 2B — Quant Moat** | Jane Street / HRT / Optiver | OS-isolated Holdout Data Vault + Global Trial Registry (DSR/PBO/FDR) + Static Lookahead Linter · SLURM/Ray/K8s `SandboxProvider` + Parquet/ClickHouse/kdb+ mounts · Tail-latency & PCAP/ITCH replay PR gates + Mercurial/Phabricator · Exchange protocol spec & monthly fee-schedule diff engine |
| **Tier 3 — Enterprise Procurement** | Firm-wide CISO sign-off | Native SAML 2.0 + SCIM 2.0 instant offboarding · CMEK/Vault encryption + OTel/SIEM forwarders · Time-travel session debugger + failure-to-eval mining + canary prompt rollouts · Helm/Terraform/SBOM air-gapped bundle |
