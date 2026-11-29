"""cadre-py: Zero-dependency Python SDK for the Cadre Multi-Asset Agent OS.

Usage:
    from cadre_sdk import Desk

    desk = Desk("http://127.0.0.1:7878", token=os.getenv("CADRE_API_TOKEN"))
    packs = desk.list_packs()
    audit = desk.rule_audit("Resolves YES if BLS.gov initial CPI >= 3.0% by 13:30 UTC.")
"""

from __future__ import annotations

import json
import urllib.error
import urllib.parse
import urllib.request
from typing import Any, Dict, Iterator, List, Optional


class CadreError(RuntimeError):
    def __init__(self, status: int, message: str):
        super().__init__(f"HTTP {status}: {message}")
        self.status = status


class Desk:
    """Typed client for Cadre's Control Room HTTP JSON & SSE API."""

    def __init__(
        self,
        base_url: str = "http://127.0.0.1:7878",
        token: Optional[str] = None,
        operator: str = "cadre-py",
        timeout: float = 30.0,
    ) -> None:
        self.base_url = base_url.rstrip("/")
        self.token = token
        self.operator = operator
        self.timeout = timeout

    def _headers(self, extra: Optional[Dict[str, str]] = None) -> Dict[str, str]:
        h = {
            "Accept": "application/json",
            "x-cadre-user": self.operator,
        }
        if self.token:
            h["Authorization"] = f"Bearer {self.token}"
        if extra:
            h.update(extra)
        return h

    def _req(self, method: str, path: str, body: Any = None) -> Any:
        data = None
        headers = self._headers()
        if body is not None:
            data = json.dumps(body).encode("utf-8")
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(
            f"{self.base_url}{path}", data=data, headers=headers, method=method
        )
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                raw = resp.read().decode("utf-8")
                return json.loads(raw) if raw else {}
        except urllib.error.HTTPError as e:
            msg = e.read().decode("utf-8", errors="replace")
            raise CadreError(e.code, msg) from e

    # ── Core Control Plane ──────────────────────────────────────────────────

    def status(self) -> Dict[str, Any]:
        return self._req("GET", "/api/status")

    def list_projects(self) -> List[Dict[str, Any]]:
        return self._req("GET", "/api/projects")

    def create_project(self, name: str, goal: str, budget_usd: float = 25.0) -> Dict[str, Any]:
        return self._req(
            "POST",
            "/api/projects",
            {"name": name, "goal": goal, "budget_usd": budget_usd},
        )

    # ── Vertical Packs & Multi-Asset Ops ────────────────────────────────────

    def list_packs(self) -> List[Dict[str, Any]]:
        return self._req("GET", "/api/packs").get("packs", [])

    def get_pack(self, pack_id: str) -> Dict[str, Any]:
        return self._req("GET", f"/api/packs/{urllib.parse.quote(pack_id)}")

    def enable_pack(
        self, project_id: str, pack_id: str, config: Optional[Dict[str, Any]] = None
    ) -> Dict[str, Any]:
        return self._req(
            "POST",
            f"/api/projects/{project_id}/packs",
            {"pack_id": pack_id, "config": config or {}},
        )

    def multi_asset(self, op: str, payload: Dict[str, Any]) -> Any:
        return self._req("POST", f"/api/tools/multi-asset/{urllib.parse.quote(op)}", payload)

    def rule_audit(self, rule_text: str) -> Dict[str, Any]:
        return self.multi_asset("rule_audit", {"rule_text": rule_text})

    def solve_arb(
        self, quotes: List[Dict[str, Any]], constraints: List[Dict[str, Any]]
    ) -> List[Dict[str, Any]]:
        return self.multi_asset("combinatorial_arb", {"quotes": quotes, "constraints": constraints})

    def size_kelly(
        self,
        bankroll_usd: float,
        bets: List[Dict[str, Any]],
        kelly_multiplier: float = 0.5,
        max_cluster_fraction: float = 0.20,
    ) -> Dict[str, Any]:
        return self.multi_asset(
            "kelly_sizing",
            {
                "bankroll_usd": bankroll_usd,
                "kelly_multiplier": kelly_multiplier,
                "max_cluster_fraction": max_cluster_fraction,
                "bets": bets,
            },
        )

    def scan_covenants(self, agreement_text: str) -> List[Dict[str, Any]]:
        return self.multi_asset("covenant_scan", {"agreement_text": agreement_text})

    def lint_lookahead(self, code: str) -> Dict[str, Any]:
        return self.multi_asset("lookahead_lint", {"code": code})

    def profiled_redline(
        self, profile: str, old_text: str, new_text: str, threshold: float = 0.25
    ) -> Dict[str, Any]:
        return self.multi_asset(
            "profiled_redline",
            {
                "profile": profile,
                "old_text": old_text,
                "new_text": new_text,
                "threshold": threshold,
            },
        )

    # ── Quant Governance, Envelopes, Catalysts & Steering ───────────────────

    def record_trial(
        self,
        project_id: str,
        hypothesis: str,
        observed_sharpe: float,
        n_obs: int = 252,
        code: Optional[str] = None,
    ) -> Dict[str, Any]:
        return self._req(
            "POST",
            f"/api/projects/{project_id}/trials",
            {
                "hypothesis": hypothesis,
                "observed_sharpe": observed_sharpe,
                "n_obs": n_obs,
                "code": code,
            },
        )

    def configure_holdout(
        self, project_id: str, partition_hash: str, max_queries: int = 5
    ) -> Dict[str, Any]:
        return self._req(
            "POST",
            f"/api/projects/{project_id}/holdout/configure",
            {"partition_hash": partition_hash, "max_queries": max_queries},
        )

    def consume_holdout(self, project_id: str) -> Dict[str, Any]:
        return self._req("POST", f"/api/projects/{project_id}/holdout/consume", {})

    def steer_agent(self, agent_id: str, kind: str, message: str = "") -> Dict[str, Any]:
        return self._req("POST", f"/api/agents/{agent_id}/steer", {"kind": kind, "message": message})

    def stream_events(self, project_id: str) -> Iterator[Dict[str, Any]]:
        req = urllib.request.Request(
            f"{self.base_url}/api/projects/{project_id}/stream",
            headers=self._headers({"Accept": "text/event-stream"}),
        )
        with urllib.request.urlopen(req, timeout=self.timeout) as resp:
            event_type = "message"
            for raw_line in resp:
                line = raw_line.decode("utf-8").strip()
                if line.startswith("event:"):
                    event_type = line[6:].strip()
                elif line.startswith("data:"):
                    payload = line[5:].strip()
                    yield {"event": event_type, "data": json.loads(payload)}
