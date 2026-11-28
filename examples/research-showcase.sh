#!/bin/sh
# Seed a running control room with a research desk: an entity graph, a thesis
# with kill criteria, metric observations (one breaching), a trigger, a book
# with positions, and an analysis task the mock model completes with verified
# claims. All company names and figures are fictional.
# Usage: examples/research-showcase.sh [http://127.0.0.1:7878]
set -eu
API="${1:-http://127.0.0.1:7878}/api"
H='content-type: application/json'
post() {
  if [ -n "${CADRE_API_TOKEN:-}" ]; then
    curl -sf -X POST "$API$1" -H "$H" -H 'x-cadre-user: research-desk' -H "authorization: Bearer $CADRE_API_TOKEN" -d "$2"
  else
    curl -sf -X POST "$API$1" -H "$H" -H 'x-cadre-user: research-desk' -d "$2"
  fi
}
id() { python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])'; }

P=$(post /projects '{"name":"AI Buildout — Compute & Power","goal":"Track the compute-to-power bottleneck chain and the theses built on it","budget_usd":300,"max_agents":10}' | id)

# Entity graph: a fictional supply chain from model labs to the grid.
for e in \
  '{"kind":"lab","name":"Frontier Lab One","aliases":["FL1"]}' \
  '{"kind":"issuer","name":"Arcadia Semiconductor","ticker":"ARCS","aliases":["Arcadia"]}' \
  '{"kind":"issuer","name":"Northwind Memory","ticker":"NWMM","aliases":["Northwind"]}' \
  '{"kind":"issuer","name":"Helios Foundry","ticker":"HLFD","aliases":["Helios"]}' \
  '{"kind":"issuer","name":"Granite Power","ticker":"GRPW"}' \
  '{"kind":"facility","name":"Mesa Campus 1"}'; do
  post /entities "$e" >/dev/null
done
post /edges '{"src":"Helios Foundry","dst":"Arcadia Semiconductor","kind":"supplies","weight":0.6}' >/dev/null
post /edges '{"src":"Northwind Memory","dst":"Arcadia Semiconductor","kind":"supplies","weight":0.35}' >/dev/null
post /edges '{"src":"Arcadia Semiconductor","dst":"Frontier Lab One","kind":"supplies"}' >/dev/null
post /edges '{"src":"Mesa Campus 1","dst":"Granite Power","kind":"powered_by","weight":800}' >/dev/null
post /edges '{"src":"Frontier Lab One","dst":"Mesa Campus 1","kind":"operates"}' >/dev/null

# Metric history, then the thesis that watches it.
post /metrics '{"entity":"NWMM","metric":"hbm_price_yoy","period_end":"2026-03-31","value":0.31,"unit":"ratio"}' >/dev/null
post /metrics '{"entity":"NWMM","metric":"hbm_price_yoy","period_end":"2026-06-30","value":0.18,"unit":"ratio"}' >/dev/null
post /metrics '{"entity":"GRPW","metric":"contracted_mw","period_end":"2026-06-30","value":2400,"unit":"MW"}' >/dev/null
post "/projects/$P/theses" '{"title":"HBM stays the binding constraint","statement":"HBM supply, not GPU dies, limits accelerator shipments through 2027, keeping memory pricing strong.","mechanism":"Advanced packaging and HBM stacking capacity lag accelerator demand by 4-6 quarters.","positions":["NWMM long","ARCS long"],"premortem":"A capex pause at two hyperscalers frees HBM supply and prices roll over within two quarters.","confidence":0.7,"criteria":[{"kind":"kill","description":"HBM prices fall year over year","entity":"NWMM","metric":"hbm_price_yoy","op":"<","threshold":0,"warn_margin":0.1},{"kind":"kpi","description":"HBM price growth above 15%","entity":"NWMM","metric":"hbm_price_yoy","op":"<","threshold":0.15}]}' >/dev/null
post "/projects/$P/theses" '{"title":"Power is the 2027 bottleneck","statement":"Grid interconnection, not chips, gates AI campus energization in 2027.","positions":["GRPW long"],"confidence":0.6,"criteria":[{"kind":"kill","description":"Contracted capacity stalls below 2,000 MW","entity":"GRPW","metric":"contracted_mw","op":"<","threshold":2000}]}' >/dev/null
# The newest observation trips the HBM kill criterion: the thesis goes at risk and a review task opens.
post /metrics '{"entity":"NWMM","metric":"hbm_price_yoy","period_end":"2026-09-30","value":-0.02,"unit":"ratio"}' >/dev/null

# Coverage: any filing by a covered name opens a delta task.
post "/projects/$P/triggers" '{"name":"Filing delta","signal_kind":"filing","filter":{"tickers":["ARCS","NWMM","HLFD","GRPW"]},"template":{"title":"{{payload.form}} delta: {{entity}}","goal":"Read {{payload.url}}, record every changed figure as a claim, and attach evidence to the affected theses. MOCK:research","kind":"analysis","budget_usd":4},"cooldown_secs":3600}' >/dev/null
post /signals '{"kind":"filing","entity":"ARCS","payload":{"form":"10-Q","url":"https://example.com/arcs-10q"},"source":"edgar-rss"}' >/dev/null

# The book.
post /books '{"name":"main","nav":250000000,"settings":{"max_gross_leverage":2.5,"max_position_pct":0.25,"max_theme_pct":1.2}}' >/dev/null
post /books/main/positions '[
 {"instrument":"NWMM","quantity":900000,"price":120,"beta":1.5,"adv":4000000,"themes":["memory","ai_compute"]},
 {"instrument":"ARCS","quantity":250000,"price":410,"beta":1.6,"adv":1500000,"themes":["ai_compute"]},
 {"instrument":"GRPW","quantity":600000,"price":95,"beta":1.1,"adv":2500000,"themes":["power","datacenter"]},
 {"instrument":"HLFD","quantity":-300000,"price":150,"beta":1.3,"adv":3000000,"themes":["ai_compute"]},
 {"instrument":"ARCS 350P","quantity":4000,"price":12,"multiplier":100,"option_type":"put","underlying_price":410,"delta":-0.25,"gamma":0.004,"vega":0.6,"themes":["ai_compute"]}
]' >/dev/null

echo "Seeded research project $P"
