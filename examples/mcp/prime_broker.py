#!/usr/bin/env python3
"""Prime-broker drop-file adapter for cadre (MCP over stdio).

Reads the CSV files a prime broker drops each morning into PB_DROP_DIR:
  positions_YYYYMMDD.csv  account,instrument,quantity,price,market_value,currency
  cash_YYYYMMDD.csv       account,currency,balance
  margin_YYYYMMDD.csv     account,requirement,equity,excess

The newest file of each kind is used unless a date is given. Read-only.

cadre config:
  {"name": "pb", "command": "python3", "args": ["examples/mcp/prime_broker.py"], "label": "confidential"}
Pair with `cadre recon` to reconcile the drop against cadre's book.
"""

import csv
import glob
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Server  # noqa: E402

server = Server("prime_broker")
DROP = os.environ.get("PB_DROP_DIR", ".")


def newest(kind, date=None):
    files = sorted(glob.glob(os.path.join(DROP, f"{kind}_*.csv")))
    if date:
        files = [f for f in files if re.search(re.escape(date.replace("-", "")), f)]
    if not files:
        raise FileNotFoundError(f"no {kind} file in {DROP}" + (f" for {date}" if date else ""))
    return files[-1]


def rows(path, account=None):
    with open(path, newline="") as f:
        out = [dict(r) for r in csv.DictReader(f)]
    if account:
        out = [r for r in out if r.get("account") == account]
    return out


@server.tool("list_files", "List the drop files available.")
def list_files():
    return sorted(os.path.basename(f) for f in glob.glob(os.path.join(DROP, "*.csv")))


@server.tool("positions", "Positions from the newest (or a given date's) positions file.",
             {"account": {"type": "string"}, "date": {"type": "string", "description": "YYYY-MM-DD"}})
def positions(account=None, date=None):
    p = newest("positions", date)
    return {"file": os.path.basename(p), "positions": rows(p, account)}


@server.tool("cash", "Cash balances by account and currency.",
             {"account": {"type": "string"}, "date": {"type": "string"}})
def cash(account=None, date=None):
    p = newest("cash", date)
    return {"file": os.path.basename(p), "cash": rows(p, account)}


@server.tool("margin", "Margin requirement, equity and excess by account.",
             {"account": {"type": "string"}, "date": {"type": "string"}})
def margin(account=None, date=None):
    p = newest("margin", date)
    return {"file": os.path.basename(p), "margin": rows(p, account)}


if __name__ == "__main__":
    server.run()
