# Research, Coverage & Decisions

[← Docs Index](README.md) · [Security & Compliance](security-and-compliance.md) · [Operations →](operations.md)

This guide covers the parts of Cadre built for a thesis-driven investment team: a source-verified research substrate, always-on coverage, theses with kill criteria, a forecast ledger scored against reality, and a portfolio risk engine. Agents never trade; every decision with consequences goes to a person.

---

## 1. The research substrate

| Object | What it is | Where |
| --- | --- | --- |
| **Entity** | A company, person, facility, product, contract or lab, with identifiers (ticker, CIK, ISIN, CUSIP, FIGI, LEI), aliases and an owner (`parent`). | `entities` |
| **Edge** | A typed, weighted, sourced relationship: `supplies`, `customer_of`, `owns`, `operates`, `powered_by`, `competes_with`, `located_in`, `invests_in` … The supply-chain graph. | `entity_edges` |
| **Source** | A stored document: filing, transcript, web page, note, dataset, expert call. Deduplicated by content hash, full-text indexed, labeled, and marked untrusted when it came from the web or a tainted session. | `sources` |
| **Claim** | One atomic assertion, either **quoted** (source + exact quote) or **derived** (formula over other claims). Verified mechanically when recorded. | `claims` |
| **Metric point** | A value for (entity, metric, period), stored **bitemporally**: `valid_at` (when it became public) and `known_at` (when Cadre learned it). | `metric_points` |

### Claim verification (no model involved)

- **Quoted claims.** The quote must appear in the stored source, after whitespace and typographic punctuation are normalized, and be at least 8 characters long. If the claim has a value, that value must appear in the quote. The check allows for how figures are written: units, thousands, millions or billions ("in millions" tables), scale words (`$2.1 billion`, `3.5bn`), percentages and fractions (`57.3%` supports `0.573`), accounting negatives (`(12.0)`), and rounding to the precision written. Layout-preserving ingestion records the exact **page, table/row/column cell, or transcript speaker turn** so clicking any claim opens the highlighted source in the side-by-side Citation Reader.
- **Derived claims.** Every input must be a verified claim. The formula (`+ - * / ^`, parentheses, `abs min max sqrt ln log10 exp round`) is recomputed in Rust and must match the stated value within 0.5%. If no value is stated, the computed one is stored.
- **What a verified claim feeds.** A verified claim with an entity, metric, period end and value also lands in the metric store, dated by its source's publication time.

### Layout ingestion, hybrid search, redlines & the research matrix

