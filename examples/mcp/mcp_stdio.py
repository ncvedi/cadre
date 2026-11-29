"""Minimal MCP server over stdio (newline-delimited JSON-RPC 2.0), stdlib only.

Each adapter registers tools with `@server.tool(name, description, schema)` and
calls `server.run()`. Tool functions return a string or a JSON-serialisable
value; raising an exception returns an MCP error result (isError: true), so
the agent sees the message and can correct itself.
"""

import json
import sys
import traceback

PROTOCOL_VERSION = "2025-06-18"


class Server:
    def __init__(self, name, version="0.1.0"):
        self.name = name
        self.version = version
        self.tools = {}

    def tool(self, name, description, properties=None, required=None):
        schema = {"type": "object", "properties": properties or {}, "required": required or []}

        def wrap(fn):
            self.tools[name] = (description, schema, fn)
            return fn

        return wrap

    def _reply(self, id_, result=None, error=None):
        msg = {"jsonrpc": "2.0", "id": id_}
        if error is not None:
            msg["error"] = error
        else:
            msg["result"] = result
        sys.stdout.write(json.dumps(msg) + "\n")
        sys.stdout.flush()

    def handle(self, req):
        method = req.get("method")
        id_ = req.get("id")
        params = req.get("params") or {}
        if method == "initialize":
            return self._reply(id_, {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": self.name, "version": self.version},
            })
        if method == "notifications/initialized" or id_ is None:
            return None
        if method == "ping":
            return self._reply(id_, {})
        if method == "tools/list":
            return self._reply(id_, {"tools": [
                {"name": n, "description": d, "inputSchema": s} for n, (d, s, _) in sorted(self.tools.items())
            ]})
        if method == "tools/call":
            name = params.get("name")
            args = params.get("arguments") or {}
            if name not in self.tools:
                return self._reply(id_, {"content": [{"type": "text", "text": f"unknown tool {name}"}], "isError": True})
            try:
                out = self.tools[name][2](**args)
                text = out if isinstance(out, str) else json.dumps(out, indent=1, default=str)
                return self._reply(id_, {"content": [{"type": "text", "text": text}], "isError": False})
            except TypeError as e:
                return self._reply(id_, {"content": [{"type": "text", "text": f"bad arguments: {e}"}], "isError": True})
            except Exception as e:  # surfaced to the agent, not swallowed
                sys.stderr.write(traceback.format_exc())
                return self._reply(id_, {"content": [{"type": "text", "text": f"{type(e).__name__}: {e}"}], "isError": True})
        return self._reply(id_, error={"code": -32601, "message": f"method not found: {method}"})

    def run(self):
        for line in sys.stdin:
            line = line.strip()
            if not line:
                continue
            try:
                req = json.loads(line)
            except json.JSONDecodeError:
                continue
            self.handle(req)
