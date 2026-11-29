# Cadre Engineering Roadmap

[← Docs Index](README.md) · [Architecture](architecture.md) · [Platform Guide & Reference](platform-guide.md)

This document tracks **remaining unimplemented & live-cloud-verification work** — capabilities already built and verified locally (174 Rust + 2 Python SDK/MCP tests against real Postgres, including Migration `0011`, Multi-Asset Core Engines, 11 Vertical Packs, Quant Guardrails, TOC Navigation, OpenAI-Compatible Air-Gap Provider, `cadre-py` SDK, SSE & Mid-Flight Steering, In-Process RFC 3161 Verification, Helm/Terraform templates, and the Agent-Native `#use-cases` website) are documented in the **[Platform Guide & Reference](platform-guide.md)**, **[Multi-Asset Use Cases](use-cases.md)**, **[Research, Coverage & Decisions](research-and-decisions.md)**, and **[Architecture](architecture.md)**.

The roadmap is organized around nine workstreams spanning the entire investment industry:
- **Live Verification & Core Hardening** — closing the gap between mock-verified correctness and real production runs across live models, messy filings, and real external services.
- **Track A — Fundamental, Multi-Manager & Thematic Equities** *(Citadel Equities, Point72, Situational Awareness, Millennium, Coatue)*
- **Track B — Quant Trading, Market Making & Systematic Desks** *(Jane Street, HRT, Optiver, Citadel Securities, Jump, Two Sigma)*
- **Track C — Multi-Asset Core Engine & Vertical Pack Architecture** — generalizing instruments, bitemporal tensors, redline profiles, claim verifiers, risk/margin traits, and tiered execution autonomy so every asset class runs as a pluggable pack on one Rust + Postgres core.
- **Track D — Prediction Markets, Event Contracts & Forecasting Desks** *(Polymarket, Kalshi, CME/ForecastEx traders, market makers, and platform operators)*
- **Track E — Commodities, Energy, Power & Physical Trading Desks** *(Vitol, Trafigura, Gunvor, Cargill, Mercuria, commodity hedge funds, power/gas/metals/ags/freight desks)*
- **Track F — Fixed Income, Credit, Distressed & Macro / FX Desks** *(distressed/LME credit, leveraged finance, sovereign/rates, central-bank & global macro)*
- **Track G — Volatility, Derivatives & Structured Products** *(options/vol funds, dispersion, exotics, convertibles, structured-note desks)*
- **Track H — Private Markets, Real Assets & Alternative Investment Classes** *(PE/VC/Growth, Real Estate & Infrastructure, Crypto & DeFi, Biotech/Royalties, Litigation Finance, Insurance/ILS/Cat Bonds)*
- **Track I — Website Use-Cases Showcase & Go-To-Market Positioning (`site/`)** — adding a SaaS-grade "Use Cases by Asset Class" interactive showcase, pack configurator, and multi-asset positioning to the Cadre website and docs.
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

## Track A — Fundamental, Multi-Manager & Thematic Equities
*Built for equity analysts, sector PMs, thematic researchers, forensic analysts, and central risk teams at multi-manager and fundamental L/S funds.*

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

## Track C — Multi-Asset Core Engine & Vertical Pack Architecture
*The minimal, clean platform refactor that lets Cadre serve every asset class from a single Rust binary and Postgres schema — zero forks, zero equity hardcoding.*

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Generalized Multi-Asset Instrument & Payoff Schema** | `cadre-store` (`migrations/`), `cadre-core` | Extend `positions` and `entities` with `asset_class`, `instrument_type` (`delta_one`, `binary_event`, `future_curve`, `swap`, `bond_loan`, `option_exotic`, `physical_cargo`, `private_tranche`, `perp_crypto`, `cat_bond`), `venue`, `expiry_at`, `settlement_type` (`cash`/`physical`/`oracle`), and typed `terms JSONB` (payoff rules, coupon/maturity, delivery hub/grade, barrier specs, LP commitment). |
| **Multi-Dimensional Bitemporal Tensor Metrics (`dims JSONB`)** | `cadre-store` (`migrations/`, `research.rs`), `cadre-core` | Extend `metric_points` with indexed `dims JSONB` (`tenor`, `hub`, `grade`, `strike`, `expiry`, `venue`, `outcome`, `rating`, `vintage`, `series_kind`) so forward curves, yield curves, vol surfaces, orderbook depths, and cross-venue odds are first-class point-in-time bitemporal series with zero look-ahead. |
| **Pluggable `RiskModel`, `MarginModel` & `ComplianceRule` Trait Registries** | `cadre-core` (`risk.rs`, `margin.rs`, `factor.rs`), `cadre-gateway` | Refactor risk, margin, sizing, and pre-trade compliance into composable Rust traits (`EquityRisk`, `BinaryKellyRisk`, `CommodityCurveRisk`, `RatesCreditRisk`, `VolSurfaceRisk`, `PrivatePacingRisk`, `CryptoCounterpartyRisk`) so a single multi-asset book combines equities, futures, credit, options, and event contracts in one unified stress & liquidity report. |
| **Profile-Driven Document & Clause Redlining Engine** | `cadre-core` (`redline.rs`) | Generalize section/clause alignment from SEC 10-Q/10-K into declarative redline profiles: `sec_filing`, `prediction_rule`, `credit_indenture`, `isda_annex`, `ferc_tariff`, `central_bank_statement`, `lease_agreement`, `dao_governance`, `smart_contract`, `clinical_protocol`, and `court_brief` — each with domain materiality rubrics and signal kinds. |
| **Expanded Mechanical Claim Verifier Suite** | `cadre-core` (`evidence.rs`, `formula.rs`), `cadre-gateway` | Add sibling deterministic verifiers alongside quote-plus-number verification: **Clause/Rule-Span Claims** (exact text span + typed boolean/date/condition, no scalar required), **Cryptographic Feed/API/On-Chain Claims** (signed snapshot/block/tx hash + JSONPath extraction), **Table/Time-Series Invariants** (balance-sheet / S&D flow-conservation / probability-simplex checks), and **Geospatial/Grid/AIS Claims** (coordinate/timestamp/dataset-hash provenance). |
| **First-Class Vertical Packs (`packs/<domain>/` & `cadre pack`)** | `cadre`, `cadre-core`, `packs/` | Introduce declarative **Cadre Packs** bundling `roles.json`, `mcp.json`, `triggers.json`, `scenarios.json`, `matrix-templates.json`, `redline-profile.json`, `workbook-templates/`, and `policy.rego` — installable and composable via `cadre pack list|enable|inspect|seed` and the Control Room UI. |
| **Policy-Bounded Tiered Execution Autonomy** | `cadre-gateway` (`policy.rs`), `cadre-agent` | Preserve fail-closed human approval as the default while adding **OPA/Cedar pre-authorized execution envelopes** for latency-sensitive strategies (e.g., breaking-news event contracts, spread/basis hedges, quote pauses): strictly bounded by max notional, minimum edge, spread/ambiguity thresholds, rate limits, and an instant kill switch, with every execution sealed to WORM audit. |
| **Unified Multi-Venue Execution & Drop-Copy Outbox Adapters** | `cadre-agent` (`delivery.rs`), `examples/mcp/` | Extend outbox staging beyond FIX 4.4 to support pluggable execution & drop-copy adapters for **Polymarket CLOB**, **Kalshi REST/WS**, **CME iLink3 / ICE**, **Tradeweb / MarketAxess**, **IBKR / Bloomberg EMSX**, **Deribit / Coinbase / Hyperliquid**, and **Gnosis Safe / Fireblocks** multisig staging. |

