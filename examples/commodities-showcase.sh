#!/usr/bin/env bash
# Seed a Commodities & Physical Trading desk against a running `cadre serve` instance (0 tokens).
set -euo pipefail
BASE="${1:-http://127.0.0.1:7878}"

echo "==> Creating Commodities & Energy project"
PROJ=$(curl -fsS -X POST "$BASE/api/projects" -H 'content-type: application/json' \
  -d '{"name":"Global Energy & Physical S&D Desk","goal":"Maintain verified oil/gas S&D balances, forward curve structure, crack spreads, and SPAN liquidity stress","budget_usd":75}' \
  | python3 -c 'import sys,json; print(json.load(sys.stdin)["id"])')

echo "==> Enabling commodities vertical pack on $PROJ"
curl -fsS -X POST "$BASE/api/projects/$PROJ/packs" -H 'content-type: application/json' \
  -d '{"pack_id":"commodities","config":{"span_mode":"cme"}}' >/dev/null

echo "==> Verifying Global Crude S&D balance conservation"
curl -fsS -X POST "$BASE/api/tools/multi-asset/sd_balance" -H 'content-type: application/json' \
  -d '{"balance":{"commodity":"Crude","period":"2026-Q4","unit":"mb/d","opening_stocks":2750,"production":102.4,"imports":42.0,"demand":103.8,"exports":42.0,"reported_closing_stocks":2748.6}}'

echo ""
echo "==> Computing physical-vs-paper recon & SPAN variation-margin squeeze"
curl -fsS -X POST "$BASE/api/tools/multi-asset/physical_paper_recon" -H 'content-type: application/json' \
  -d '{"commodity":"Brent","physical_net_units":500000,"paper_hedge_units":-500000,"unit_price":76.0,"span_rate":0.12,"spike_move_pct":0.25,"spec_limit_units":600000,"days_to_fnd":4}'
echo ""
