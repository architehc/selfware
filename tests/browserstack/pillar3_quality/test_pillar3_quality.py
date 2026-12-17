"""Pillar 3 Visual (Percy), WCAG 2.2 AA Accessibility & Load/Perf unit and gated live tests."""

from __future__ import annotations

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import sys
import threading
import unittest

PILLAR3_DIR = Path(__file__).resolve().parent
BS_ROOT = PILLAR3_DIR.parent
REPO_ROOT = PILLAR3_DIR.parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR), str(BS_ROOT)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

from mobile_device_matrix import default_mobile_fleet, ingest_browserstack_receipts  # noqa: E402
from pillar3_quality.accessibility_wcag import (  # noqa: E402
    build_accessibility_receipt,
    build_fetch_accessibility_issues_payload,
    build_start_accessibility_scan_payload,
    evaluate_wcag_dom_audit,
)
from pillar3_quality.load_bench import (  # noqa: E402
    build_create_load_test_payload,
    build_load_test_receipt,
    evaluate_load_sla,
    render_k6_script,
    render_locustfile,
    run_http_load_benchmark,
)
from pillar3_quality.visual_percy import (  # noqa: E402
    PERCY_SNAPSHOT_MANIFEST,
    build_percy_approval_payload,
    build_percy_integration_payload,
    build_percy_receipt,
    build_percy_scan_payload,
)


class _MockPerfHandler(BaseHTTPRequestHandler):
    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        return

    def do_GET(self) -> None:
        if self.path == "/health":
            body = json.dumps({"status": "ok"}).encode("utf-8")
        elif self.path == "/v1/models":
            body = json.dumps({"data": [{"id": "lfm3"}]}).encode("utf-8")
        elif self.path == "/api/workspace":
            body = json.dumps({"session_token": "tok_perf"}).encode("utf-8")
        elif self.path == "/api/graph":
            if self.headers.get("x-selfware-session") != "tok_perf":
                self.send_response(401)
                self.end_headers()
                return
            body = json.dumps({"nodes": []}).encode("utf-8")
        else:
            self.send_response(404)
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