---

## Track D — Prediction Markets, Event Contracts & Forecasting Desks
*Built for prediction-market traders, quantitative event-contract funds, event market makers, superforecasting teams, and prediction-market platform operators (Polymarket, Kalshi, CME/ForecastEx, Metaculus).*

### D1. Resolution-Rule Forensics, Oracle Risk & Dispute Defense

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Resolution-Rule Forensic Parser (`rule_lawyer` Role)** | `cadre-core` (`role.rs`, `evidence.rs`), `packs/prediction-markets/` | Ingest every market's full rulebook and settlement terms as a `source`; extract exact **resolution authority**, **official URL/data series**, **cutoff timezone**, **preliminary vs. revised data rules**, **void/cancel conditions**, and **edge-case loopholes** into structured clause-verified claims. |
| **Rule-Ambiguity & Trap-Risk Scorer** | `cadre-core` (`redline.rs`), `cadre-agent` | Mechanically score every market (`0–100` ambiguity risk) by flagging undefined terms (*"officially announced"*, *"widely reported"*, *"majority"*), missing fallback sources, timezone mismatches, and historical dispute patterns — blocking or haircutting sizing on trap contracts before capital is deployed. |
| **Continuous Rule-Clarification & Market-Description Redliner** | `cadre-core` (`redline.rs`), `cadre-agent` (`pollers.rs`) | Snapshot market rule text continuously and fire priority `rule_redline` signals whenever a platform posts a clarification, addendum, or settlement-source change — auto-triggering thesis re-evaluation. |
| **Oracle, UMA DVM & Settlement-Precedent Corpus** | `cadre-store`, `cadre-gateway` | Maintain an indexed precedent database of past **UMA Optimistic Oracle** disputes/votes, **Kalshi** rule interpretations, and void/50-50 settlement rulings; auto-surface relevant precedents during `red_team` and `rule_lawyer` review. |
| **Official Resolution-Source Binder** | `cadre-store`, `cadre-agent` | Bind every tracked contract to its authoritative primary data source (exact BLS release table, AP election feed, SCOTUS order list, NOAA buoy/NWS station, Federal Register citation) so agents never confuse secondary news chatter with actual settlement truth. |
| **Automated Resolution Evidence Dossier & Dispute Generator** | `cadre-gateway` (`memo.rs`), `cadre-agent` | When a contract resolves or enters dispute, automatically compile a timestamped, SHA-256-archived evidence dossier with clickable primary-source spans ready for UMA proposer/disputer arguments or exchange settlement appeals. |

### D2. Superforecasting Ensembles, Market-Relative Calibration & Edge Discovery

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Structured Multi-Perspective Superforecasting Ensemble** | `cadre-core` (`ensemble.rs`, `role.rs`), `packs/prediction-markets/` | Specialized Best-of-N forecasting pipeline combining five orthogonal roles: **`base_rate`** (reference-class statistics), **`inside_view`** (primary-source causal evidence), **`microstructure`** (orderbook/flow/cross-venue implied probs), **`news_velocity`** (real-time delta tracker), and **`red_team`** (mandatory opposite-side steelman) — synthesized by a calibrated **`judge`** with configurable Bayesian extremizing/shrinkage. |
| **Market-Relative Skill, CLV & Excess-Brier Ledger** | `cadre-store` (`migrations/`), `cadre-core` (`forecast.rs`) | Extend `forecasts` to log `market_mid_at_forecast`, `effective_entry_price` (net of spread/fees), `closing_line_prob` (CLV), and realized net P&L; report **Brier Skill Score vs. Market**, **Log-Score Edge**, **CLV beat rate**, and **reliability curves** sliced by role, model, prompt version, time-to-expiry, and market category. |
| **Domain-Segmented Calibration Router** | `cadre-store`, `cadre-agent` | Automatically weight ensemble members and route tasks to the exact model/prompt combination that empirically beats the market in each category (US politics, macro prints, geopolitics, courts, AI/tech milestones, weather, sports, crypto). |
| **Reference-Class & Historical Base-Rate Engine** | `cadre-store`, `cadre-gateway` | Curated, bitemporal base-rate library + automated historical-analog retrieval (e.g., historical polling error by days-out, FOMC surprise distributions, bill-passage rates by committee stage, hurricane intensification rates, AI lab release-delay distributions). |
| **Live Market-Wide Edge & Mispricing Scanner** | `cadre-agent` (`pollers.rs`), `cadre` | Continuously fan out lightweight triage workers across thousands of open Polymarket/Kalshi/ForecastEx contracts, ranking opportunities by `net_expected_edge`, `model_uncertainty_width`, `liquidity_capacity`, `ambiguity_score`, and `annualized_irr`. |
| **Belief-Trajectory & Bayesian Update Audit Trail** | `cadre-store`, `cadre` (`ui.html`) | Visualize every probability revision over a contract's lifetime (`34% → 49% → 62%`), linking each jump to the exact verified claim or signal that caused it and flagging anchoring, base-rate neglect, or overreaction to noisy headlines. |
| **Synthetic Historical Replay & Market-Backtest Harness** | `cadre-agent` (`backtest.rs`) | Replay closed prediction markets day-by-day using strictly point-in-time historical orderbooks, news archives, and primary releases (with live tools fenced off) to score agent ensembles out-of-sample on Brier, CLV, and simulated Kelly P&L before risking live capital. |

### D3. Low-Latency Primary-Source Feeders & Breaking-News Pipelines

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Government, Legal & Macro Resolution Pollers** | `examples/mcp/`, `cadre-agent` (`pollers.rs`) | Dedicated MCP feeders and pollers for **PACER / CourtListener / SCOTUS orders**, **Federal Register**, **Congress.gov bills & roll-call votes**, **FEC filings**, **BLS / BEA / Census / Treasury / Fed**, **SEC / FTC / DOJ dockets**, and **state/county election-board feeds**. |
| **Real-World Physical & Tech Telemetry Probes** | `examples/mcp/`, `cadre-agent` | Feeders for **ADS-B / FlightRadar** (diplomatic/executive flight patterns), **FAA / TSA daily throughput**, **NOAA / NHC / NWS station observations**, **GitHub releases/PRs**, **arXiv / Hugging Face / LMSYS Chatbot Arena**, **box-office / Billboard / Nielsen**, and **public status-page / DNS / TLS-cert transparency logs**. |
| **Quarantined Breaking-News & Social-Wire Triage** | `cadre-gateway` (`policy.rs`), `cadre-agent` | Ingest AP, Reuters, Bloomberg, X/Twitter, Telegram, and Polymarket comments strictly through **quarantined readers** (neutralizing prompt-injection traps and fake breaking-news hoaxes), enforcing a configurable multi-source corroboration threshold before triggering belief updates. |
| **Fast-Path Sub-Second Event-to-Reprice Pipeline** | `cadre-agent` (`orchestrator.rs`) | Bypass multi-step manager decomposition for pre-registered high-velocity event templates (CPI print, FOMC decision, court ruling, election call): deterministic parser extracts the verified print, recomputes dependent contract probabilities in milliseconds, and emits proposals or bounded-envelope orders immediately. |

