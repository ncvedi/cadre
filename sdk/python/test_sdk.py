"""Unit tests for cadre-py SDK and multi-asset MCP servers (zero external deps)."""

import json
import os
import subprocess
import sys
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
import threading

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cadre_sdk import Desk


class _MockHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path == "/api/packs":
            body = json.dumps({"packs": [{"id": "prediction-markets"}, {"id": "commodities"}]}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(body)
        elif self.path.endswith("/stream"):
            sse = b'event: metrics\ndata: {"tasks": 4}\n\n'
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            self.wfile.write(sse)
        else:
            self.send_response(404)
            self.end_headers()

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        payload = json.loads(self.rfile.read(length).decode())
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps({"ok": True, "echo": payload}).encode())


class SdkAndMcpTests(unittest.TestCase):
    def test_desk_sdk_http_and_sse(self):
        srv = HTTPServer(("127.0.0.1", 0), _MockHandler)
        port = srv.server_address[1]
        th = threading.Thread(target=srv.serve_forever, daemon=True)
        th.start()
        try:
            desk = Desk(f"http://127.0.0.1:{port}", token="tok123")
            packs = desk.list_packs()
            self.assertEqual(len(packs), 2)
            r = desk.rule_audit("Resolves via BLS.gov")
            self.assertTrue(r["ok"])
            evts = list(desk.stream_events("proj-1"))
            self.assertEqual(evts[0]["event"], "metrics")
            self.assertEqual(evts[0]["data"]["tasks"], 4)
        finally:
            srv.shutdown()
            srv.server_close()

    def test_multi_asset_mcp_servers_stdio(self):
        root = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "examples", "mcp"))
        cases = [
            ("prediction_markets.py", "list_markets", {}),
            ("commodities.py", "forward_curve", {"symbol": "BRENT"}),
            ("credit_macro.py", "covenant_excerpt", {"facility": "APEX_2029_1L"}),
            ("crypto_onchain.py", "funding_and_basis", {"symbol": "BTC-PERP"}),
        ]
        for script, tool, args in cases:
            reqs = "\n".join([
                json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
                json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": args}}),
            ]) + "\n"
            proc = subprocess.run(
                [sys.executable, os.path.join(root, script)],
                input=reqs,
                text=True,
                capture_output=True,
                timeout=10,
                check=True,
            )
            lines = [json.loads(l) for l in proc.stdout.strip().splitlines()]
            self.assertEqual(len(lines), 2, script)
            self.assertFalse(lines[1]["result"]["isError"], f"{script}: {lines[1]}")


if __name__ == "__main__":
    unittest.main()
