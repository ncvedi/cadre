#!/usr/bin/env python3
"""Crypto, Digital Assets & DeFi MCP adapter for cadre (stdio, stdlib only)."""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Server  # noqa: E402

server = Server("crypto_onchain")

DEFAULT_FIXTURE = {
    "perps": {
        "BTC-PERP": {"spot_price": 94200.0, "perp_price": 94340.0, "funding_rate_8h": 0.00018, "open_interest_usd": 18_400_000_000},
        "ETH-PERP": {"spot_price": 3620.0, "perp_price": 3626.5, "funding_rate_8h": 0.00014, "open_interest_usd": 9_100_000_000},
    },
    "unlocks": [
        {"token": "PROTO", "unlock_date": "2026-12-15", "pct_circulating": 11.4, "recipient": "investors_and_team", "usd_est": 148_000_000},
        {"token": "L2NET", "unlock_date": "2027-01-01", "pct_circulating": 4.2, "recipient": "ecosystem_treasury", "usd_est": 62_000_000},
    ],
    "governance": {
        "PIP-42": {
            "protocol": "ProtoDEX",
            "prev_text": "Protocol fee switch is disabled (0 bps). Proxy admin timelock is 7 days with 5-of-9 multisig.",
            "new_text": "Enable protocol fee switch (15 bps to treasury), reduce proxy upgrade timelock to 24 hours, and allow mint authority on governance vote.",
        }
    },
}


def load_data():
    p = os.environ.get("CRYPTO_FIXTURE")
    if p and os.path.exists(p):
        with open(p) as f:
            return json.load(f)
    return DEFAULT_FIXTURE


@server.tool("funding_and_basis", "Fetch spot/perp price, 8h funding rate, and open interest.",
             {"symbol": {"type": "string"}}, ["symbol"])
def funding_and_basis(symbol):
    s = symbol.strip().upper()
    perps = load_data()["perps"]
    if s not in perps:
        raise KeyError(f"unknown perp symbol '{s}'")
    return {"symbol": s, **perps[s]}


@server.tool("token_unlocks", "List upcoming bitemporal token cliff/linear unlocks.",
             {"token": {"type": "string"}})
def token_unlocks(token=None):
    rows = load_data()["unlocks"]
    if token:
        rows = [r for r in rows if r["token"].upper() == token.strip().upper()]
    return rows


@server.tool("governance_proposal", "Fetch previous and proposed governance/contract text for redlining.",
             {"proposal_id": {"type": "string"}}, ["proposal_id"])
def governance_proposal(proposal_id):
    g = load_data()["governance"]
    if proposal_id not in g:
        raise KeyError(f"unknown proposal '{proposal_id}'")
    return {"proposal_id": proposal_id, **g[proposal_id]}


if __name__ == "__main__":
    server.run()
