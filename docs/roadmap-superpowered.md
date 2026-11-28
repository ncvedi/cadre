# Cadre: from hobby swarm to a fund's research operating system

*Planning document, 29 November 2026. Written after a full read of the codebase (about 11k lines of Rust across five crates, the schema, the docs and the Control Room).*

The target user is a fund like Situational Awareness LP: a small, very senior team running a concentrated, thematic, often leveraged long/short book on the AI buildout (compute, memory, power, optics, data centres), plus private stakes. Its edge is a view of the AGI trajectory that is right earlier than consensus, turned into positions on the supply-chain bottlenecks that view implies. A tool that team would actually adopt has to make them **faster and more right on that specific edge**, and safer while doing it. Governance alone won't get it adopted, and neither will agent counts.

## Implementation status (updated 29 November 2026)

Everything below runs against real Postgres with the mock model and is covered by tests: 82 in total, up from 33. **Nothing has yet been run against a live model.** That is still the first item of Phase 0, and it needs an API key and a budget.

| Phase | Done | Not done |
| --- | --- | --- |
| **0. Prove it works** | Exact token accounting from API usage; project agent caps enforced in Postgres across processes; token-based restricted screening with output walling; configurable prices with unknown-model warnings; `eval --report` JSON for recorded runs; a fictional research showcase | **Live API runs and a measured 10-K memo benchmark**; OpenTelemetry tracing (Prometheus metrics shipped instead) |
| **1. Research substrate** | Sources with full-text search; claims with quote location, unit- and rounding-aware number matching and formula recomputation; citation-gated submissions; entities with identifiers, aliases and a typed graph; bitemporal metric store; EDGAR filings and XBRL point-in-time loading; Python research tool and sandbox image; quarantined-reader taint; full-text memory search | Embeddings (`pgvector`) alongside full-text search; PDF and transcript-vendor ingestion; the 200-claim gold set |
| **2. Always-on coverage** | Signals, triggers, cooldowns, schedules; LISTEN/NOTIFY dispatch; theses with KPIs and kill criteria that re-check on metric updates and open priority reviews; evidence for and against; the change digest and `cadre brief`; webhook delivery with label gating; fan-out | Batch-API earnings mode; real feeders (EDGAR RSS, transcripts, ISO queues) posting signals; populated AI-buildout graph |
| **3. Decisions & risk** | Forecast ledger scored on first publication; calibration by role and model with reliability buckets; upfront and person-set model routing; risk engine (exposures, themes, margin, correlated fall to margin call, liquidity, delta-gamma-vega scenarios, limits); approval-gated proposals with risk impact and 13D/13G flags; MNPI detector; restricted lists expanded through entities and subsidiaries | Historical replay eval suites; backtest artifacts; crowding and factor models; an LLM-assisted MNPI classifier |
| **4. Institutional hardening** | Operators with hashed tokens, roles and clearances; wall crossings; clearance-filtered API; hash-chained audit with WORM sink and `audit verify`; Bedrock and Vertex providers with failover; Dockerfiles, Compose profile, Kubernetes manifests; Prometheus `/metrics`; operations guide | OIDC/SSO; external policy engine; multi-tenancy; Firecracker; Terraform; a penetration test |

Of the "first ten pull requests" in section 6, all are done except **#5**, which needs a recorded live run. Item #10 shipped as unit tests over XBRL parsing rather than a 50-question live suite.

---

## 1. Honest assessment of where Cadre is

### What is genuinely strong (keep it, and build on it)

