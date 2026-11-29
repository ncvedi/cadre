#!/usr/bin/env python3
"""Market and fundamental data adapter for cadre (MCP over stdio).

Backends, chosen by environment (first match wins):
  POLYGON_API_KEY      Polygon.io (quotes, daily bars, ticker details)
  FMP_API_KEY          Financial Modeling Prep (quotes, bars, fundamentals)
  MARKET_BRIDGE_URL    a firm-run HTTP bridge to FactSet/Bloomberg that answers
                       GET {url}/quote/{ticker}, /bars/{ticker}?start=&end=, /fundamentals/{ticker}
  MARKET_FIXTURE       a JSON file {"quotes": {...}, "bars": {...}, "fundamentals": {...}} for offline runs

Tool arguments leave the firm when an outside vendor is used, so declare this
server with "external": false only for the bridge or fixture backends; cadre
screens egress-tool arguments against the restricted list either way.

cadre config:
  {"name": "market", "command": "python3", "args": ["examples/mcp/market_data.py"], "label": "public"}
"""

import json
import os
import sys
import urllib.parse
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Server  # noqa: E402

server = Server("market_data")


def http_json(url):
    req = urllib.request.Request(url, headers={"User-Agent": "cadre-mcp-market/0.1"})
    with urllib.request.urlopen(req, timeout=20) as r:
        return json.loads(r.read().decode())


def backend():
    if os.environ.get("POLYGON_API_KEY"):
        return "polygon"
    if os.environ.get("FMP_API_KEY"):
        return "fmp"
    if os.environ.get("MARKET_BRIDGE_URL"):
        return "bridge"
    if os.environ.get("MARKET_FIXTURE"):
        return "fixture"
    raise RuntimeError("no market data backend: set POLYGON_API_KEY, FMP_API_KEY, MARKET_BRIDGE_URL or MARKET_FIXTURE")


def fixture():
    with open(os.environ["MARKET_FIXTURE"]) as f:
        return json.load(f)


def clean(t):
    t = t.strip().upper()
    if not t.replace(".", "").replace("-", "").isalnum() or len(t) > 12:
        raise ValueError("invalid ticker")
    return t


@server.tool("quote", "Latest price and volume for a ticker.", {"ticker": {"type": "string"}}, ["ticker"])
def quote(ticker):
    t, b = clean(ticker), backend()
    if b == "polygon":
        v = http_json(f"https://api.polygon.io/v2/aggs/ticker/{t}/prev?apiKey={os.environ['POLYGON_API_KEY']}")
        r = (v.get("results") or [{}])[0]
        return {"ticker": t, "price": r.get("c"), "volume": r.get("v"), "as_of_ms": r.get("t"), "source": "polygon"}
    if b == "fmp":
        v = http_json(f"https://financialmodelingprep.com/api/v3/quote/{t}?apikey={os.environ['FMP_API_KEY']}")
        r = v[0] if v else {}
        return {"ticker": t, "price": r.get("price"), "volume": r.get("volume"), "source": "fmp"}
    if b == "bridge":
        return http_json(f"{os.environ['MARKET_BRIDGE_URL'].rstrip('/')}/quote/{t}")
    q = fixture().get("quotes", {}).get(t)
    if q is None:
        raise KeyError(f"no quote for {t} in the fixture")
    return {"ticker": t, **q, "source": "fixture"}


@server.tool("daily_bars", "Daily OHLCV bars between two dates (YYYY-MM-DD).",
             {"ticker": {"type": "string"}, "start": {"type": "string"}, "end": {"type": "string"}}, ["ticker", "start", "end"])
def daily_bars(ticker, start, end):
    t, b = clean(ticker), backend()
    if b == "polygon":
        v = http_json(f"https://api.polygon.io/v2/aggs/ticker/{t}/range/1/day/{start}/{end}?adjusted=true&limit=5000&apiKey={os.environ['POLYGON_API_KEY']}")
        return [{"t": r["t"], "o": r["o"], "h": r["h"], "l": r["l"], "c": r["c"], "v": r["v"]} for r in v.get("results", [])]
    if b == "fmp":
        v = http_json(f"https://financialmodelingprep.com/api/v3/historical-price-full/{t}?from={start}&to={end}&apikey={os.environ['FMP_API_KEY']}")
        return v.get("historical", [])
    if b == "bridge":
        q = urllib.parse.urlencode({"start": start, "end": end})
        return http_json(f"{os.environ['MARKET_BRIDGE_URL'].rstrip('/')}/bars/{t}?{q}")
    bars = fixture().get("bars", {}).get(t, [])
    return [x for x in bars if start <= x.get("date", "") <= end]


@server.tool("fundamentals", "Key fundamentals (market cap, shares outstanding, sector, latest annual figures).",
             {"ticker": {"type": "string"}}, ["ticker"])
def fundamentals(ticker):
    t, b = clean(ticker), backend()
    if b == "polygon":
        v = http_json(f"https://api.polygon.io/v3/reference/tickers/{t}?apiKey={os.environ['POLYGON_API_KEY']}")
        r = v.get("results", {})
        return {"ticker": t, "name": r.get("name"), "market_cap": r.get("market_cap"),
                "shares_outstanding": r.get("share_class_shares_outstanding"), "sic": r.get("sic_description")}
    if b == "fmp":
        v = http_json(f"https://financialmodelingprep.com/api/v3/profile/{t}?apikey={os.environ['FMP_API_KEY']}")
        return v[0] if v else {}
    if b == "bridge":
        return http_json(f"{os.environ['MARKET_BRIDGE_URL'].rstrip('/')}/fundamentals/{t}")
    f = fixture().get("fundamentals", {}).get(t)
    if f is None:
        raise KeyError(f"no fundamentals for {t} in the fixture")
    return {"ticker": t, **f}


if __name__ == "__main__":
    server.run()