### D4. Combinatorial Arbitrage, Cross-Venue Basis & Market Microstructure

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Logical-Consistency & Combinatorial Arbitrage Solver** | `cadre-core`, `cadre-store`, `cadre-gateway` | Model logical contract relationships in `entity_edges` (`implies`, `mutually_exclusive`, `exhaustive_partition`, `conditional_on`, `equivalent_across_venues`) and run a deterministic Rust/Python LP/MIP solver in the sandbox to detect arbitrage violations ($\sum p_i \neq 1$, $P(A \land B) > P(A)$, Bayes-rule incoherence, calendar monotonicity breaches). |
| **Cross-Venue & Traditional-Derivatives Bridge** | `examples/mcp/`, `cadre-core` | Continuously map and compare implied probabilities across **Polymarket, Kalshi, ForecastEx, CME FedWatch, CPI/inflation swaps, equity/index options (Breeden-Litzenberger risk-neutral densities), FX forwards, and sharp sportsbooks**, explicitly highlighting **resolution-basis mismatches** so traders don't step into fake arbs. |
| **L2 Orderbook Depth, Slippage & Effective-Edge Engine** | `cadre-core` (`risk.rs`), `examples/mcp/` | Ingest real-time L2 orderbooks across venues to compute exact VWAP entry/exit prices, taker fees, maker rebates, and maximum profitable size before edge decays to zero. |
| **On-Chain Whale, Sharp-Wallet & Flow Attribution** | `cadre-store`, `examples/mcp/` | Track Polymarket Polygon CTF/CLOB wallet clusters in `entities`, score wallets by historical Brier/PnL/CLV to separate sharp specialists from retail flow, detect coordinated whale sweeps, and surface unusual pre-announcement flow anomalies. |
| **Event Market-Making & Toxic-Flow Quote Co-Pilot** | `cadre-agent`, `cadre-core` | Output fair-value probability + uncertainty half-width + inventory-skewed bid/ask bands for market-making bots, paired with an automated **news-pause kill switch** when breaking primary-source signals arrive faster than quotes can reprice. |

### D5. Binary Portfolio Risk, Sizing & Platform Operator Tooling

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Correlated Multi-Bet Fractional Kelly Optimizer** | `cadre-core` (`risk.rs`), `cadre` | Solve joint fractional Kelly allocations across an entire portfolio of correlated binary/multi-outcome contracts (via convex optimization over a simulated outcome matrix), incorporating **estimation-uncertainty shrinkage** (from p10/p90 probability intervals) and hard drawdown constraints. |
| **Correlated Binary Regime & Cluster Stress Engine** | `cadre-core` (`risk.rs`) | Simulate joint world-state scenarios (*"US recession"*, *"Party sweep"*, *"Middle East escalation"*, *"AI frontier delay"*) where 10–50 seemingly separate event contracts resolve together, surfacing true worst-case portfolio loss and margin/capital depletion. |
| **Capital-Lockup, Opportunity-Cost & Expiry-Ladder Optimizer** | `cadre-core` (`risk.rs`), `cadre` (`ui.html`) | Model time-to-resolution lockup, T-bill opportunity cost, annualized IRR, and early-exit orderbook liquidation haircut so capital isn't stranded in low-IRR long-dated contracts ahead of high-edge near-term catalysts. |
| **Venue, Stablecoin & Smart-Contract Counterparty Risk Caps** | `cadre-core` (`risk.rs`, `margin.rs`) | Enforce per-venue notional caps, USDC/custodian/Polygon-bridge haircuts, withdrawal-halt contingency limits, and unresolved-dispute capital-freeze buffers. |
| **Prediction-Market Platform & Exchange Operator Suite** | `packs/prediction-ops/`, `cadre-agent` | Dedicated pack for prediction-market operators: **automated market-creation drafting & ambiguity linter**, duplicate/contradictory listing detector, **wash-trading / spoofing / insider-leak surveillance** over order/wallet graphs, and automated citation-backed settlement-ops packets. |

---

## Track E — Commodities, Energy, Power & Physical Trading Desks
*Built for physical trading houses (Vitol, Trafigura, Gunvor, Cargill, Mercuria), commodity hedge funds, energy/power/gas utilities, metals/mining desks, ag merchants, and freight/carbon traders.*

### E1. Physical Supply–Demand ("S&D") Graph & Balance-Sheet Engine

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Flow-Conservation Physical Infrastructure Graph** | `cadre-store` (`migrations/`, `research.rs`), `cadre-core` | Model the full physical supply chain in `entity_edges`: `well / mine / farm → pipeline / rail / barge / vessel / port → refinery / smelter / crusher / LNG train / power plant → storage terminal / tank farm → demand hub`, with typed attributes for nameplate capacity, operating rate, outage status, pipeline/canal bottlenecks, and freight/tariff costs. |
| **Living Formula-Verified S&D Balance Sheets** | `cadre-gateway` (`office.rs`), `packs/commodities/` | Pre-built and patchable `.xlsx` S&D workbooks (Global Crude & Refined Products, US/EU/Asia NatGas & LNG, Copper/Aluminum/Lithium/Nickel/Gold, Corn/Soybeans/Wheat/Coffee/Sugar/Cocoa) where every supply, demand, import/export, and ending-stocks cell binds to a verified `claim_id` with mechanical mass/energy balance checks. |
| **Global Facility Outage, Turnaround & Strike Tracker** | `cadre-store`, `cadre-agent` | Continuously track planned and unplanned outages (refinery CDU/FCC/coker turnarounds, LNG liquefaction train trips, mine strikes/floods/permits/ore-grade declines, nuclear/coal/gas power-plant forced outages, port/rail blockages) and automatically recalculate regional balance deltas. |
| **Asset-Level Marginal Cost-Curve & Dispatch-Stack Engine** | `cadre-core`, `cadre-gateway` | Maintain bitemporal C1/AISC mining cost curves, shale-basin wellhead breakeven curves, and regional power merit-order dispatch stacks (nuclear → hydro/wind/solar → CCGT → coal → peaker) to compute incentive prices and clearing-price sensitivities. |
| **Multi-Hop Physical Chokepoint Shock Propagator** | `cadre-store`, `cadre-agent` | When a pipeline, refinery, mine, or maritime chokepoint goes offline, walk `entity_edges` to quantify barrel/MMBtu/tonne shortfalls at every downstream hub and immediately fan out basis, spread, and equity read-through tasks. |