| Area | Why it matters for a fund |
| --- | --- |
| Durable step log + replay (`runtime.rs`) | Every model call and tool result is checkpointed, so you get crash-safety and a books-and-records trail for free. Most agent frameworks don't have this. |
| Board as source of truth, atomic `SKIP LOCKED` claims, leases | A correct concurrency core. Rare in hobby projects. |
| Policy in the gateway, not the prompt | Labels, taint, restricted names and approval holds are enforced in code. This is the right architecture for MNPI. |
| Append-only `events` with a trigger | Auditors will ask for this first. |
| Nested budgets checked before every call | Cost control at the task-tree level, so a stuck subtask can't run up a large bill. |
| Separation of duties (manager / worker / reviewer, no self-approval) | It mirrors how a research desk already works. |
| Clean crate boundaries and traits (`ModelProvider`, `Sandbox`, `Tool`) | Cheap to extend. |

### What makes it a hobby project today

1. **It has never run against the real model.** The README says so. Every flow, demo and load-test number comes from the mock provider, so nobody knows how it behaves on real work: whether agents decompose well, how often reviewers rubber-stamp, what a task really costs, or where it loops. This is the single largest credibility gap.
2. **Its domain is software, with finance applied as a skin.** The verification path is a shell `test_command`, git worktrees and a merge queue. For `analysis` and `document` tasks, which are what a fund produces, the only check is another LLM reading `progress_note` and an `evidence` JSON blob. The showcase uses fictional companies and has no data behind it.
3. **It has no data plane.** The tools are file I/O, offline shell, an allow-listed `fetch_url` and a bare stdio MCP client. There is no EDGAR/XBRL, transcripts, market data, alt data, document ingestion, or entity model.
4. **Memory is a flat wiki searched with `LIKE '%word%'`** (`memory.rs:101`). It has no entities, time series, embeddings or point-in-time view, and no notion of a claim with a source.
5. **The workflow is goal-driven only.** A human creates a goal and the swarm grinds through it. A fund's work is mostly *event-driven*: a filing drops, a transcript posts, a price gaps, a permit appears. There are no triggers, monitors or standing coverage.
6. **The agent loop predates current API capabilities.** It uses a hand-rolled handoff at a `chars/4` token estimate (`model.rs:42`), even though the API already returns exact `usage.input_tokens` each turn. It also uses no batch processing, no citations or search-result blocks, no structured outputs, no server-side context management and no code execution. Model escalation only happens *after* three failed attempts.
7. **Some security controls work in a demo but won't hold up in real use:**
   - *Restricted-name screening is a substring match over serialized JSON* (`tools/mod.rs`, `restricted_hit`). "Meta" matches `metadata`, while `MU`, "Micron Technology Inc.", a subsidiary, a CUSIP or an executive's name all slip through. It also only screens egress-type tools, never what agents *write*.
   - *Taint is binary, permanent and contagious.* Any memory written by a tainted session taints every session that later reads it (`builtin.rs:489`). In a research system nearly every input is web or third-party text, so within days the whole project is tainted. At that point the control either blocks everything or gets switched off. It needs a finer model (see §3.8).
   - *Per-project agent caps are counted per process.* `dispatch()` counts only the in-memory `running` map, so two orchestrators on one database each allow `max_agents`. That breaks the "several orchestrators can share one database" claim for caps, though claims themselves stay safe.
   - A single shared bearer token, `x-cadre-user` taken on trust, and no SSO or per-person RBAC. Who a person is should decide what they can see (wall-crossing).
8. **The evals are toys.** Fizzbuzz and "write three lines" measure plumbing, not judgement. No metric connects to being right about the world.
9. **The 5,000-agent load test is a vanity metric.** A fund's bottleneck is the quality of verified insight per analyst-hour. Agent count isn't it. Ten agents that are right beat ten thousand that are plausible.
10. **The UI is a 2,000-line single HTML file** built around a kanban board. Analysts don't want to manage tickets. They want answers, deltas and alerts.

---

## 2. The reframe

> **Cadre is a governed swarm that maintains a living, source-verified world model of the AI buildout, watches it continuously, and turns changes in it into checked, calibrated, decision-ready research — with every number traceable and every boundary enforced in code.**

Three shifts follow from that:

