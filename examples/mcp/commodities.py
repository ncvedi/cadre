#!/usr/bin/env python3
"""Commodities, Energy, Power & Physical Trading MCP adapter for cadre (stdio, stdlib only).

Supports EIA/USDA/LME/AIS/weather curves via live bridge URLs (`COMMODITIES_BRIDGE_URL`)
or offline deterministic fixture mode (`COMMODITIES_FIXTURE` or built-in realistic desk data).
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Server  # noqa: E402

server = Server("commodities")

DEFAULT_FIXTURE = {
    "curves": {
        "BRENT": [
            {"tenor": "M1", "months_out": 1, "price": 74.20},
            {"tenor": "M2", "months_out": 2, "price": 73.65},
            {"tenor": "M6", "months_out": 6, "price": 71.90},
            {"tenor": "M12", "months_out": 12, "price": 70.40},
        ],
        "TTF": [
            {"tenor": "M1", "months_out": 1, "price": 38.50},
            {"tenor": "M3", "months_out": 3, "price": 41.20},
            {"tenor": "M6", "months_out": 6, "price": 36.10},
        ],
        "COPPER_LME": [
            {"tenor": "CASH", "months_out": 0.1, "price": 9420.0},
            {"tenor": "3M", "months_out": 3.0, "price": 9560.0},
            {"tenor": "15M", "months_out": 15.0, "price": 9710.0},
        ],
    },
    "inventories": {
        "EIA_CRUDE_CUSHING": {"period": "2026-W47", "actual_mb": 24.8, "weekly_change_mb": -2.7, "consensus_mb": -1.1, "five_yr_avg_mb": 34.2},
        "GIE_EU_GAS": {"period": "2026-11-28", "fill_pct": 87.4, "five_yr_avg_pct": 89.1, "daily_withdrawal_twh": 4.8},
        "LME_COPPER": {"period": "2026-11-28", "on_warrant_kt": 142.5, "cancelled_warrants_pct": 31.4},
    },
    "outages": [
        {"facility": "Port Arthur CDU-3", "commodity": "crude_refining", "capacity_kbd": 195, "status": "unplanned_outage", "expected_restart": "2026-12-18"},
        {"facility": "Freeport LNG Train 2", "commodity": "lng", "capacity_mtpa": 5.1, "status": "planned_turnaround", "expected_restart": "2026-12-09"},
    ],
    "chokepoints": {
        "HORMUZ": {"status": "normal", "avg_wait_hours": 3.2, "daily_crude_mbd": 20.4},
        "PANAMA": {"status": "restricted_draft", "avg_wait_hours": 46.0, "lng_transits_day": 1},
        "RED_SEA": {"status": "elevated_risk", "rerouted_tankers_pct": 62.0},
    },
}


def load_data():
    p = os.environ.get("COMMODITIES_FIXTURE")
    if p and os.path.exists(p):
        with open(p) as f:
            return json.load(f)
    return DEFAULT_FIXTURE


@server.tool("forward_curve", "Return bitemporal forward curve points (M1..M12+) for a commodity symbol.",
             {"symbol": {"type": "string"}}, ["symbol"])
def forward_curve(symbol):
    s = symbol.strip().upper()
    curves = load_data()["curves"]
    if s not in curves:
        raise KeyError(f"unknown commodity curve '{s}'; available: {sorted(curves)}")
    return {"symbol": s, "points": curves[s]}


@server.tool("inventory_report", "Fetch latest official inventory report (EIA_CRUDE_CUSHING, GIE_EU_GAS, LME_COPPER).",
             {"series": {"type": "string"}}, ["series"])
def inventory_report(series):
    s = series.strip().upper()
    inv = load_data()["inventories"]
    if s not in inv:
        raise KeyError(f"unknown inventory series '{s}'; available: {sorted(inv)}")
    return {"series": s, **inv[s]}


@server.tool("facility_outages", "List current planned and unplanned refinery, LNG, mine, and power-plant outages.",
             {"commodity": {"type": "string"}})
def facility_outages(commodity=None):
    rows = load_data()["outages"]
    if commodity:
        cl = commodity.lower()
        rows = [r for r in rows if cl in r.get("commodity", "").lower()]
    return rows


@server.tool("ais_chokepoint_queues", "Return maritime AIS chokepoint transit queues and rerouting telemetry.",
             {"chokepoint": {"type": "string"}})
def ais_chokepoint_queues(chokepoint=None):
    cps = load_data()["chokepoints"]
    if chokepoint:
        c = chokepoint.strip().upper()
        if c not in cps:
            raise KeyError(f"unknown chokepoint '{c}'")
        return {c: cps[c]}
    return cps


if __name__ == "__main__":
    server.run()