### E2. Commodity Pollers, Geospatial Telemetry & Weather Ensembles

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **<30-Second Official Inventory & Gov Release Flash Pollers** | `cadre-agent` (`pollers.rs`), `examples/mcp/` | Fast-cadence pollers and structured parsers for **EIA Weekly Petroleum & Natural Gas Storage**, **USDA WASDE / Crop Progress / Grain Stocks / Export Sales**, **IEA & OPEC MOMR**, **JODI**, **LME / COMEX / SHFE / DCE warehouse stocks & cancelled warrants**, **GIE AGSI+ / ALSI EU gas & LNG storage**, and **CFTC / ICE COT positioning** — emitting instant Actual vs. Consensus vs. 5-Year Seasonal Range flashes. |
| **Maritime AIS, Cargo-Flow & Floating-Storage Tracker** | `examples/mcp/`, `cadre-store` | MCP connectors for vessel tracking (Kpler/Vortexa/MarineTraffic/Spire): track tanker/bulker/LNG carrier origin→destination flows, draft changes, ship-to-ship (STS) transfers, floating-storage build/draws, port congestion days, canal wait times (Panama/Suez), and dark-fleet / AIS-spoofing alerts. |
| **Weather Ensemble & Agronomic Forecasting Feeders** | `examples/mcp/`, `cadre-core` | Ingest **ECMWF, GFS, GEFS, and CFS** runs (00z/06z/12z/18z) to compute population-weighted HDD/CDD run-over-run deltas for gas/power, wind/solar generation anomalies, hydro reservoir levels, ENSO/El Niño indices, drought/soil-moisture stress, and satellite NDVI crop-health curves. |
| **Power Grid, ISO/RTO & Pipeline EBB Telemetry** | `examples/mcp/`, `cadre-agent` | Connectors for **ERCOT, PJM, MISO, CAISO, NYISO, ISO-NE, SPP, and ENTSO-E** (day-ahead/real-time LMPs, transmission constraints, FTR/CRR auctions, load forecasts, generator outage logs, interconnection queues) plus US interstate natural-gas **pipeline EBBs** (daily nominations, operational flow orders, storage injections/withdrawals). |
| **Satellite, Customs & Physical Alt-Data Connectors** | `examples/mcp/` | Point-in-time adapters for SAR/optical floating-roof tank-level telemetry (Cushing, ARA, Fujairah, China), mine/smelter thermal & flaring signatures, customs/bill-of-lading manifests (China/India/Brazil/US exports), and railcar/barge throughput feeds. |

### E3. Forward Curves, Basis, Processing Margins & Physical Logistics

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Forward-Curve, Timespread & Storage-Carry Engine** | `cadre-core`, `cadre-store` | Store full M1..M36+ bitemporal forward curves (`dims: {tenor}`), compute calendar spreads, contango/backwardation steepness, roll yield, seasonal strips (winter/summer gas, Q1–Q4 power), and **cash-and-carry storage arbitrage** net of tank/warehouse rent, insurance, and financing rates. |
| **Location, Grade & Quality Basis Analytics** | `cadre-core`, `cadre-store` | Track and model location/grade spreads (WTI Midland–Cushing, Brent–Dubai EFS, Henry Hub–Waha–Algonquin–TTF–JKM, LME–SHFE import arb, FOB/CIF netbacks) with explicit quality-adjustment formulas (API gravity, sulfur, TAN, moisture, protein, ash/calorific value). |
| **Transformation & Processing Margin Models** | `cadre-core` (`formula.rs`), `packs/commodities/` | First-class verified spread models for **3-2-1 & complex refinery crack spreads**, **soybean/canola crush**, **ethanol grind**, **spark / clean-spark / dark / clean-dark power spreads** (incorporating EUA/UK ETS carbon), **aluminum smelting power margins**, **copper/zinc smelter TC/RCs**, and **LNG liquefaction/regas netbacks**. |
| **Freight, Chartering & Voyage-Economics Engine** | `cadre-core`, `cadre-gateway` | Model Baltic Dry/Dirty/Clean tanker routes, LNG spot charter rates, bunker fuel costs, canal tolls, laycan windows, and demurrage exposure inside formula-verified arbitrage workbooks (*is USGC → Rotterdam or USGC → East Asia the clearing arb today?*). |

### E4. Physical–Paper Reconciliation, Margin, Risk & Trade Compliance

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Physical CTRM vs. Paper Hedge Reconciliation** | `cadre-agent` (`recon.rs`), `cadre-core` | Reconcile physical cargoes, tank inventories, fixed-price offtakes, and provisional pricing windows (from CTRM exports like Endur/Allegro/Eka/RightAngle) against futures/swaps/options books to surface unhedged flat-price, basis, timing, or quality mismatches. |
| **SPAN / Exchange Margin & Variation-Margin Squeeze Simulator** | `cadre-core` (`margin.rs`, `risk.rs`) | Model **CME SPAN / ICE IRM / LME** initial margin plus intraday **variation-margin liquidity squeezes** (critical for physical merchants short futures against physical inventory during price spikes), paired with revolving credit-facility headroom monitors. |
| **Physical Chokepoint, Weather & Curve-Twist Stress Suite** | `cadre-core` (`risk.rs`), `packs/commodities/` | Named scenario library: Strait of Hormuz / Red Sea / Panama closure, Texas/EU deep freeze, Gulf Coast Cat-4 hurricane shut-in, mega-refinery/smelter outage, LME/COMEX short-squeeze backwardation blowout, OPEC surprise cut/hike, and export-ban shocks. |
| **Expiry, First-Notice-Day (FND) & Physical-Delivery Guardrails** | `cadre-agent`, `cadre-core` | Automated countdown alerts and pre-trade blocks around **First Notice Day (FND)**, Last Trading Day (LTD), option expiry into futures, physical delivery-window nominations, and roll-period liquidity cliffs. |
| **Commodity Regulatory, Position-Limit & Sanctions Compliance** | `cadre-gateway` (`policy.rs`), `cadre-core` (`screen.rs`) | Enforce **CFTC / ICE / CME / LME speculative position limits** and accountability levels across aggregated accounts, generate **bona fide hedge exemption** documentation, monitor **REMIT / FERC anti-manipulation** patterns, and run entity-expanded **OFAC / EU / UK sanctions screening** on vessels, shipowners, charterers, insurers, ports, and beneficial owners. |

### E5. Commodity Contracts, Tariffs & Trade-Policy Intelligence

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Offtake, PPA, LNG SPA & Charterparty Research Matrix** | `cadre-core` (`redline.rs`), `cadre-gateway` | Fan out Research Matrix + clause redlining across physical supply agreements, renewable/nuclear PPAs, LNG SPAs, charterparties, and ISDA commodity annexes to extract pricing indices, take-or-pay floors, volume tolerances, destination restrictions, credit-support/LC triggers, and force-majeure clauses. |
| **Tariff, Carbon-Border & Trade-Policy Poller** | `cadre-agent` (`pollers.rs`), `cadre-store` | Watch **FERC pipeline/transmission tariffs**, customs/import-duty changes, export quotas/bans, **EU CBAM / ETS**, **US RINs / LCFS / 45Q / 45V** tax-credit rulings, and trade-ministry notices; propagate cost impacts straight into margin & arb models. |

---

## Track F — Fixed Income, Credit, Distressed & Macro / FX Desks
*Built for distressed/special-situations funds, leveraged-credit & CLO desks, investment-grade/high-yield teams, sovereign/rates traders, and global macro / FX funds.*