| From | To |
| --- | --- |
| Tasks and tickets | **Claims, theses and forecasts** as first-class objects. Tasks become the machinery underneath. |
| "A reviewer approved it" | **"It was mechanically verified"**: every number recomputed, every citation resolved to a source span, high-stakes conclusions reached independently more than once. |
| Human-started goals | **Always-on coverage**: triggers and monitors spawn work, and humans steer by thesis and priority. |

The governance core stays as it is. It's the moat that lets a regulated fund say yes.

---

## 3. North-star capabilities

### 3.1 The world model (the core asset)

A bitemporal knowledge graph in Postgres, with `pgvector` for retrieval. Every fact records when it was true and when Cadre learned it, so as-of queries are exact and there's no look-ahead.

- **Entities:** issuers (with tickers, CUSIP/ISIN/FIGI, subsidiaries and aliases), people, facilities (fabs, OSAT and CoWoS lines, data-centre campuses, substations, power plants), products (GPU/ASIC SKUs, HBM generations, optics), contracts (PPAs, offtakes, LTAs), and AI labs and models.
- **Edges:** supplies, customer-of, owns, builds, powers, competes-with, each weighted and sourced.
- **Metrics:** time series with units, a period, the source and a confidence. Examples: CoWoS wafers/month, HBM bit shipments, MW under construction, interconnection queue position, capex guidance, token prices, and training cluster size.
- **Claims:** an atomic assertion with ≥1 source span, an extractor, a verifier verdict and a contradiction set.

This replaces `memory_entries` as the substrate. The current typed memory becomes a thin "decisions and conventions" layer on top.

**The specific wedge for an SA-style fund is the compute-to-power bottleneck graph:** a quantified, continuously updated map from model scaling, through clusters, accelerators, CoWoS/HBM/substrates/optics, then data centres, power, turbines/transformers and the grid, down to the listed equities exposed at each node. That's their thesis, made executable.

### 3.2 Claim-level provenance and real verification

Replace the analysis path in `verify.rs` with a verification pipeline that has several layers:

1. **Citation resolution.** Every claim in a deliverable must point at a stored source span (filing section, transcript timestamp, table cell). A deterministic checker confirms the span exists and contains the cited figure. Unsupported claims fail the build, the same way a failed test does today.
2. **Numeric recomputation.** Derived numbers (margins, growth, bridges, sensitivities) are recomputed in a sandboxed Python/Polars kernel from the cited inputs, and the deliverable's number must match within tolerance.
3. **Cross-source reconciliation.** Key figures are checked against a second source (XBRL vs transcript vs press release), and disagreements become flagged claims rather than silent picks.
4. **Independent replication for high-stakes outputs.** N analysts with different prompts or models work blind, a reconciler compares them, and divergence above a threshold escalates to a human. This generalises the README's "reviewer recomputes" promise into code.
5. **A red-team role.** An adversarial reviewer whose only job is to find the strongest counter-case and the weakest-sourced claim. Its output is attached to the memo, not hidden.

The reviewer LLM still exists, but it judges *reasoning and relevance* after the mechanical layers pass, the same way it now only runs after tests pass.

### 3.3 Always-on coverage: triggers, monitors, standing tasks

- **Sources as streams.** These include EDGAR RSS and full-text search, transcript vendors, news, price and volume bars, Taiwan monthly revenue reports, Korean trade data (HBM and memory exports), Japanese equipment orders, ISO/RTO interconnection queues, FERC filings, county permit portals, job postings, model releases (arXiv, Hugging Face, lab blogs) and API price changes.
- **Triggers.** Declarative rules ("new 10-Q for any issuer in coverage", "interconnection request > 300 MW in ERCOT", "price move > 3σ in a held name") that create tasks with a template, budget, classification and SLA.
- **Monitors.** Long-lived, cheap watchers on the lowest-cost model tier that triage events and escalate only what's material.
- **An earnings-season mode.** Bulk extraction over hundreds of transcripts through the batch API at a lower price, followed by targeted deep-dives on the deltas.