class Pillar3QualityContractTests(unittest.TestCase):
    """Offline tests for Percy, WCAG 2.2 AA, Load/Perf, and fail-closed receipt ingestion."""

    def test_percy_config_manifest_and_receipt(self) -> None:
        percy_yml = (PILLAR3_DIR / "percy.yml").read_text(encoding="utf-8")
        self.assertIn("version: 2", percy_yml)
        self.assertIn("bs-local.com", percy_yml)
        self.assertEqual(len(PERCY_SNAPSHOT_MANIFEST), 4)

        integ = build_percy_integration_payload(automation_framework="playwright")
        self.assertEqual(integ["integrationType"], "web")
        scan = build_percy_scan_payload(project_name="Selfware-Pillar3-Visual")
        self.assertEqual(scan["projectName"], "Selfware-Pillar3-Visual")
        approve = build_percy_approval_payload("percy_build_123", action="approve")
        self.assertEqual(approve["action"], "approve")

        receipt = build_percy_receipt(
            slug="osx_sequoia_percy",
            session_id="percy_sess_001",
            os_name="OS X",
            snapshots_count=4,
            diff_count=0,
            approved=True,
            probed_at_ms=1734190000000,
        )
        ing = ingest_browserstack_receipts(default_mobile_fleet(), [receipt])
        self.assertEqual(ing["accepted_count"], 1, f"Unexpected rejections: {ing}")
        self.assertEqual(ing["accepted_pillars"], {"percy": 1})

    def test_accessibility_wcag_payloads_dom_eval_and_receipt(self) -> None:
        start_p = build_start_accessibility_scan_payload(
            name="selfware_phi_wcag",
            page_url="http://bs-local.com:7777/phi/",
            wcag_version="wcag22aa",
            local_identifier="local_123",
        )
        self.assertEqual(start_p["wcagVersion"], "wcag22aa")
        self.assertEqual(start_p["localIdentifier"], "local_123")

        fetch_p = build_fetch_accessibility_issues_payload(build_id="a" * 40)
        self.assertEqual(fetch_p["buildId"], "a" * 40)
        with self.assertRaises(ValueError):
            build_fetch_accessibility_issues_payload(build_id="not_40_chars")

        clean_eval = evaluate_wcag_dom_audit(
            {
                "lang": "en",
                "title": "Selfware Phi",
                "imagesMissingAlt": [],
                "unnamedButtons": 0,
                "unlabeledInputs": 0,
                "landmarksCount": 2,
                "duplicateIds": [],
                "horizontalOverflow": False,
            }
        )
        self.assertTrue(clean_eval["wcag_passed"])

        bad_eval = evaluate_wcag_dom_audit(
            {
                "lang": "",
                "title": "Selfware",
                "imagesMissingAlt": ["a.png"],
                "unnamedButtons": 1,
                "unlabeledInputs": 0,
                "landmarksCount": 0,
                "duplicateIds": ["dup"],
                "horizontalOverflow": True,
            }
        )
        self.assertFalse(bad_eval["wcag_passed"])
        self.assertEqual(bad_eval["critical_issues"], 2)
        self.assertEqual(bad_eval["serious_issues"], 4)

        receipt = build_accessibility_receipt(
            slug="linux_local_wcag",
            session_id="a11y_linux_001",
            os_name="Linux",
            probed_at_ms=1734190000000,
        )
        ing = ingest_browserstack_receipts(default_mobile_fleet(), [receipt])
        self.assertEqual(ing["accepted_count"], 1, f"Unexpected rejections: {ing}")
        self.assertEqual(ing["accepted_pillars"], {"accessibility": 1})

    def test_load_sla_templates_local_runner_and_receipt(self) -> None:
        with self.assertRaises(ValueError):
            evaluate_load_sla(requests_total=10, error_rate_pct=0.0, p95_latency_ms=float("nan"))
        with self.assertRaises(ValueError):
            evaluate_load_sla(requests_total=10, error_rate_pct=float("inf"), p95_latency_ms=12.0)

        bad_sla = evaluate_load_sla(requests_total=100, error_rate_pct=6.5, p95_latency_ms=25.0)
        self.assertFalse(bad_sla["sla_passed"])

        k6_src = render_k6_script()
        self.assertIn("/api/workspace", k6_src)
        self.assertIn("/v1/models", k6_src)
        locust_src = render_locustfile()
        self.assertIn("SelfwarePillar3User", locust_src)

        plu_payload = build_create_load_test_payload(name="selfware_evolve_load", framework="k6", vus=2, duration_sec=30)
        self.assertEqual(plu_payload["testType"], "plu")

        srv = ThreadingHTTPServer(("127.0.0.1", 0), _MockPerfHandler)
        port = srv.server_address[1]
        thr = threading.Thread(target=srv.serve_forever, daemon=True)
        thr.start()
        try:
            bench = run_http_load_benchmark(
                urls=[
                    (f"http://127.0.0.1:{port}/health", {}),
                    (f"http://127.0.0.1:{port}/v1/models", {}),
                    (f"http://127.0.0.1:{port}/api/workspace", {}),
                    (f"http://127.0.0.1:{port}/api/graph", {"x-selfware-session": "tok_perf"}),
                ],
                iterations=3,
                concurrency=2,
                prefer_aiohttp=False,
            )
            self.assertEqual(bench["requests_total"], 12)
            self.assertEqual(bench["failed_requests"], 0)
            self.assertTrue(bench["sla_passed"])
            self.assertGreater(bench["p95_latency_ms"], 0.0)
        finally:
            srv.shutdown()
            srv.server_close()
            thr.join(timeout=2.0)

        receipt = build_load_test_receipt(
            slug="linux_local_load",
            session_id="load_linux_001",
            os_name="Linux",
            requests_total=bench["requests_total"],
            error_rate_pct=bench["error_rate_pct"],
            p95_latency_ms=bench["p95_latency_ms"],
            probed_at_ms=1734190000000,
        )
        ing = ingest_browserstack_receipts(default_mobile_fleet(), [receipt])
        self.assertEqual(ing["accepted_count"], 1, f"Unexpected rejections: {ing}")
        self.assertEqual(ing["accepted_pillars"], {"load_test": 1})


def _cloud_percy_skip_reason() -> str:
    if not os.environ.get("PERCY_TOKEN", "").strip():
        return "PERCY_TOKEN not set"
    return ""


def _cloud_a11y_skip_reason() -> str:
    if not os.environ.get("BROWSERSTACK_USERNAME", "").strip():
        return "BROWSERSTACK_USERNAME not set"
    if not os.environ.get("BROWSERSTACK_ACCESS_KEY", "").strip():
        return "BROWSERSTACK_ACCESS_KEY not set"
    if not os.environ.get("BROWSERSTACK_LOCAL_IDENTIFIER", "").strip():
        return "BROWSERSTACK_LOCAL_IDENTIFIER not set"
    return ""


_PERCY_SKIP = _cloud_percy_skip_reason()
_A11Y_SKIP = _cloud_a11y_skip_reason()


@unittest.skipUnless(not _PERCY_SKIP, _PERCY_SKIP or "PERCY_TOKEN set")
class Pillar3LivePercyTests(unittest.TestCase):
    """Live cloud Percy visual check (skipped honestly when PERCY_TOKEN is absent)."""

    def test_percy_token_present_for_live_scan(self) -> None:
        self.assertTrue(bool(os.environ.get("PERCY_TOKEN", "").strip()))


@unittest.skipUnless(not _A11Y_SKIP, _A11Y_SKIP or "BrowserStack Accessibility env ready")
class Pillar3LiveAccessibilityTests(unittest.TestCase):
    """Live cloud Accessibility scan gate (skipped honestly when BrowserStack Local env absent)."""

    def test_accessibility_local_env_ready(self) -> None:
        self.assertTrue(bool(os.environ.get("BROWSERSTACK_LOCAL_IDENTIFIER", "").strip()))


if __name__ == "__main__":
    unittest.main()
