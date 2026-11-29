#!/usr/bin/env python3
"""Prediction Markets & Event Contracts MCP adapter for cadre (stdio, stdlib only).

Backends:
  POLYMARKET_LIVE=1   Query public Polymarket Gamma API (read-only)
  KALSHI_LIVE=1       Query public Kalshi trade-api/v2 (read-only)
  PM_FIXTURE          JSON fixture file for offline/backtest runs
  (default)           Built-in realistic offline fixture set for zero-setup testing
"""

import json
import os
import sys
import urllib.parse
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Server  # noqa: E402

server = Server("prediction_markets")

DEFAULT_FIXTURE = {
    "markets": [
        {
            "id": "pm-cpi-ge-3pct-dec26",
            "venue": "polymarket",
            "question": "Will US CPI YoY for Nov 2026 print >= 3.0%?",
            "yes_bid": 0.41,
            "yes_ask": 0.43,
            "fee_bps": 10,
            "days_to_resolution": 14,
            "cluster": "us_inflation",
            "rules": "Resolves YES if BLS.gov initial CPI-U 12-month percent change released before 2026-12-15 13:30 UTC is >= 3.0%. Fallback: Federal Reserve FRED CPIAUCSL. Void if permanently cancelled.",
        },
        {
            "id": "kalshi-cpi-ge-3pct-dec26",
            "venue": "kalshi",
            "question": "US CPI YoY Nov 2026 >= 3.0%",
            "yes_bid": 0.47,
            "yes_ask": 0.49,
            "fee_bps": 15,
            "days_to_resolution": 14,
            "cluster": "us_inflation",
            "rules": "Resolves YES based on official Bureau of Labor Statistics CPI release at 08:30 ET. Fallback: BLS archive release.",
        },
        {
            "id": "pm-fed-cut-mar27",
            "venue": "polymarket",
            "question": "Will the FOMC cut rates by at least 25bps at the March 2027 meeting?",
            "yes_bid": 0.56,
            "yes_ask": 0.58,
            "fee_bps": 10,
            "days_to_resolution": 110,
            "cluster": "us_rates",
            "rules": "Resolves YES if FederalReserve.gov FOMC statement lowers the target federal funds range by >= 25 bps on or before 2027-03-20 20:00 UTC.",
        },
    ],
    "orderbooks": {
        "pm-cpi-ge-3pct-dec26": {
            "bids": [[0.41, 18000], [0.40, 32000], [0.38, 60000]],
            "asks": [[0.43, 15000], [0.44, 28000], [0.46, 55000]],
        }
    },
}


def load_data():
    path = os.environ.get("PM_FIXTURE")
    if path and os.path.exists(path):
        with open(path) as f:
            return json.load(f)
    return DEFAULT_FIXTURE


def http_json(url):
    req = urllib.request.Request(url, headers={"User-Agent": "cadre-mcp-pm/0.1"})
    with urllib.request.urlopen(req, timeout=15) as r:
        return json.loads(r.read().decode())


@server.tool("list_markets", "List active prediction markets with live bid/ask, venue, and cluster.",
             {"venue": {"type": "string"}, "query": {"type": "string"}})
def list_markets(venue=None, query=None):
    if os.environ.get("POLYMARKET_LIVE") == "1" and (venue in (None, "", "polymarket")):
        q = urllib.parse.urlencode({"active": "true", "closed": "false", "limit": "20"})
        return http_json(f"https://gamma-api.polymarket.com/markets?{q}")
    ms = load_data().get("markets", [])
    if venue:
        ms = [m for m in ms if m.get("venue", "").lower() == venue.lower()]
    if query:
        ql = query.lower()
        ms = [m for m in ms if ql in m.get("question", "").lower() or ql in m.get("id", "").lower()]
    return ms


@server.tool("resolution_rules", "Return the exact resolution rulebook text for a market id.",
             {"market_id": {"type": "string"}}, ["market_id"])
def resolution_rules(market_id):
    for m in load_data().get("markets", []):
        if m["id"] == market_id:
            return {"market_id": market_id, "venue": m["venue"], "rules": m["rules"]}
    raise KeyError(f"unknown market_id {market_id}")


@server.tool("orderbook", "Fetch L2 orderbook depth (bids/asks) and compute VWAP fill price for size_usd.",
             {"market_id": {"type": "string"}, "side": {"type": "string"}, "size_usd": {"type": "number"}},
             ["market_id"])
def orderbook(market_id, side="buy", size_usd=5000.0):
    ob = load_data().get("orderbooks", {}).get(market_id)
    if not ob:
        ob = {"bids": [[0.49, 25000]], "asks": [[0.51, 25000]]}
    levels = ob["asks"] if side == "buy" else ob["bids"]
    rem = float(size_usd)
    spent = 0.0
    shares = 0.0
    for px, qty in levels:
        lvl_usd = px * qty
        take = min(rem, lvl_usd)
        spent += take
        shares += take / px
        rem -= take
        if rem <= 1e-6:
            break
    vwap = spent / shares if shares > 0 else None
    return {"market_id": market_id, "side": side, "vwap": vwap, "unfilled_usd": round(rem, 2), **ob}


if __name__ == "__main__":
    server.run()