### F1. Credit, Leveraged Finance, Distressed & Special Situations

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Covenant, Credit-Agreement & Indenture Forensic Matrix** | `cadre-core` (`redline.rs`, `evidence.rs`), `packs/credit/` | Ingest 300-page credit agreements, bond indentures, and offering memoranda; fan out a structured Research Matrix extracting debt-incurrence baskets, restricted-payments capacity, investment/asset-sale baskets, EBITDA add-back caps, financial maintenance covenants, change-of-control puts, and **Liability Management Exercise (LME) loopholes** (J.Crew IP transfers, Serta/Boardriders uptiers, Chewy guarantor releases, Pluralsight drop-downs, double-dip/pari-plus capacity). |
| **Amendment, Consent-Solicitation & Restructuring Redliner** | `cadre-core` (`redline.rs`) | Clause-level semantic redlines across draft credit-agreement amendments, Restructuring Support Agreements (RSAs), DIP financing orders, exchange-offer memos, and Chapter 11 Plans of Reorganization — flagging sacred-right modifications and priming risk. |
| **Legal-Entity Box, Guarantor & Recovery-Waterfall Engine** | `cadre-store`, `cadre-gateway` (`office.rs`) | Map OpCo / HoldCo / Restricted Sub / Unrestricted Sub / Foreign Sub / Guarantor / Collateral liens in `entity_edges` and generate formula-verified `.xlsx` **recovery waterfalls** across enterprise-value bands, fulcrum-security breakpoints, and liquidation vs. reorganization scenarios. |
| **Bankruptcy, Litigation & Credit-Event Pollers** | `cadre-agent` (`pollers.rs`), `examples/mcp/` | Watch **PACER / Chapter 11 dockets** (first-day motions, 363 sales, examiner reports, cramdown objections), **Moody's / S&P / Fitch** rating actions, **ISDA Determinations Committee** credit-event rulings, **TRACE / MarketAxess** bond prints, and **LCD / LevFin** loan pricing feeds. |
| **Credit Risk, Spread & Structured-Credit (CLO/ABS) Engine** | `cadre-core` (`risk.rs`, `margin.rs`) | Compute **DV01, CS01, CR01, DTS (Duration Times Spread), OAS, YTW/YTM, Jump-to-Default (JTD)**, recovery-rate sensitivity, **CDS–cash basis**, issuer refinancing-wall calendars, and **CLO/ABS OC/IC/WARF/WAS tranche stress tests**. |
| **Private-Side MNPI, NDA & Cleansing-Date Governance** | `cadre-store`, `cadre-gateway` (`policy.rs`) | Extend Cadre's wall-crossing system with **lender-portal / private-side ingestion barriers**, per-deal **NDA & cleansing-date countdowns**, automated 8-K cleansing verification, and strict public/private pod isolation so public-side equity/credit pods never touch restricted syndicate data. |

### F2. Rates, Sovereign Debt, Central Banks & Global Macro / FX

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Central-Bank & Fiscal Policy Statement Redliner** | `cadre-core` (`redline.rs`), `cadre-agent` (`pollers.rs`) | Instant word-by-word diff, policy-language shift tracking, and calibrated hawkish/dovish scoring of **FOMC, ECB, BoJ, BoE, RBA, SNB, PBoC** statements, minutes, press-conference transcripts, SEP dot plots, and **US Treasury QRA / debt-ceiling** releases. |
| **Real-Time Vintage Macro Nowcasting Engine** | `cadre-store`, `cadre-core` (`forecast.rs`) | Ingest **ALFRED / FRED, Eurostat, ONS, BoJ, NBS, IMF, OECD** with strict publication-vintage timestamps (zero revision look-ahead); maintain bottom-up component nowcasts for CPI/PCE, NFP, GDP, PMIs, and fiscal deficits continuously scored via `forecasts` calibration. |
| **Yield Curve, KRD, Carry & Cross-Currency Risk Engine** | `cadre-core` (`risk.rs`, `factor.rs`) | Full curve-tensor modeling (`dims: {curve, tenor}`): **Key-Rate Durations (KRDs)**, DV01, convexity, butterfly/steepener exposure, swap spreads, breakeven inflation/real-yield decomposition, **FX carry, forward points, CIP / cross-currency basis**, and sovereign debt-sustainability models. |
| **Sovereign Auction, Capital-Flow & Geopolitical Feeders** | `examples/mcp/`, `cadre-agent` | Pollers for **Treasury/Bund/JGB/Gilt/EM bond auctions** (bid-to-cover, tail, indirect/dealer takedown), **TIC / Balance-of-Payments / FX reserves**, sovereign budget legislation, tariff/trade announcements, and election/IMF-program milestones. |
| **Macro-Regime & Correlation-Break Stress Suite** | `cadre-core` (`risk.rs`), `packs/macro/` | Pre-built multi-asset macro scenarios: bull/bear steepener & flattener, stagflation shock, sovereign spread blowout (EU periphery / EM crisis), **FX peg break / carry-trade unwind (JPY/MXN)**, and stock-bond correlation-flip stress tests. |

---

## Track G — Volatility, Derivatives & Structured Products
*Built for volatility hedge funds, options market makers, dispersion/correlation desks, convertible-arb funds, and structured-products teams.*

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Bitemporal Vol-Surface & Term-Structure World Model** | `cadre-store`, `cadre-core` | Store full `strike × expiry` implied-vol surfaces (`dims: {strike, delta_bucket, expiry}`) alongside realized-vol cones, skew (25Δ RR), curvature (25Δ fly), term slope, and variance-risk-premium histories with point-in-time replay. |
| **Higher-Order Greeks & Pin / Dividend / Borrow Risk Engine** | `cadre-core` (`risk.rs`, `margin.rs`) | Upgrade options risk beyond first-order delta/gamma/vega to full **theta, rho, vanna, volga/vomma, charm, speed, zomma**, expiration **strike-pin risk**, discrete dividend-cut sensitivity, HTB borrow-rate convexity, and American early-exercise / assignment alerts. |
| **Event-Vol Decomposition & Dispersion Monitor** | `cadre-core`, `cadre-agent` | Strip clean implied single-event variance (earnings, FOMC, CPI, FDA PDUFA, elections) from surrounding term structure; track **index vs. single-stock implied correlation**, dispersion carry, and variance/vol-swap fair-value discrepancies. |
| **Structured-Product, Convertible & Exotic Term-Sheet Parser** | `cadre-gateway` (`pdf.rs`, `office.rs`), `cadre-core` | Parse **convertible bond indentures** (conversion ratio, soft-call, make-whole table, dividend-protection ratchet), **autocallables, barrier notes, cliquets, and ISDA exotic confirmations** into mechanically verified payoff formulas, knock-in/knock-out barrier-proximity alerts, and issuer credit/funding adjustments. |
| **Cross-Gamma, Spot-Vol Beta & Correlation-Smile Stress Suite** | `cadre-core` (`risk.rs`), `packs/volatility/` | Scenario engine supporting spot-vol beta / sticky-strike vs. sticky-delta regimes, vol-of-vol spikes, **correlation-to-1 dispersion squeezes**, skew flattening/steepening, and multi-asset cross-gamma shocks. |

---

## Track H — Private Markets, Real Assets & Alternative Investment Classes
*Extending Cadre's citation-verified diligence, workbook engine, and governance controls to illiquid, on-chain, and specialized alternative asset classes.*