- **Layout-preserving PDF, HTML & transcript ingestion:** Preserves page numbers, bounding boxes, table cell coordinates (`table`, `row`, `column`), footnotes, and speaker turns (role + prepared remarks vs. Q&A).
- **Hybrid retrieval (`pgvector` + FTS):** Fuses Postgres full-text ranking with embedding similarity via Reciprocal Rank Fusion (`cadre-hash-v2` offline canonical finance embedder or neural Voyage via `CADRE_EMBEDDER=voyage`), using `pgvector` HNSW indexes when installed or exact cosine fallback.
- **Filing redlines:** Aligns consecutive 10-Q/10-K filings item-by-item, ignores routine year roll-forwards, scores materiality (new risk factors, material weakness, export controls, concentration shifts), and emits `filing_redline` signals automatically.
- **Research matrix (`#/matrix`) & side-by-side citation reader:** Fans out one worker task per `(row, column)` cell; every filled cell stores a mechanically verified `claim_id` clicking straight to the highlighted source passage. See [Platform Guide — Document intelligence](platform-guide.md#document-intelligence).

### Citation gating

For `analysis` and `document` tasks (when the project's `require_citations` is on, which is the default), `submit_for_review` is refused if any of these hold:
- any claim the task recorded failed verification;
- the summary contains a figure that no verified claim supports. Years, small counts and identifiers such as `H100`, `Q3` or `10-K` are ignored.

The reviewer's brief lists every claim with its verification note, so the reviewer spends its tokens on judgement rather than arithmetic.

### As-of queries and backtests

`query_metric` (and `GET /api/entities/{id}/metrics/{metric}?as_of=`) returns, for each period, the latest value that was both public and recorded by `as_of`. Restatements appear only after their filing date. Replay evals and backtests built on this store therefore never see the future.

### Research tools (worker role)

| Tool | Purpose |
| --- | --- |
| `find_entity`, `upsert_entity`, `link_entities`, `graph_neighbors` | Build and walk the entity graph (up to 6 hops, upstream or downstream). |
| `add_source`, `search_sources`, `read_source` | Store and read documents (Postgres full-text search with snippets). |
| `record_claim`, `search_claims` | Record verified claims; find claims to reuse as formula inputs. |
| `query_metric` | Read a metric's history as of a date. |
| `run_python` | Run Python in the network-less sandbox. Scripts are kept under `analysis/` so reviewers can re-run them. Build `deploy/sandbox` for an image with numpy, pandas, polars, scipy and statsmodels. |
| `edgar_lookup`, `edgar_filings`, `edgar_fetch_filing`, `edgar_xbrl_facts` | SEC EDGAR: resolve a ticker to its CIK, list filings, store filing text as a firm-wide source, and load XBRL facts into the metric store. Needs `CADRE_SEC_USER_AGENT`. |

### EDGAR XBRL, point-in-time

`edgar_xbrl_facts` and `cadre edgar-backfill NVDA MU TSM` load SEC companyfacts into the metric store with `valid_at = known_at = filing date`. Because the archive keeps restatements with their own filing dates, the store is look-ahead-free from the first load.

How facts map to metrics:
- Quarterly facts keep the metric name (`revenue`), and fiscal-year facts get `_annual` (`revenue_annual`).
- Year-to-date cumulative values are dropped, so a series never mixes period lengths.
- Each load also stores a citable text source with one line per fact, so agents can quote the numbers in claims.

---

## 2. Always-on coverage

### Signals and triggers

Feeders (EDGAR RSS, transcript vendors, price alerts, permit scrapers) post **signals**:

```bash
curl -X POST localhost:7878/api/signals -H 'content-type: application/json' \
  -d '{"kind": "filing", "entity": "NVDA", "payload": {"form": "10-Q", "url": "https://..."}, "source": "edgar-rss"}'
```

A **trigger** turns matching signals, or a schedule, into tasks. Filters can match on:
- tickers (`tickers`);
- payload fields, including any-of lists and dotted paths;
- numeric bounds (`min`, `max`, `abs_min`).

Templates fill `{{entity}}`, `{{ticker}}` and `{{payload.*}}`. A cooldown stops a burst of signals from opening duplicate tasks. Schedule-only triggers (`schedule_secs`, at least 60) suit the morning brief, a weekly red team or a nightly risk pack.

```json
{"name": "Filing delta", "signal_kind": "filing",
 "filter": {"tickers": ["NVDA", "TSM"], "form": ["10-Q", "10-K"]},
 "template": {"title": "{{payload.form}} delta: {{entity}}", "goal": "Read {{payload.url}} ...", "kind": "analysis", "budget_usd": 4},
 "cooldown_secs": 3600}
```

### Wake-ups

A Postgres `NOTIFY` on board changes wakes the orchestrator at once; the polling tick is only a fallback. New metric points send a notification that re-checks the thesis criteria watching that metric.

### Fan-out

`create_subtasks` applies one template to up to 200 items in a single call (for example "earnings delta for every covered issuer"), within the parent task's remaining budget.

### What changed

`GET /api/projects/{id}/changes?since_hours=24` and `cadre brief <project>` return or print the morning digest:
- theses and the state of their criteria;
- alerts: breaches, MNPI flags, restricted blocks and fired triggers;
- newly verified figures;
- finished and escalated work, and pending approvals.

### Built-in pollers & multi-channel delivery

- **Pollers (`CADRE_POLL_SECS`):** Built-in EDGAR poller (`8-K`, `10-Q`, `10-K`, `SC 13D/13G`, `Form 4` with silent first-sight baseline and optional `CADRE_EDGAR_AUTOFETCH=1` auto-redlining), price/volume feed poller (`price_move` / `volume_spike`), and prime-broker drop folder reconciler (`CADRE_PB_DROP_DIR`).
- **Delivery adapters (`CADRE_OUTBOX_WEBHOOKS`):** Route outbox items to interactive **Slack approval cards** (with signed `POST /slack/interactions` Approve/Reject buttons), **SMTP** email briefs, **Linear**, **Jira**, **FIX 4.4** `NewOrderSingle` staging files, or standard webhooks. Anything labeled above `CADRE_OUTBOX_MAX_LABEL` (default `confidential`) or unrouted `oms` orders are never posted.

### Ensembles, red team, batch sweeps & walk-forward backtests

- **Best-of-N ensembles + Judge:** Spawn N independent workers (optionally on different models/variants) and route them to a `judge` role with a mechanical `ensemble_report` listing every numeric agreement and disagreement.
- **Automated Red Team (`red_team` role):** Opens automatically on confident theses (`CADRE_RED_TEAM_MIN_CONFIDENCE`), pending trade proposals, and high-stakes analyses; scored strictly on verified contradicting claims and distinct sources.
- **Message Batches sweeps:** Run half-price extraction over large filing sets via Anthropic Message Batches; every returned number passes mechanical quote verification before touching the metric store.
- **Walk-forward backtests & harness diagnostics:** Step quarter-by-quarter over point-in-time bitemporal history (with live tools refused for agent-mode backtests), score against first-published prints (MAPE, coverage, Brier, Sharpe), tag session failure modes (`cadre live taxonomy`), and A/B diff eval reports (`cadre live compare`). See [Platform Guide — Live data & harness](platform-guide.md#live-data-test-time-compute--harness-engineering).

---

## 3. Theses and kill criteria

A thesis records:
- a statement and the mechanism behind it;
- the positions it supports, and a pre-mortem;
- a confidence between 0 and 1;
- **criteria** tied to metrics.

A kill criterion is written as the condition that kills the thesis (`hbm_price_yoy < 0`). Each criterion is `ok`, `warning` (within `warn_margin` of breaching) or `breached`.

When a kill criterion breaches:
1. The thesis goes to `at_risk`.
2. A **high-stakes, priority-100 analysis task** opens to re-examine it. It runs on the stronger model up front.
3. `#managers` gets a message and the `alerts` outbox gets an alert.
4. A criterion event is written to the audit log.

Agents attach evidence for or against a thesis with `add_thesis_evidence`, citing verified claims. They change confidence or status with `update_thesis`, and every change is logged with a note.

---

## 4. Forecasts and calibration

`make_forecast` records a dated, resolvable forecast about a metric that will appear in the metric store:
- **numeric:** a point estimate with an 80% interval (p10, p90);
- **binary:** the probability that `metric op threshold` will hold.

The orchestrator scores open forecasts once the period's value is published. It uses the *first* published value, so a later restatement does not rewrite the score.

The calibration report (`cadre calibration`, `GET /api/calibration`) breaks results down by role and model:
- Brier and log scores;
- median absolute percentage error;
- 80%-interval coverage (about 80% when well calibrated);
- reliability buckets.

**Routing.** High-stakes and priority-100 tasks use the escalation model up front. Otherwise a person can route a role and task kind to a model from the calibration evidence (`POST /api/routes`). Repeated failure still escalates as before.

---

## 5. Portfolio risk

A book has a NAV, settings and positions. Positions can be delta-one, or options with delta, gamma and vega. Load them from the prime broker or OMS file with `POST /api/books/{name}/positions`. The risk pack (`risk_report`, `cadre risk`, `GET /api/books/{name}/risk`, and the **Risk** view) reports:

- **Exposures:** gross, net and beta-adjusted net, leverage, theme concentration and the largest positions.
- **Margin:** the requirement (a flat rate on long and short market value, a concentration add-on, and short-option requirements; every rate is configurable), the excess, and the **correlated market fall that would trigger a margin call**, solved by bisection.
- **Liquidity:** days to exit at a participation rate of ADV, and the share of gross exposure that can be exited in 1, 5 and 20 days.
- **Scenarios:**
  - stored ones, or the built-in AI-infrastructure set: AI capex pause, memory oversupply, power de-rating, correlation to one, AI melt-up;
  - each scenario is a market move through beta plus moves for tagged themes and a vol shift, with delta-gamma-vega repricing for options;
  - each result reports P&L, margin after the scenario, and whether it ends in a margin call.
- **Breaches:**
  - a margin deficit;
  - a margin call within a 15% correlated fall, or in any scenario;
  - leverage, position and theme limits.

This is a deliberately transparent first-order model. Calibrate the rates to your prime broker's methodology before relying on the margin figures.

### Position proposals

`propose_position` computes, before a person sees the trade:
- the trade's effect on leverage, margin headroom, the worst scenario and the limits;
- compliance flags: the restricted list (which blocks the trade outright), the 5% ownership threshold for 13D/13G (from shares outstanding in the metric store), and the linked thesis's status.

It then files an approval carrying all of that. Only an approved request runs `execute_position`, which writes the order to the outbox for the OMS adapter a person operates. No role can call `execute_position` directly.

### Interactive what-if sizing, factor risk, margin & prime-broker reconciliation

On the **Risk** view (`#/risk`) and via `cadre deliver`:
- **What-if sizing:** Edit target quantities or add a ticker and recompute leverage, margin excess/utilisation, fall-to-margin-call, exit liquidity, worst scenario, breaches, and 13D/13G proximity as you type (`POST /api/books/{name}/whatif`).
- **Factor & covariance risk:** Ledoit-Wolf shrunk covariance from `close_price` history, parametric & historical VaR/CVaR (95%/99%), market + theme factor decomposition, per-position betas/risk shares, correlation clusters, and crowding overlap (`GET /api/books/{name}/factor-risk`).
- **Reg-T vs. portfolio margin & PB reconciliation:** Side-by-side Reg-T and delta-gamma portfolio margin with liquidity/concentration haircuts (`GET /api/books/{name}/margin`), plus automated prime-broker CSV reconciliation surfacing quantity/price/missing breaks (`POST /api/books/{name}/recon`).

---

## 6. Institutional deliverables

- **Formula-verified Excel (`.xlsx`):** `build_workbook` rejects hardcoded outputs and requires every input to bind to a verified `claim_id` or declared assumption, recalculates all formulas in Rust with cycle/error checks, and embeds a **Provenance** sheet.
- **IC memos & tear sheets:** One-click export of any thesis (with kill criteria, verified evidence, clickable Control Room citation deep-links, red-team findings, forecasts, and book risk) to **HTML**, **Markdown**, **`.docx`**, **`.pptx`**, or **Typst**. See [Platform Guide — Deliverables & risk](platform-guide.md#deliverables-risk--engineering-loops).
