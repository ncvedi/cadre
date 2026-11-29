#!/usr/bin/env bash
# Seed a Prediction Markets desk against a running `cadre serve` instance (0 tokens).
set -euo pipefail
BASE="${1:-http://127.0.0.1:7878}"

echo "==> Creating Prediction Markets project"
PROJ=$(curl -fsS -X POST "$BASE/api/projects" -H 'content-type: application/json' \
  -d '{"name":"Prediction Markets Desk","goal":"Continuously audit resolution rules, calibrate CLV ensembles, and size correlated binary books","budget_usd":50}' \
  | python3 -c 'import sys,json; print(json.load(sys.stdin)["id"])')

echo "==> Enabling prediction-markets vertical pack on $PROJ"
curl -fsS -X POST "$BASE/api/projects/$PROJ/packs" -H 'content-type: application/json' \
  -d '{"pack_id":"prediction-markets","config":{"kelly_multiplier":0.5,"max_ambiguity_score":20}}' >/dev/null

echo "==> Running rule_lawyer forensics"
curl -fsS -X POST "$BASE/api/tools/multi-asset/rule_audit" -H 'content-type: application/json' \
  -d '{"rule_text":"Resolves YES if BLS.gov initial CPI YoY >= 3.0% released before 13:30 UTC. Fallback: FRED CPIAUCSL."}'

echo ""
echo "==> Running combinatorial arbitrage & fractional Kelly sizing"
curl -fsS -X POST "$BASE/api/tools/multi-asset/kelly_sizing" -H 'content-type: application/json' \
  -d '{"bankroll_usd":250000,"kelly_multiplier":0.5,"max_cluster_fraction":0.15,"bets":[{"market_id":"pm-cpi-ge-3pct-dec26","model_prob":0.58,"prob_p10":0.50,"prob_p90":0.66,"market_ask":0.43,"fee_bps":10,"days_to_resolution":14,"cluster":"us_inflation","ambiguity_score":5}]}'
echo ""