### H1. Private Equity, Venture Capital & Growth Equity

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Virtual Data Room (VDR) Batch Ingestion & Diligence Matrix** | `cadre-agent` (`pollers.rs`), `cadre-gateway`, `packs/private-equity/` | Native connectors for **Datasite, Intralinks, Box, SharePoint, and Google Drive**; auto-classify and index 500+ VDR PDFs, CIMs, QoE reports, and spreadsheets into a citation-verified Research Matrix covering revenue quality, customer concentration, cohort retention (NDR/GRR), unit economics (CAC/LTV), pricing power, and legal/HR/IP red flags. |
| **LBO, Cap-Table & Liquidation-Preference Waterfall Verifier** | `cadre-gateway` (`office.rs`), `cadre-core` (`sheet.rs`) | Formula-verified `.xlsx` templates and mechanical checks for **LBO sources & uses, debt/cash-sweep schedules, management-incentive pools, cap tables, participating/non-participating liquidation preferences, anti-dilution ratchets, and pro-rata waterfalls** across exit multiples. |
| **Portfolio-Company Monthly KPI & Board-Pack Monitor** | `cadre-agent`, `cadre-store` | Automatically ingest monthly/quarterly portfolio-company board decks and ERP/billing exports (NetSuite/Stripe/Snowflake MCP) into `metric_points`, flag thesis kill-criterion drift or debt-covenant headroom compression months early, and prep board-meeting Q&A briefs. |
| **Fund Pacing, J-Curve & Citation-Backed LP Reporting** | `cadre-core` (`risk.rs`), `cadre-gateway` (`memo.rs`) | Replace daily VaR with **unfunded-commitment pacing, J-curve modeling, DPI / RVPI / TVPI / MOIC / PME / IRR attribution**, sector/vintage concentration limits, and one-click quarterly LP letter & DDQ export with clickable provenance. |
| **Private-Company Deal-Sourcing & Comps Graph** | `cadre-store`, `examples/mcp/` | Build a living private-market entity graph linking startups, founders, investors, customers, patents, headcount/hiring velocity, web/app traction, and precedent M&A/public comps for outbound thesis sourcing. |

### H2. Real Estate, Infrastructure & Project Finance

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Lease-Abstracting & Rent-Roll Reconciliation Matrix** | `cadre-gateway` (`pdf.rs`), `cadre-core`, `packs/real-estate/` | Fan out Research Matrix over hundreds of commercial, industrial, multifamily, or data-center leases extracting base rent, escalators, TI/LC allowances, renewal/termination options, co-tenancy clauses, CAM/NNN pass-throughs, and credit-security packages — mechanically reconciled against accounting rent-roll CSVs. |
| **Zoning, Title, Environmental & EPC/PPA Diligence Redliner** | `cadre-core` (`redline.rs`), `cadre-gateway` | Structured extraction and redlining of Phase I/II ESA environmental reports, appraisals, zoning/entitlement ordinances, engineering/geotechnical studies, **EPC / O&M / PPA / off-take contracts**, and utility interconnection agreements. |
| **Property & Infrastructure Cash-Flow, Debt & Refi-Wall Risk** | `cadre-core` (`risk.rs`, `sheet.rs`) | Formula-verified pro-forma NOI models with **WALT, occupancy, cap-rate expansion, DSCR, debt yield, LTV, floating-rate cap/swap expiry, and maturity/refi-wall stress scenarios** across property and fund levels. |
| **Geospatial & Submarket Supply-Pipeline Graph** | `cadre-store`, `examples/mcp/` | Connect properties → tenants → tenant parent credit ratings → lenders → submarket permits/new-supply pipelines/tax assessments/demographics inside `entity_edges` to flag tenant concentration and local oversupply risk. |

### H3. Crypto, Digital Assets & DeFi Desks

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **On-Chain, Protocol & Market-Structure MCP Pack** | `examples/mcp/`, `packs/crypto/` | Read-only MCP connectors for **EVM & Solana RPCs**, **Dune, Arkham, Nansen, DefiLlama, TokenUnlocks, Snapshot/Tally governance**, plus CEX/DEX orderbooks, perpetual funding rates, open interest, and liquidation heatmaps. |
| **Smart-Contract, Tokenomics & Governance-Proposal Redliner** | `cadre-core` (`redline.rs`), `cadre-agent` | Redline Solidity/Rust contract upgrades, proxy-admin timelocks, DAO governance proposals, fee-switch votes, and security-audit reports; automatically trigger `red_team` to search for reentrancy, oracle-manipulation, governance-takeover, and death-spiral mechanism flaws. |
| **Bitemporal Token-Supply, Unlock & Treasury Ledger** | `cadre-store`, `cadre-core` | Track cliff/linear vesting unlocks, inflation emissions, burn rates, staking lockups, and foundation/VC wallet transfers bitemporally so circulating-supply overhangs and sell-pressure calendars are mechanically modeled. |
| **Crypto-Native Basis, Liquidation & Counterparty Risk Engine** | `cadre-core` (`risk.rs`, `margin.rs`) | Compute **perp-spot basis & funding-rate carry**, cross-margin **liquidation-cascade distance**, CEX/custodian counterparty concentration, and named stress scenarios: **stablecoin depeg, bridge/oracle exploit, LST/LRT depeg, smart-contract TVL drain, and 24/7 weekend gap-liquidation**. |
| **Wallet-Cluster Sanctions, Compliance & 24/7 WORM Audit** | `cadre-core` (`screen.rs`), `cadre-gateway` (`policy.rs`) | Entity-expanded wallet/protocol screening via Chainalysis/TRM/OFAC lists, mixer/sanctioned-cluster taint propagation, MiCA/SEC/CFTC regulatory-status tracking, and continuous 24/7 WORM books-and-records sealing. |

### H4. Niche & Event-Specialized Alternatives (Biotech, Litigation Finance, Insurance/ILS)

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Biotech, Pharma & Healthcare Royalties Pack** | `packs/biotech/`, `examples/mcp/`, `cadre-core` | Pollers for **ClinicalTrials.gov**, **FDA PDUFA / AdComm briefing books / CRLs / FAERS**, **USPTO Orange Book / patent cliffs**, and medical-conference abstracts (ASCO/ASH/ESMO); mechanical extraction of primary/secondary endpoints, hazard ratios, p-values, and adverse-event tables; **Probability-of-Success (PoS) & royalty-tranche rNPV** formula workbooks. |
| **Litigation Finance & Legal-Claim Funds Pack** | `packs/litigation/`, `examples/mcp/`, `cadre-core` | Watch federal/state/patent/arbitration dockets (**PACER, PTAB, ITC, ICSID**); redline motions, summary-judgment briefs, and damages expert reports; track judge/venue/claim-type base rates in `forecasts`; model milestone-funding tranches, adverse-cost insurance, and duration-adjusted settlement-distribution Kelly sizing. |
| **Insurance-Linked Securities (ILS), Reinsurance & Cat Bonds Pack** | `packs/ils-cat/`, `examples/mcp/`, `cadre-core` | Parse cat-bond offering circulars and reinsurance treaties into verified **attachment/exhaustion points, trigger mechanics (indemnity vs. parametric vs. PCS/PERILS industry loss), and reset rules**; ingest live **NOAA/NHC/USGS/NIFC** hazard feeds; integrate **PML / exceedance-probability (EP) loss curves**, seasonal peak-peril aggregation, and trapped-collateral liquidity models. |

---

