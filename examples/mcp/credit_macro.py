#!/usr/bin/env python3
"""Credit, Distressed, Rates & Global Macro MCP adapter for cadre (stdio, stdlib only)."""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Server  # noqa: E402

server = Server("credit_macro")

DEFAULT_FIXTURE = {
    "vintage_macro": {
        "CPI_YOY": [
            {"period": "2026-09", "value": 2.8, "valid_at": "2026-10-13T12:30:00Z", "vintage": "initial"},
            {"period": "2026-10", "value": 2.9, "valid_at": "2026-11-12T13:30:00Z", "vintage": "initial"},
        ],
        "NFP_K": [
            {"period": "2026-10", "value": 165.0, "valid_at": "2026-11-06T13:30:00Z", "vintage": "initial"},
        ],
    },
    "central_bank": {
        "FOMC_PREV": "Inflation remains elevated. The Committee judges that further tightening may be appropriate until inflation moves sustainably toward 2 percent.",
        "FOMC_CURR": "Inflation is cooling gradually and risks are roughly in balance. The Committee will remain patient while monitoring downside risks to employment.",
    },
    "indentures": {
        "APEX_2029_1L": {
            "issuer": "Apex Industrial Holdings",
            "tranches": [
                {"name": "1L Revolving Credit", "seniority_rank": 1, "face_value": 200.0},
                {"name": "1L Term Loan B", "seniority_rank": 1, "face_value": 800.0},
                {"name": "2L Senior Secured Notes", "seniority_rank": 2, "face_value": 450.0},
                {"name": "Senior Unsecured Notes", "seniority_rank": 3, "face_value": 350.0},
            ],
            "excerpt": "Section 6.04 permits Investments in any Unrestricted Subsidiary up to the Greater of $150M and 50% of EBITDA. Section 9.04 allows Open Market Purchase of Term Loans without pro-rata sharing.",
        }
    },
}


def load_data():
    p = os.environ.get("CREDIT_MACRO_FIXTURE")
    if p and os.path.exists(p):
        with open(p) as f:
            return json.load(f)
    return DEFAULT_FIXTURE


@server.tool("vintage_series", "Point-in-time ALFRED/macro vintage series without revision look-ahead.",
             {"series": {"type": "string"}}, ["series"])
def vintage_series(series):
    s = series.strip().upper()
    data = load_data()["vintage_macro"]
    if s not in data:
        raise KeyError(f"unknown macro series '{s}'")
    return {"series": s, "observations": data[s]}


@server.tool("central_bank_statement", "Fetch stored central bank statement text (e.g. FOMC_PREV, FOMC_CURR).",
             {"key": {"type": "string"}}, ["key"])
def central_bank_statement(key):
    k = key.strip().upper()
    cb = load_data()["central_bank"]
    if k not in cb:
        raise KeyError(f"unknown statement '{k}'")
    return {"key": k, "text": cb[k]}


@server.tool("covenant_excerpt", "Fetch capital structure tranches and key covenant excerpts for an issuer/facility.",
             {"facility": {"type": "string"}}, ["facility"])
def covenant_excerpt(facility):
    f = facility.strip().upper()
    ind = load_data()["indentures"]
    if f not in ind:
        raise KeyError(f"unknown facility '{f}'")
    return {"facility": f, **ind[f]}


if __name__ == "__main__":
    server.run()
