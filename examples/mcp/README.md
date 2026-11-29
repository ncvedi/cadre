# Turnkey MCP adapter pack

Reference MCP servers (stdio, newline-delimited JSON-RPC) that plug firm data into cadre's tool gateway. Each is a single dependency-free Python file built on `mcp_stdio.py`; optional backends import their vendor client only when configured.

| Server | Tools | Backends |
| --- | --- | --- |
| `market_data.py` | `quote`, `daily_bars`, `fundamentals` | Polygon (`POLYGON_API_KEY`), FMP (`FMP_API_KEY`), a FactSet/Bloomberg HTTP bridge (`MARKET_BRIDGE_URL`), offline fixture (`MARKET_FIXTURE`) |
| `warehouse.py` | `list_tables`, `describe`, `query` (read-only SELECT/WITH, row-capped) | SQLite (`WAREHOUSE_SQLITE`), DuckDB, Snowflake, BigQuery |
| `prime_broker.py` | `list_files`, `positions`, `cash`, `margin` | PB drop directory of CSVs (`PB_DROP_DIR`) |

Enable them with `CADRE_MCP_CONFIG=examples/mcp/mcp.example.json` and grant roles a wildcard such as `mcp__warehouse__*` in `CADRE_ROLES`. Every call passes through the gateway like a built-in tool: role allow-lists, the restricted-list screen, labels (`label`), taint (`untrusted`), approval holds (`external`), the point-in-time fence (MCP tools are refused to backtest tasks) and the audit log.

The warehouse statement check is a guard rail. The security boundary is the database role you give the server: make it read-only and scoped to the tables research needs.