## Track I — Website Use-Cases Showcase & Go-To-Market Positioning (`site/`)
*Evolving Cadre's public website from an equities-only landing page into a SaaS-grade multi-asset showcase demonstrating how one Rust + Postgres core adapts cleanly to every trading and investment desk.*

| Feature | Target Files | Specification |
| --- | --- | --- |
| **SaaS-Style "Use Cases by Asset Class" Interactive Section (`#use-cases`)** | `site/index.html`, `site/styles.css`, `site/app.js` | Add a top-level **`Use Cases`** nav item and dedicated editorial section (`§ · Use Cases`) featuring interactive vertical selector tabs/cards covering all major desks: **Fundamental Equities & Multi-Manager**, **Quant & Market Making**, **Prediction Markets & Event Contracts**, **Commodities, Energy & Power**, **Credit, Distressed & Special Situations**, **Rates, Macro & FX**, **Volatility & Derivatives**, **Private Equity & Venture Capital**, **Real Estate & Infrastructure**, **Crypto & DeFi**, and **Biotech / Litigation / ILS**. |
| **Per-Vertical Live Tailoring Plate (Workflows, Pack Config & Risk Preview)** | `site/index.html`, `site/app.js`, `site/styles.css` | Selecting any asset class dynamically renders: (1) **Core Desk Wedge & Killer Workflows**, (2) **Swappable Pack Manifest** (specialized agent roles, MCP data connectors, redline profile, mechanical claim verifier), (3) **Native Risk, Margin & Compliance Guardrails** (e.g., *Fractional Kelly + UMA rule-ambiguity gate* for Prediction Markets; *SPAN margin + CFTC position limits + OFAC vessel screening* for Commodities; *LME covenant matrix + CS01/JTD + wall-crossing* for Credit), (4) an **Interactive Verification Gate Example** tailored to that asset class (switching right inside the archival ledger aesthetic), and (5) a copyable starter CLI snippet (`cadre pack enable <pack>`). |
| **Cross-Asset Architecture Comparison Matrix** | `site/index.html`, `site/styles.css` | Add a crisp visual comparison table showing **"One Rust + Postgres Core → Swappable Vertical Packs"** (mapping each asset class across Primary Sources, Document Redliner, Mechanical Verifier, Portfolio Risk/Sizing Engine, and Regulatory Guardrails) so visitors immediately grasp why Cadre scales across a multi-strategy firm without tool sprawl. |
| **Interactive "Configure Your Desk" Builder** | `site/index.html`, `site/app.js` | Lightweight client-side configurator where a PM, trader, or CTO selects their **asset class(es)**, **model residency** (Anthropic / Bedrock / Vertex / local vLLM air-gap), and **governance regime** (SEC 204-2 / CFTC / MiFID II / Private Side / Sovereign Self-Hosted) and receives a tailored architecture summary, required packs, and copyable `cadre` starter config. |
| **Dedicated Asset-Class Deep-Dive Pages & SEO/OG Repositioning** | `site/use-cases/*.html`, `site/index.html` | Optional per-vertical landing pages (e.g., `/use-cases/prediction-markets.html`, `/use-cases/commodities.html`, `/use-cases/credit.html`, `/use-cases/quant.html`, `/use-cases/private-equity.html`) plus updated hero copy, `meta`/`og` descriptions, and Control Room plate captions positioning Cadre as a **Multi-Asset Governed Research & Trading OS** while keeping live-built vs. roadmap-pack badges transparent and honest. |
| **Docs & Seed-Demo Alignment (`docs/use-cases.md` & Starter Showcases)** | `docs/use-cases.md`, `docs/SUMMARY.md`, `README.md`, `examples/` | Mirror the website Use Cases guide inside the mdBook docs and pair top verticals with zero-token runnable showcase scripts (`examples/prediction-showcase.sh`, `examples/commodities-showcase.sh`, `examples/credit-showcase.sh`) plus Control Room screenshots embedded on the site. |

---

## Cross-Cutting Platform Plane

### X1. Air-Gapped Model & Inference Plane

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **OpenAI-Compatible Private / Local `ModelProvider`** | `cadre-gateway` (`model/`) | First-class provider for self-hosted **vLLM, SGLang, TensorRT-LLM, NIM, or internal LiteLLM proxies** on private GPU clusters with tool-calling, reasoning token capture, and custom pricing tables. |
| **Zero-Egress Air-Gap Self-Test Mode (`CADRE_AIRGAP=1`)** | `cadre`, `cadre-gateway` | Startup self-test and runtime egress guard proving zero public DNS or non-allowlisted VPC endpoints are reachable. |
| **Dynamic Cost / Latency / Complexity Model Router** | `cadre-gateway`, `cadre-agent` | Route boilerplate extraction/triage to fast/local models, modeling/coding to mid-tier models, and final judgment/review to frontier models — tuned empirically from calibration and failure taxonomy telemetry. |
| **Grammar / Schema-Constrained Structured Decoding** | `cadre-gateway` (`model/`) | Enforce JSON Schema / regex grammars on extraction, matrix-cell, and redline outputs on supported backends to eliminate malformed tool calls. |
| **Prompt-Cache Prefix Optimizer & Telemetry** | `cadre-gateway`, `cadre` | Pin stable system prompts, entity context, and large document prefixes for maximum KV-cache reuse across Anthropic, Bedrock, Vertex, and vLLM, exposing per-role cache hit rates and effective $/task. |

### X2. Analyst, Trader, Quant & Developer Ergonomics

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Native Python SDK (`cadre-py`) & Jupyter / Marimo Widgets** | `sdk/python/` | `from cadre import Desk` — launch matrices, ensembles, backtests, or workbook patches from Python notebooks and return Pandas/Polars DataFrames with embedded `claim_id`s and clickable provenance widgets. |
| **TypeScript & Rust Client SDKs** | `sdk/ts/`, `crates/cadre-client` | Typed API clients for embedding Cadre workflows inside internal firm portals, OMS/CTRM UIs, and automation pipelines. |
| **Real-Time WebSocket / SSE Streaming Control Room UI** | `cadre` (`server.rs`, `ui.html`) | Replace polling with server-sent events / WebSockets so operators watch agent reasoning, tool calls, matrix cells, live odds/curves, and backtest telemetry stream live. |
| **Interactive Mid-Flight Steering ("Pause / Nudge / Inject")** | `cadre` (`api.rs`, `ui.html`), `cadre-agent` | Pause any running agent session, inject a mid-flight course correction or approve/modify a tool call live, and resume without losing checkpoints or context. |
| **Zero-CLI Drag-and-Drop Intake & Playbook Builder** | `cadre` (`ui.html`, `api_docs.rs`) | Drag PDFs/Excel/CSVs directly into the browser; create Matrices, Ensembles, Backtests, Pollers, and Vertical Packs from UI forms; ship reusable one-click Playbooks (*Earnings Flash*, *10-K Forensic Deep Dive*, *Prediction-Market Rule & Edge Audit*, *Commodity S&D Shock*, *Credit LME Covenant Screen*, *Alpha Holdout Validation*, *Exchange Spec Upgrade*). |
| **Microsoft Teams, Telegram & Bloomberg IB Adapters** | `cadre-agent` (`delivery.rs`) | Interactive **Microsoft Teams Adaptive Cards**, encrypted **Telegram** alert/approval bots (heavily used by prediction-market, crypto, and commodity desks), and compliance-archived **Bloomberg IB** alert bridges. |

