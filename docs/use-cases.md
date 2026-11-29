# Multi-Asset Use Cases & Vertical Packs

[← Docs Index](README.md) · [Architecture](architecture.md) · [Platform Guide & Reference](platform-guide.md)

Cadre is built as a single self-hosted **Rust + Postgres operating system** for turning financial enterprises into **agent-native firms** across every major asset class. Rather than deploying disconnected copilots per desk, every team shares one durable state machine, mechanical verification layer, and compliance perimeter while swapping domain logic via **Vertical Packs** (`cadre pack list`).

## Built-In Vertical Packs

Inspect or enable any built-in pack from the CLI or HTTP API:

```bash
cadre pack list
cadre pack show prediction-markets
cadre pack enable <project-id> commodities
```

| Pack ID | Desk / Asset Class | Specialized Agent Workforce | Redline Profile | Native Risk & Compliance Guardrails |
| --- | --- | --- | --- | --- |
| `equities` | Fundamental Equities & Multi-Manager | `manager`, `worker`, `reviewer`, `judge`, `red_team`, `librarian`, `auditor` | `sec_filing` | Factor VaR/CVaR, Reg-T vs Portfolio Margin, 3-statement gate, forensic short screen, pod drawdown ladders, 13D/13G |
| `quant` | Quant Trading, Market Making & Systematic | `manager`, `worker`, `reviewer`, `auditor` | `exchange_spec`, `fee_schedule` | Holdout Data Vault, Global Trial Registry (DSR/PBO/FDR), Python/SQL lookahead linter, TCA capacity, p99 latency & PCAP replay gates |
| `prediction-markets` | Prediction Markets & Event Contracts | `rule_lawyer`, `base_rate`, `inside_view`, `microstructure`, `red_team`, `judge` | `prediction_rule` | Ambiguity trap gate (0–100), CLV & Excess-Brier calibration, combinatorial LP arbitrage, correlated fractional Kelly, OPA fast envelopes |
| `commodities` | Commodities, Energy, Power & Physical | `sd_analyst`, `curve_strategist`, `physical_recon`, `red_team`, `reviewer` | `isda_tariff` | S&D conservation check, forward-curve & crack/crush/spark spreads, CTRM physical-paper recon, SPAN variation squeeze, CFTC limits & FND alerts |
| `credit` | Credit, Distressed & Special Situations | `covenant_counsel`, `restructuring_analyst`, `red_team`, `reviewer`, `auditor` | `credit_indenture` | LME loophole scanner (J.Crew/Serta/Chewy/double-dip), EV recovery waterfalls, DV01/CS01/JTD, private-side RLS wall-crossing |
| `macro-fx` | Rates, Sovereign Debt & Global Macro / FX | `macro_strategist`, `central_bank_watcher`, `red_team`, `judge` | `central_bank_statement` | Hawkish/dovish policy diffing, vintage ALFRED macro series, KRDs, FX CIP cross-currency basis, macro regime shocks |
| `volatility` | Volatility, Derivatives & Structured Products | `vol_quant`, `structurer`, `red_team`, `reviewer` | `isda_tariff` | Analytic Black-Scholes + vanna/volga/charm/speed/zomma, calendar/butterfly no-arb vol surface check, strike-pin alerts |
| `private-equity` | Private Equity, VC & Growth | `diligence_lead`, `qoe_modeler`, `red_team`, `reviewer` | `credit_indenture` | VDR diligence matrices, formula-verified LBO/cap-table waterfalls, board-pack KPI kill criteria, DPI/RVPI/TVPI pacing |
| `real-estate` | Real Estate, Infrastructure & Project Finance | `lease_abstractor`, `infra_modeler`, `red_team`, `reviewer` | `lease_agreement` | Lease-abstracting matrices, rent-roll recon, NOI/WALT/DSCR/LTV & cap-rate expansion refi-wall stress |
| `crypto` | Crypto, Digital Assets & DeFi | `protocol_auditor`, `onchain_analyst`, `red_team`, `reviewer` | `smart_contract`, `dao_governance` | Governance/contract upgrade redlines, bitemporal token unlocks, perp basis/funding, liquidation distance & stablecoin-depeg shocks |
| `alternatives` | Biotech Royalties, Litigation Finance & Cat Bonds | `trial_analyst`, `docket_counsel`, `cat_modeler`, `red_team`, `judge` | `clinical_protocol`, `court_brief` | Phase-adjusted biotech rNPV, docket redlining & milestone Kelly, cat-bond attachment/exhaustion layer loss modeling |

## Turnkey Multi-Asset MCP Adapters (`examples/mcp/`)

- `market_data.py` — Equity quotes, daily bars, fundamentals (Polygon, FMP, bridge, fixture)
- `warehouse.py` — Read-only SQL over SQLite, DuckDB, Snowflake, BigQuery
- `prime_broker.py` — Prime-broker positions, cash, margin CSV drops
- `prediction_markets.py` — Polymarket Gamma/CLOB & Kalshi markets, L2 orderbooks, resolution rules
- `commodities.py` — Forward curves (Brent/TTF/LME), EIA/GIE/LME inventories, outages, AIS chokepoints
- `credit_macro.py` — Vintage ALFRED macro series, central-bank statements, credit indentures & tranches
- `crypto_onchain.py` — Perp funding & basis, bitemporal token unlocks, DAO governance proposals

## Runnable Zero-Token Showcases

```bash
./examples/research-showcase.sh    http://127.0.0.1:7878
./examples/prediction-showcase.sh  http://127.0.0.1:7878
./examples/commodities-showcase.sh http://127.0.0.1:7878
./examples/credit-showcase.sh      http://127.0.0.1:7878
```