The orchestrator moves from a polling `tick` to `LISTEN/NOTIFY` (or NATS), so event-to-agent latency drops to seconds.

### 3.4 Theses as first-class objects

A `theses` table holds a statement, the mechanism, the exposed positions, KPIs and leading indicators (linked to world-model metrics), **kill criteria**, a pre-mortem and a confidence history.

- Agents continually attach evidence *for* and *against*, each item a claim with provenance.
- Movement toward a kill criterion pages a human with the evidence attached.
- A weekly "what would make us wrong" job runs the red team against every live thesis.

This is where Cadre stops being a task runner and becomes part of the investment process.

### 3.5 A forecast ledger and calibration (the real eval)

- Agents make **dated, resolvable, numeric forecasts** with intervals, for example "NVDA data-centre revenue FQ3", "TSMC CoWoS capacity end-2027", "PJM capacity auction clearing price".
- An automated resolver scores them against the realised values from the world model, using Brier and log scores and interval coverage.
- Scores roll up by role, prompt version, model, effort level and data source, which gives a **calibration-based router**. Spend Opus-tier tokens where it measurably beats Sonnet-tier, and route triage to the cheapest model that stays calibrated.
- **Historical replay evals.** Freeze the world model as of a past date, ask the swarm the questions an analyst would have asked then, and score against what happened. The point-in-time schema exists to make this possible, and it lets you backtest the *research process*, not just signals.

The headline metric becomes **cost per verified, calibrated insight**, replacing "cost per accepted task".

### 3.6 The quant and risk bridge

- **A research sandbox** with a Python kernel, read-only mounts of point-in-time data, no network, and resource caps. It reuses the existing Docker sandbox but with real images (Polars, NumPy, statsmodels, a backtest library).
- **Backtests as verified artifacts.** Code, data snapshot hash and results are stored together, and a reviewer re-runs them before acceptance. That carries the merge queue's "re-test before merge" idea over to research.
- **A portfolio and risk swarm** run nightly and on demand:
  - factor and theme exposure, crowding (13F overlap, short interest, options positioning), and liquidity (days-to-exit at participation limits)
  - **stress scenarios written in the fund's own language**, such as "AI capex pause of two quarters", "HBM oversupply", "power-equity de-rating", or "correlations go to 1 across the AI complex"
  - **margin and financing stress** under prime-broker methodologies: how much drawdown triggers margin calls, and what gets sold first
  - options Greeks across the book, and gamma and vega under the scenarios
- **Position proposals, never orders.** Output is a structured proposal (instrument, size, rationale and thesis link, risk impact) that always goes to `awaiting_approval`. Approved proposals go to the `outbox` for an OMS adapter that a human operates. Autonomous trading stays out of scope, and the existing approval architecture already enforces that.

*Why this matters for this customer in particular:* reporting in 2026 (largely secondary and not independently verified here) described the fund growing very quickly on leveraged, concentrated AI-infrastructure exposure, and then meeting severe margin pressure in mid-2026. Whatever the exact facts, a **margin and liquidity stress swarm tied directly to thesis evidence** is the capability a fund like this would value most after the research edge itself.

### 3.7 MNPI, wall-crossing and compliance done properly

- **An entity-resolved restricted and watch list.** Match on issuer IDs, not strings, expanding to tickers, aliases, subsidiaries, executives and securities. Screen **every** tool input *and* every agent output and memory write, not just egress.
- **An MNPI classifier at ingestion.** Expert-call notes, channel checks and anything from an expert network are auto-labelled `restricted`. A model-based detector flags likely MNPI in other content and sends it to compliance.
- **A wall-crossing workflow.** Crossing a person or project over the wall is an audited event that changes their clearance. Projects inherit restrictions, and wall-crossed material can't flow into outputs for un-crossed people. This ties the existing label system to *human* identity.
- **Records and regulatory hooks:**
  - WORM audit sink (S3 Object Lock or equivalent) for books-and-records retention
  - a deterministic export for exams
  - 13F/13D/13G threshold monitors on proposals
  - marketing-rule checks on anything that leaves the firm