### X3. Harness Engineering, Institutional Memory & Self-Improving Loops

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **One-Click Failure-to-Regression Eval Mining** | `cadre` (`eval.rs`, `ui.html`), `cadre-store` | Convert any human-rejected deliverable, failed citation, spot-check disagreement, bad forecast, or resolved desk incident into a permanent `cadre eval` regression case in one click. |
| **Versioned Prompts & Tool Schemas with Canary A/B Rollouts** | `cadre-store`, `cadre-agent` | Store role prompts and tool descriptions as versioned rows; route a configurable canary percentage (e.g., 10%) to `vN+1` and auto-diff cost, accepted rate, Brier/CLV score, and failure taxonomy via `cadre live compare`. |
| **Time-Travel Deterministic Session Debugger** | `cadre`, `cadre-agent` | Fork any historical `agent_steps` trace at step `k` in a local sandbox with a modified prompt, model, or tool — replaying steps `0..k` from Postgres at zero cost and re-executing only from `k` onward. |
| **Curated Institutional Memory with Decay & Citations** | `cadre-store`, `cadre-gateway` | Attach owners, expiry/review dates, and verified citation links to project memory entries so stale desk conventions are refreshed or pruned automatically. |
| **Cross-Swarm Channels & 10,000-Agent Production Load Tests** | `cadre-store`, `cadre` (`loadtest.rs`) | Enable controlled cross-project/cross-swarm channels (respecting clearance and RLS pods) and benchmark 10,000-agent concurrent throughput on production-sized Postgres topologies. |

### X4. Enterprise Hardening, Scale & CISO Readiness

| Feature | Target Crates | Specification |
| --- | --- | --- |
| **Native SAML 2.0 + SCIM 2.0 Instant Offboarding** | `cadre` (`sso.rs`, `server.rs`) | Native SAML 2.0 assertion support (removing the OIDC bridge requirement) plus SCIM 2.0 provisioning so disabling a user in Okta/Entra immediately revokes their operator account, active JWTs, refresh cookies, and wall crossings within seconds. |
| **Customer-Managed Encryption Keys (CMEK / KMS / Vault) & Secret Redaction** | `cadre-store`, `cadre-gateway` | Envelope encryption for sensitive `sources`, `memory`, `artifacts`, and `events` payloads backed by AWS KMS, GCP KMS, or HashiCorp Vault with zero-downtime key rotation and automatic secret redaction in recorded steps/logs. |
| **OpenTelemetry Distributed Tracing & SIEM Forwarders** | `cadre`, `cadre-agent` | Native OTel span export across model calls, tool executions, sandbox runs, and DB transactions, plus structured CEF/JSON SIEM forwarders to **Splunk, Datadog, Microsoft Sentinel, and Google SecOps** for all security events. |
| **High-Availability Scale Architecture** | `cadre-store`, `deploy/` | Verified **PgBouncer** transaction-pooling compatibility, read-replica routing for heavy UI/search/analytics queries, time-based table partitioning for `events` and `agent_steps`, and active-passive multi-region DR runbooks. |
| **Air-Gapped Deployment Bundle (Helm + Terraform + SBOM)** | `deploy/` | Production **Helm chart** and **Terraform modules** (AWS/GCP/on-prem), SLSA-signed container images with **CycloneDX SBOM**, single-tarball offline air-gapped installer, and SOC 2 / SEC Rule 204-2 / CFTC / MiFID II control-mapping matrix. |

---

## Prioritized Execution Order

| Tier | Focus | Highest-Leverage Deliverables |
| --- | --- | --- |
| **Tier 0 — Credibility Cliff** | Real-model proof | Live Anthropic 10-K/10-Q benchmark + real-world `evidence.rs`/`pdf.rs` tuning · TOC/section navigation · Live verification of Bedrock, Vertex, Okta/Entra, S3 Object Lock, RFC 3161 CMS verify, and real gVisor |
| **Tier 1 — Multi-Asset Core, UX & Website Launch** | Pluggable platform + GTM | Multi-asset `positions` + tensor `metric_points` (`dims JSONB`) + pluggable `RiskModel`/`MarginModel`/redline profiles + `cadre pack` · SSE streaming & drag-and-drop Control Room UX · `cadre-py` SDK · OpenAI-compatible local `vLLM`/`SGLang` + `CADRE_AIRGAP=1` · **Website `#use-cases` interactive asset-class showcase & desk configurator (`site/`)** |
| **Tier 2A — Fast Calibration & Alpha Proof (Prediction Markets)** | Rapid live ground-truth loop | Polymarket/Kalshi/official-gov MCP pack · `rule_lawyer` ambiguity redliner & UMA precedent corpus · Superforecasting ensemble + market-relative CLV/Excess-Brier ledger · Combinatorial LP arbitrage solver · Correlated fractional Kelly sizing & OPA bounded execution envelopes |
| **Tier 2B — Fundamental & Credit Moat** | Multi-manager, L/S & Distressed | Template-preserving `.xlsx` patcher + LibreOffice parity + Excel add-in · Vision/OCR bounding-box Citation Reader · 4:05 PM Earnings War Room + `actual`/`house`/`consensus` series · **Credit Covenant/LME Forensic Matrix + guarantor/recovery waterfalls + CS01/JTD + private-side cleansing workflows** · Supply-chain propagation + pod drawdown stops |
| **Tier 2C — Commodities & Physical Trading Moat** | Merchants & Energy/Power Funds | Physical S&D flow-conservation graph + formula-verified S&D `.xlsx` workbooks · EIA/USDA/LME/AIS/ECMWF/ISO-RTO pollers · Forward-curve, basis, crack/crush/spark spread models · CTRM physical–paper reconciliation + SPAN margin squeeze simulator + CFTC position limits & OFAC vessel screening |
| **Tier 2D — Quant & Volatility Moat** | Market makers & Systematic | OS-isolated Holdout Data Vault + Global Trial Registry (DSR/PBO/FDR) + Static Lookahead Linter · SLURM/Ray/K8s `SandboxProvider` + Parquet/ClickHouse/kdb+ mounts · Tail-latency & PCAP/ITCH replay PR gates + Mercurial/Phabricator · Exchange spec/fee diff engine · Full vol-surface, higher-order Greeks & dispersion suite |
| **Tier 3 — Macro, Private Markets & Alternative Packs** | Firm-wide multi-asset expansion | Central-bank redliner + ALFRED vintage macro nowcaster + KRD/FX carry risk · PE/VC VDR diligence matrix + LBO/cap-table waterfalls + LP pacing · Real Estate lease-abstracting matrix + refi-wall stress · Crypto on-chain/governance/unlock pack + liquidation/depeg risk · Biotech/Litigation/ILS specialized packs |
| **Tier 4 — Enterprise Procurement** | Firm-wide CISO sign-off | Native SAML 2.0 + SCIM 2.0 instant offboarding · CMEK/Vault encryption + OTel/SIEM forwarders · Time-travel session debugger + failure-to-eval mining + canary prompt rollouts · Helm/Terraform/SBOM air-gapped bundle |
