#!/usr/bin/env python3
"""Read-only internal warehouse adapter for cadre (MCP over stdio).

Backends, chosen by environment:
  WAREHOUSE_SQLITE=/path/to/file.db        built in (sqlite3)
  WAREHOUSE_DUCKDB=/path/to/file.duckdb    needs `pip install duckdb`
  SNOWFLAKE_ACCOUNT / SNOWFLAKE_USER / SNOWFLAKE_PASSWORD / SNOWFLAKE_WAREHOUSE / SNOWFLAKE_DATABASE
                                           needs `pip install snowflake-connector-python`
  BIGQUERY_PROJECT=my-project              needs `pip install google-cloud-bigquery` and ADC credentials

Only single SELECT / WITH statements run; results are capped at WAREHOUSE_MAX_ROWS
(default 500). Give the server the narrowest database role you can: the
statement check here is a guard rail, not the security boundary.

cadre config:
  {"name": "warehouse", "command": "python3", "args": ["examples/mcp/warehouse.py"], "label": "confidential"}
"""

import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_stdio import Server  # noqa: E402

MAX_ROWS = int(os.environ.get("WAREHOUSE_MAX_ROWS", "500"))
server = Server("warehouse")


def connect():
    if os.environ.get("WAREHOUSE_SQLITE"):
        import sqlite3
        uri = "file:" + os.environ["WAREHOUSE_SQLITE"] + "?mode=ro"
        return "sqlite", sqlite3.connect(uri, uri=True)
    if os.environ.get("WAREHOUSE_DUCKDB"):
        import duckdb
        return "duckdb", duckdb.connect(os.environ["WAREHOUSE_DUCKDB"], read_only=True)
    if os.environ.get("SNOWFLAKE_ACCOUNT"):
        import snowflake.connector
        return "snowflake", snowflake.connector.connect(
            account=os.environ["SNOWFLAKE_ACCOUNT"], user=os.environ["SNOWFLAKE_USER"],
            password=os.environ.get("SNOWFLAKE_PASSWORD"), warehouse=os.environ.get("SNOWFLAKE_WAREHOUSE"),
            database=os.environ.get("SNOWFLAKE_DATABASE"), schema=os.environ.get("SNOWFLAKE_SCHEMA"))
    if os.environ.get("BIGQUERY_PROJECT"):
        from google.cloud import bigquery
        return "bigquery", bigquery.Client(project=os.environ["BIGQUERY_PROJECT"])
    raise RuntimeError("no warehouse configured: set WAREHOUSE_SQLITE, WAREHOUSE_DUCKDB, SNOWFLAKE_ACCOUNT or BIGQUERY_PROJECT")


KIND, CONN = None, None


def conn():
    global KIND, CONN
    if CONN is None:
        KIND, CONN = connect()
    return KIND, CONN


FORBIDDEN = re.compile(r"\b(insert|update|delete|merge|drop|alter|create|truncate|grant|revoke|copy|attach|pragma|call|exec)\b", re.I)


def check_sql(sql):
    s = sql.strip().rstrip(";")
    if ";" in s:
        raise ValueError("one statement at a time")
    if not re.match(r"^\s*(select|with)\b", s, re.I):
        raise ValueError("only SELECT or WITH queries are allowed")
    if FORBIDDEN.search(re.sub(r"'[^']*'", "''", s)):
        raise ValueError("the query contains a write or DDL keyword")
    return s


def run(sql, params=None):
    kind, c = conn()
    if kind == "bigquery":
        rows = list(c.query(sql).result(max_results=MAX_ROWS + 1))
        cols = list(rows[0].keys()) if rows else []
        data = [list(r.values()) for r in rows]
    else:
        cur = c.cursor()
        cur.execute(sql, params or [])
        cols = [d[0] for d in cur.description or []]
        data = cur.fetchmany(MAX_ROWS + 1)
    truncated = len(data) > MAX_ROWS
    return {"columns": cols, "rows": [list(r) for r in data[:MAX_ROWS]], "truncated": truncated}


@server.tool("list_tables", "List tables (and views) in the warehouse.")
def list_tables():
    kind, _ = conn()
    if kind == "sqlite":
        return run("SELECT name, type FROM sqlite_master WHERE type IN ('table','view') ORDER BY name")
    if kind == "bigquery":
        raise ValueError("on BigQuery, query INFORMATION_SCHEMA.TABLES for a dataset")
    return run("SELECT table_name, table_type FROM information_schema.tables ORDER BY 1")


@server.tool("describe", "Columns and types of one table.", {"table": {"type": "string"}}, ["table"])
def describe(table):
    if not re.match(r"^[A-Za-z_][A-Za-z0-9_.]*$", table):
        raise ValueError("invalid table name")
    kind, _ = conn()
    if kind == "sqlite":
        return run(f"SELECT name, type FROM pragma_table_info('{table}')")
    return run("SELECT column_name, data_type FROM information_schema.columns WHERE table_name = ? ORDER BY ordinal_position", [table.split(".")[-1]])


@server.tool("query", f"Run one read-only SELECT/WITH query; at most {MAX_ROWS} rows come back.",
             {"sql": {"type": "string"}}, ["sql"])
def query(sql):
    return run(check_sql(sql))


if __name__ == "__main__":
    server.run()