- **Data-licence entitlements as labels.** Some vendor data can't feed certain outputs or users. Model this as another label dimension the gateway enforces.

### 3.8 A redesigned taint model

Keep the guarantee that **untrusted text never drives egress or privileged actions**, but stop it from spreading to every session that reads anything:

- **Quarantined readers.** Agents that read untrusted documents produce only **schema-validated structured output** (claims, numbers, entities with source spans). The output's *type* removes the risk: a validated `{metric, value, unit, period, span}` carries no instructions. Privileged agents consume those records without becoming tainted.
- **Field-level provenance.** Free-text fields from untrusted sources stay tainted, while typed fields that pass validation are cleared.
- **Egress agents** (outbox, OMS adapters, external comms) never read raw untrusted text at all.

This is the established dual-model / quarantined-LLM pattern, and it fits Cadre's gateway design.

### 3.9 An analyst-grade interface

- **An ask box rather than a board.** You ask a question, watch the decomposition live, and get back a memo with inline citations that open the source span. The board becomes a drill-down for operators.
- **"What changed since yesterday."** A diff of the world model and theses, ranked by materiality to the book.
- **A morning brief and push alerts** for kill criteria, risk breaches and pending approvals, delivered by Slack and email through the outbox adapters, with mobile push for urgent items.
- **Exports that analysts trust:** notebook-native outputs, tables that can be pasted into models, and Excel/PDF exports that keep their citations.
- **A rebuilt frontend.** Move off the single `ui.html` to a real frontend (typed API client, components, tests). The API is already the right shape.

### 3.10 A modern agent runtime

Check each item against current Anthropic API documentation before building (`claude-api` skill), because feature names and shapes change.

- **Exact context accounting.** Use the returned usage instead of `chars/4`, and use server-side context management or compaction where available. Keep the handoff note only as the cross-session boundary.
- **Structured outputs and strict tool schemas** for every extraction and every quarantined reader.
- **Citations and search-result content blocks** so provenance comes from the model rather than from a prompt asking for it.
- **Batch processing** for ingestion and earnings season, and **prompt caching** for each document set (cache the 10-K once and question it many times).
- **Upfront difficulty routing** from calibration data (§3.5) instead of escalating only after three failures.
- **Parallel fan-out primitives:** "map this over 200 issuers" as one manager action with a typed reduce step, not 200 hand-written `create_subtask` calls.
- **Configurable pricing and model lists** (`Prices::defaults()` is hard-coded) and a provider registry, with Bedrock and Vertex for data residency.

---

## 4. Phased plan

Each phase has an exit criterion that's measurable, not "implemented".

### Phase 0: prove it works for real (2–3 weeks)
- Live runs against the real API on a small budget. Fix everything that breaks: tool-schema mismatches, loop behaviour, reviewer leniency, cost.
- OpenTelemetry tracing and a cost/latency dashboard per role and model.
- Exact token accounting, and a fix for the per-process agent cap (count in Postgres).
- Word-boundary and alias matching as a stopgap for restricted names, plus output screening.
- Replace the fictional showcase with **real public companies and public data** (EDGAR only).
- **Exit:** a live run that produces 10-K deep-dive memos on 5 real issuers, with per-claim accuracy measured by hand, cost per memo recorded, and failure modes written down.

### Phase 1: the research substrate (6–8 weeks)
- Document ingestion (EDGAR/XBRL, transcripts, PDFs) into source spans, chunks and embeddings in `pgvector`.
- An entity model with identifiers, and a bitemporal claims and metrics schema.
- Citation resolver and numeric recomputation as the verification pipeline for analysis tasks.
- A Python research sandbox with read-only data mounts.
- Quarantined-reader taint model.
- **Exit:** on a 200-claim gold set, 100% of numeric claims are mechanically traced, unsupported claims stay under 1%, and XBRL-checkable figures are over 99% correct.

