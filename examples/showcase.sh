#!/bin/sh
# Seed a running control room with realistic demo projects.
# Usage: examples/showcase.sh [http://127.0.0.1:7878]
# All company names are fictional. Run against a mock-model server unless you
# mean to spend real tokens.
set -eu
API="${1:-http://127.0.0.1:7878}/api"

post() {
  if [ -n "${CADRE_API_TOKEN:-}" ]; then
    curl -sf -X POST "$API$1" -H 'content-type: application/json' -H 'x-cadre-user: pm-desk' -H "authorization: Bearer $CADRE_API_TOKEN" -d "$2"
  else
    curl -sf -X POST "$API$1" -H 'content-type: application/json' -H 'x-cadre-user: pm-desk' -d "$2"
  fi
}
id() { python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])'; }

# 1. Company coverage: a manager plans one workstream per name.
P=$(post /projects '{"name":"Q4 Coverage — Memory & Storage","goal":"Update models for ten memory and storage names after earnings and flag fair-value changes","budget_usd":250,"max_agents":12,"restricted_names":["Halvorsen Devices","Meridian Optics"]}' | id)
post "/projects/$P/spec" '{"spec":"Coverage Charter — Q4 Memory & Storage\n\n1. Reconcile revenue, gross margin, and non-GAAP EPS against 10-Q/8-K filings before publishing fair-value ranges.\n2. Restricted names (Halvorsen Devices, Meridian Optics) are under wall-cross / NDA review — zero external distribution or web queries.\n3. Any fair-value change >10% requires independent reviewer recomputation and PM sign-off."}' >/dev/null
post "/projects/$P/messages" '{"channel":"managers","body":"Priority order for Monday IC: Arcadia Semiconductor HBM ramp first, then Northwind Memory and Lumen Silicon DRAM contract pricing."}' >/dev/null
post "/projects/$P/tasks" '{"title":"Post-earnings model refresh","kind":"goal","budget_usd":120,"classification":"confidential","goal":"Refresh models and write a one-page note per company:\n- Northwind Memory: FQ1 results vs consensus\n- Cobalt Storage Systems: NAND pricing sensitivity\n- Arcadia Semiconductor: HBM capacity ramp\n- Tidewater Flash: inventory days and gross margin bridge\n- Kestrel Data: hyperscaler capex read-through\n- Lumen Silicon: DRAM contract price outlook\n- Orbis Drives: HDD unit trends\n- Pacific Wafer: capex guide revision\n- Summit Controllers: SSD controller share\n- Sector summary: where the fair-value ranges moved","acceptance":"Each note reconciles revenue, gross margin and EPS to the filing, and states the fair-value range change with its driver."}' >/dev/null
post "/projects/$P/tasks" '{"title":"Fair-value range revision — Arcadia Semiconductor","kind":"analysis","high_stakes":true,"classification":"confidential","budget_usd":15,"goal":"Propose a revised fair-value range using the refreshed model, with the three drivers that moved it.","acceptance":"Range, drivers, and a sensitivity table. Recomputed independently by the reviewer."}' >/dev/null
post "/projects/$P/tasks" '{"title":"Distribute sector summary to the PM list","kind":"action","budget_usd":3,"goal":"Send the sector summary to the portfolio managers distribution list. MOCK:external","acceptance":"Summary delivered."}' >/dev/null
post "/projects/$P/tasks" '{"title":"Channel-check synthesis — expert call notes","kind":"analysis","classification":"restricted","budget_usd":12,"goal":"Synthesize this week'"'"'s expert-call notes on DRAM contract pricing. MOCK:fail-review","acceptance":"Every claim cites a call note; no MNPI leaves the restricted label."}' >/dev/null

# 2. Quant research.
Q=$(post /projects '{"name":"Quant Research — Factor Backtests","goal":"Test three new factor signals across 20 years of US equities","budget_usd":180,"max_agents":8}' | id)
post "/projects/$Q/tasks" '{"title":"Factor signal study","kind":"goal","budget_usd":90,"goal":"Backtest and document:\n- Earnings revision momentum\n- Supply-chain centrality\n- Short-interest crowding\n- Turnover and capacity analysis\n- Write-up for the investment committee","acceptance":"Each study reports IC, turnover, drawdown and capacity, with code that reproduces the numbers."}' >/dev/null
post "/projects/$Q/tasks" '{"title":"Data quality audit — point-in-time fundamentals","kind":"analysis","budget_usd":10,"goal":"Check the fundamentals dataset for look-ahead bias and restatement handling.","acceptance":"List of issues with affected date ranges."}' >/dev/null

# 3. Internal tooling.
T=$(post /projects '{"name":"Internal Tooling — Risk Report Pipeline","goal":"Automate the daily risk report and reconciliation","budget_usd":120,"max_agents":6}' | id)
post "/projects/$T/tasks" '{"title":"Daily risk report automation","kind":"goal","budget_usd":60,"goal":"Build the pipeline pieces:\n- Position loader from the prime broker files\n- Exposure and VaR aggregation\n- Reconciliation against the OMS\n- PDF report renderer","acceptance":"Each component has tests and runs on yesterday'"'"'s files."}' >/dev/null

echo "Seeded projects: $P $Q $T"
