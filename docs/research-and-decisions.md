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

- **Quoted claims.** The quote must appear in the stored source, after whitespace and typographic punctuation are normalized, and be at least 8 characters long. If the claim has a value, that value must appear in the quote. The check allows for how figures are written: units, thousands, millions or billions ("in millions" tables), scale words (`$2.1 billion`, `3.5bn`), percentages and fractions (`57.3%` supports `0.573`), accounting negatives (`(12.0)`), and rounding to the precision written.
- **Derived claims.** Every input must be a verified claim. The formula (`+ - * / ^`, parentheses, `abs min max sqrt ln log10 exp round`) is recomputed in Rust and must match the stated value within 0.5%. If no value is stated, the computed one is stored.
- **What a verified claim feeds.** A verified claim with an entity, metric, period end and value also lands in the metric store, dated by its source's publication time.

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

### Delivery

`CADRE_OUTBOX_WEBHOOKS` maps outbox destinations to webhooks. Bodies are Slack-compatible `{"text": ...}`. Delivery retries with backoff. Two items are never posted to a webhook:
- anything labeled above `CADRE_OUTBOX_MAX_LABEL` (default `confidential`);
- orders (`oms`) unless that destination has its own explicit route.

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