### Phase 2: always-on intelligence (8–10 weeks)
- Event sources, triggers and monitors, plus `LISTEN/NOTIFY` dispatch.
- Theses with KPIs and kill criteria, and evidence attachment.
- **The AI-buildout bottleneck graph** populated for around 200 issuers and their key facilities.
- Earnings-season batch mode, the morning brief, and Slack/email outbox adapters.
- **Exit:** a verified delta memo against the thesis within 15 minutes of any covered transcript or 10-Q, with zero kill-criterion movements missed in a month of shadow running.

### Phase 3: decisions and risk (10–12 weeks)
- Forecast ledger, resolver and calibration router, plus historical replay evals.
- Backtests as verified artifacts.
- Portfolio and risk swarm covering exposures, crowding, liquidity, scenario stress, margin and financing stress, and Greeks.
- Position proposals through approvals to the outbox.
- Entity-resolved restricted lists, the MNPI classifier and the wall-crossing workflow.
- **Exit:** three months of live forecasts that beat a consensus/naive baseline on Brier score, and a nightly risk pack that a PM reads every morning.

### Phase 4: institutional hardening (in parallel from Phase 2)
- OIDC/SSO and per-person RBAC tied to clearance and wall status.
- WORM audit sink, secrets management, encryption at rest.
- VPC and air-gapped deployment (Helm/Terraform), Bedrock/Vertex providers, zero-data-retention configuration.
- Backup, disaster recovery and a tested restore.
- Third-party penetration test, a SOC 2-style control map, and an exportable model risk record (prompts, versions, eval results).
- **Exit:** passes a fund's operational due diligence questionnaire without caveats.

---

## 5. What to stop or demote

- **The generic "department" framing** in the README and docs. Lead with research verification and the world model.
- **The 5,000-agent load test as a headline.** Keep it as a regression test and lead with accuracy and calibration numbers instead.
- **The merge queue as a centrepiece.** It's still useful for the internal-tooling projects, but it isn't the product.
- **Kanban as the home screen.** Make it an operator view.
- **"Institutional" language before Phase 0 is done.** Credibility comes from published live results.

---

## 6. The first ten concrete pull requests

1. Use real `usage.input_tokens` for context decisions and delete `approx_tokens` from the hot path.
2. Count per-project running agents in Postgres (`agents.status = 'running'`) inside `claim_batch`.
3. Restricted screening: word-boundary matching, alias lists, and screening of `memory_write`, `send_message` and `submit_for_review` payloads.
4. Prices and models loaded from config, with a startup warning for unknown models.
5. A live-run harness: `cadre demo --real` with budget caps, recording a JSON report (cost, steps, outcomes) under `bench/`.
6. An EDGAR MCP server (filings, XBRL facts, full-text search), labelled `public` and trusted for XBRL.
7. A `sources` / `spans` schema plus a `cite` tool. `submit_for_review` rejects analysis deliverables that contain uncited numbers.
8. The Python research sandbox image, plus a `run_python` tool returning structured results.
9. A `LISTEN/NOTIFY` wake-up on task state changes, keeping the tick as a fallback.
10. An eval suite v2: 50 real-filing extraction questions with XBRL ground truth, scored automatically.

---

## 7. Risks to the plan

- **Model behaviour is unproven at this task length.** Phase 0 exists to find out early. If decomposition is weak, constrain managers to templates per task type before trying to make them smarter.
- **Data licensing**, not engineering, will gate the alt-data and transcript connectors. Design the entitlements layer early.
- **False confidence.** A verified-looking memo built on a wrong premise is worse than no memo. The red team, independent replication and calibration tracking are the defences, and none of them is optional.
- **Scope.** Each phase has to be useful on its own. Phase 1 alone, "every number traced", is already worth more to a fund than everything Cadre does today.
