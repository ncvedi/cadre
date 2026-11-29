#!/usr/bin/env bash
# Seed a Credit & Distressed LME desk against a running `cadre serve` instance (0 tokens).
set -euo pipefail
BASE="${1:-http://127.0.0.1:7878}"

echo "==> Creating Credit & Distressed project"
PROJ=$(curl -fsS -X POST "$BASE/api/projects" -H 'content-type: application/json' \
  -d '{"name":"Distressed & Special Situations Credit","goal":"Screen indentures for LME loopholes, compute EV recovery waterfalls, and enforce private-side wall crossings","budget_usd":75}' \
  | python3 -c 'import sys,json; print(json.load(sys.stdin)["id"])')

echo "==> Enabling credit vertical pack on $PROJ"
curl -fsS -X POST "$BASE/api/projects/$PROJ/packs" -H 'content-type: application/json' \
  -d '{"pack_id":"credit"}' >/dev/null

echo "==> Scanning credit agreement for LME traps"
curl -fsS -X POST "$BASE/api/tools/multi-asset/covenant_scan" -H 'content-type: application/json' \
  -d '{"agreement_text":"Borrower may transfer IP to an Unrestricted Subsidiary and complete an Open Market Purchase without pro-rata sharing."}'

echo ""
echo "==> Computing capital-structure EV recovery waterfall"
curl -fsS -X POST "$BASE/api/tools/multi-asset/recovery_waterfall" -H 'content-type: application/json' \
  -d '{"enterprise_value":1150,"tranches":[{"name":"1L Term Loan","seniority_rank":1,"face_value":800},{"name":"2L Notes","seniority_rank":2,"face_value":500},{"name":"Unsecured","seniority_rank":3,"face_value":300}]}'
echo ""
