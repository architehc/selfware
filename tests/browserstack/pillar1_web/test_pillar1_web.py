"""Pillar 1 Web & Cross-Browser unit & gated live tests.

Pure-stdlib top-level imports so `unittest` discovery runs hermetically without
`selenium` or `playwright` installed.
"""

from __future__ import annotations

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import json
import os
from pathlib import Path
import sys
import threading
import unittest
import urllib.error
import urllib.request

PILLAR1_DIR = Path(__file__).resolve().parent
BS_ROOT = PILLAR1_DIR.parent
REPO_ROOT = PILLAR1_DIR.parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR), str(BS_ROOT)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

from mobile_device_matrix import default_mobile_fleet, ingest_browserstack_receipts  # noqa: E402
from pillar1_web.linux_playwright import (  # noqa: E402
    discover_chromium_executable,
    playwright_installed,
    run_linux_playwright_suite,
)
from pillar1_web.matrix import (  # noqa: E402
    CSP_CLEAN_ROUTES,
    CSP_KNOWN_VIOLATION_ROUTES,
    DEFAULT_GSQ_RCO_KV_PRECISION,
    DEFAULT_WEB_MODEL_ID,
    DEFAULT_WEB_MODEL_PROFILE,
    FIVE_OS_FAMILIES,
    build_devicecontrol_session_payload,
    build_five_os_web_matrix,
    build_web_receipt,
    evaluate_csp_console_errors,
    safari_safe_get_value,
    safari_safe_scroll_and_measure,
    safari_safe_submit,
    validate_web_probe_result,
)
from pillar1_web.proxy import LoopbackHostProxy  # noqa: E402


def _make_sample_probe(*, ua: str = "", platform: str = "", passkeys: bool = True) -> dict:
    return {
        "userAgent": ua,
        "platform": platform,
        "viewport": {"width": 1280, "height": 800, "dpr": 2, "viewportClass": "tablet"},
        "horizontalOverflow": False,
        "phiOverlapPx": 0,
        "capabilities": {
            "webgpu": False,
            "webassembly": True,
            "webaudio_pcm": True,
            "speech_synthesis": True,
            "webauthn_passkeys": passkeys,
            "service_worker": True,
        },
    }


class _LoopbackCheckHandler(BaseHTTPRequestHandler):
    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        return

    def do_GET(self) -> None:
        host = (self.headers.get("Host") or "").split(":")[0].lower()
        if host not in ("127.0.0.1", "localhost", "::1"):
            payload = json.dumps({"error": "loopback host required", "host": host}).encode("utf-8")
            self.send_response(403)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return

        payload = json.dumps(
            {
                "ok": True,
                "host": self.headers.get("Host"),
                "origin": self.headers.get("Origin"),
                "referer": self.headers.get("Referer"),
                "session": self.headers.get("x-selfware-session"),
            }
        ).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


class Pillar1WebContractTests(unittest.TestCase):
    """Offline tests for reverse proxy, 5-OS matrix, Safari helpers, CSP checks, and receipts."""

    def test_loopback_proxy_rewrites_bs_local_host_and_forwards_session(self) -> None:
        upstream = ThreadingHTTPServer(("127.0.0.1", 0), _LoopbackCheckHandler)
        upstream_port = upstream.server_address[1]
        thread = threading.Thread(target=upstream.serve_forever, daemon=True)
        thread.start()
        try:
            # Direct request with bs-local.com Host fails closed with 403.
            direct_req = urllib.request.Request(
                f"http://127.0.0.1:{upstream_port}/api/graph",
                headers={"Host": f"bs-local.com:{upstream_port}"},
            )
            with self.assertRaises(urllib.error.HTTPError) as ctx:
                urllib.request.urlopen(direct_req, timeout=5.0)
            self.assertEqual(ctx.exception.code, 403)
            ctx.exception.close()

            with LoopbackHostProxy(upstream_port=upstream_port) as proxy:
                proxied_req = urllib.request.Request(
                    f"{proxy.proxy_url}/api/graph?node=phi",
                    headers={
                        "Host": f"bs-local.com:{proxy.port}",
                        "Origin": f"http://bs-local.com:{proxy.port}",
                        "Referer": f"http://bs-local.com:{proxy.port}/phi/gallery.html?view=1",
                        "x-selfware-session": "sess_abc123",
                        "Connection": "keep-alive",
                    },
                )
                with urllib.request.urlopen(proxied_req, timeout=5.0) as resp:
                    self.assertEqual(resp.status, 200)
                    body = json.loads(resp.read().decode("utf-8"))
                self.assertEqual(body["host"], f"127.0.0.1:{upstream_port}")
                self.assertEqual(body["origin"], f"http://127.0.0.1:{upstream_port}")
                self.assertEqual(
                    body["referer"],
                    f"http://127.0.0.1:{upstream_port}/phi/gallery.html?view=1",
                )
                self.assertEqual(body["session"], "sess_abc123")
        finally:
            upstream.shutdown()
            upstream.server_close()
            thread.join(timeout=2.0)

    def test_five_os_matrix_and_devicecontrol_payloads(self) -> None:
        matrix = build_five_os_web_matrix()
        self.assertEqual(tuple(matrix["os_families"]), FIVE_OS_FAMILIES)
        self.assertEqual(matrix["default_model_id"], DEFAULT_WEB_MODEL_ID)
        self.assertEqual(matrix["default_model_id"], "functiongemma-270m-it")
        self.assertEqual(matrix["default_model_profile"], DEFAULT_WEB_MODEL_PROFILE)
        self.assertEqual(matrix["default_model_profile"], "awq_rco_mxfp4_emb_q4")
        self.assertEqual(matrix["kv_cache_default_fallback"], DEFAULT_GSQ_RCO_KV_PRECISION)
        self.assertEqual(matrix["kv_cache_default_fallback"], "gsq_q4_0")

        all_targets = list(matrix["desktop_targets"]) + list(matrix["mobile_targets"])
        covered_oses = {t["os"] for t in all_targets}
        self.assertEqual(covered_oses, set(FIVE_OS_FAMILIES))
        for target in all_targets:
            self.assertEqual(target["default_model_id"], "functiongemma-270m-it")
            self.assertEqual(target["default_model_profile"], "awq_rco_mxfp4_emb_q4")
            self.assertEqual(target["kv_cache_default_fallback"], "gsq_q4_0")

        desktop_oses = {t["os"] for t in matrix["desktop_targets"]}
        self.assertEqual(desktop_oses, {"Windows", "OS X", "Linux (local/container)"})
        mobile_by_slug = {t["slug"]: t for t in matrix["mobile_targets"]}
        self.assertEqual(mobile_by_slug["iphone_se_2022"]["os_version"], "17")
        self.assertEqual(mobile_by_slug["iphone_se_2022"]["browser_name"], "iphone")
        self.assertEqual(mobile_by_slug["samsung_galaxy_s24_ultra"]["browser_name"], "android")

        ios_dc = build_devicecontrol_session_payload(
            os_name="iOS",
            session_name="phi_ios_16_pro",
            device_name="iPhone 16 Pro",
            os_version="18",
            browser_name="iphone",
        )
        self.assertEqual(ios_dc["real_mobile"], "true")
        self.assertNotIn("browser_version", ios_dc)
        with self.assertRaises(ValueError):
            build_devicecontrol_session_payload(
                os_name="iOS",
                session_name="bad_safari",
                device_name="iPhone 16 Pro",
                os_version="18",
                browser_name="safari",
            )

    def test_ios_safari_helpers_and_csp_rules(self) -> None:
        calls = []

        class _FakeDriver:
            def get_element_attribute(self, el: object, name: str) -> str:
                calls.append(("get_element_attribute", el, name))
                return "ok"

            def scroll_to_element(self, el: object) -> None:
                calls.append(("scroll_to_element", el))

            def click_element(self, el: object) -> None:
                calls.append(("click_element", el))

            def scroll_page(self, pos: int) -> None:
                calls.append(("scroll_page", pos))

            def execute_script(self, script: str) -> dict:
                calls.append(("execute_script", len(script)))
                return {"ok": True}

        drv = _FakeDriver()
        self.assertEqual(safari_safe_get_value(drv, "inp"), "ok")
        safari_safe_submit(drv, "btn")
        self.assertEqual(safari_safe_scroll_and_measure(drv), {"ok": True})
        self.assertEqual(
            [c[0] for c in calls],
            ["get_element_attribute", "scroll_to_element", "click_element", "scroll_page", "execute_script"],
        )

        for route in CSP_CLEAN_ROUTES:
            self.assertTrue(evaluate_csp_console_errors(route, [])["ok"])
            self.assertFalse(
                evaluate_csp_console_errors(
                    route,
                    ["Refused to execute inline script because it violates Content Security Policy"],
                )["ok"]
            )
        for route in CSP_KNOWN_VIOLATION_ROUTES:
            ev = evaluate_csp_console_errors(
                route,
                ["Refused to execute inline script because it violates Content Security Policy"],
            )
            self.assertTrue(ev["csp_violation_observed"])
            self.assertTrue(ev["ok"])

    def test_web_receipts_pass_fail_closed_ingestion(self) -> None:
        fleet = default_mobile_fleet()
        ts = 1734190000000
        receipts = [
            build_web_receipt(
                slug="windows_11_chrome",
                session_id="bs_win11_001",
                os_name="Windows",
                web_probe=_make_sample_probe(passkeys=False),
                probed_at_ms=ts,
            ),
            build_web_receipt(
                slug="osx_sequoia_safari",
                session_id="bs_osx_001",
                os_name="OS X",
                web_probe=_make_sample_probe(passkeys=False),
                probed_at_ms=ts,
            ),
            build_web_receipt(
                slug="linux_local_container_chromium",
                session_id="pw_linux_001",
                os_name="Linux (local/container)",
                web_probe=_make_sample_probe(passkeys=False),
                probed_at_ms=ts,
                provenance="local_container",
                runner="local_or_container_playwright_chromium",
            ),
            build_web_receipt(
                slug="iphone_16_pro",
                session_id="bs_ios_001",
                os_name="iOS",
                web_probe=_make_sample_probe(
                    ua="Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15",
                    platform="iPhone",
                    passkeys=True,
                ),
                probed_at_ms=ts,
            ),
            build_web_receipt(
                slug="samsung_galaxy_s24_ultra",
                session_id="bs_android_001",
                os_name="Android",
                web_probe=_make_sample_probe(
                    ua="Mozilla/5.0 (Linux; Android 14; SM-S928B) AppleWebKit/537.36",
                    platform="Linux aarch64",
                    passkeys=True,
                ),
                probed_at_ms=ts,
            ),
        ]
        res = ingest_browserstack_receipts(fleet, receipts)
        self.assertEqual(res["accepted_count"], 5, f"Unexpected rejections: {res}")
        self.assertEqual(res["rejected_count"], 0)
        self.assertEqual(
            set(res["accepted_oses"].keys()),
            {"Windows", "OS X", "Linux (local/container)", "iOS", "Android"},
        )

        with self.assertRaises(ValueError):
            build_web_receipt(
                slug="linux_bad",
                session_id="pw_linux_bad",
                os_name="Linux",
                web_probe=_make_sample_probe(passkeys=False),
                provenance="browserstack",
            )
        with self.assertRaises(ValueError):
            validate_web_probe_result(
                {**_make_sample_probe(), "phiOverlapPx": 12},
                os_name="Windows",
            )


def _live_playwright_skip_reason() -> str:
    if not playwright_installed():
        return "playwright Python package not installed"
    if not discover_chromium_executable():
        return "No local Chromium/Chrome executable discovered"
    if not os.environ.get("SELFWARE_EVOLVE_URL", "").strip():
        return "SELFWARE_EVOLVE_URL not set for live local EvolveServer smoke check"
    return ""


def _live_browserstack_skip_reason() -> str:
    if importlib.util.find_spec("selenium") is None:
        return "selenium not installed"
    if not os.environ.get("BROWSERSTACK_USERNAME", "").strip():
        return "BROWSERSTACK_USERNAME not set"
    if not os.environ.get("BROWSERSTACK_ACCESS_KEY", "").strip():
        return "BROWSERSTACK_ACCESS_KEY not set"
    if not (os.environ.get("BROWSERSTACK_LOCAL_IDENTIFIER", "").strip() or os.environ.get("BROWSERSTACK_PUBLIC_URL", "").strip()):
        return "BROWSERSTACK_LOCAL_IDENTIFIER / BROWSERSTACK_PUBLIC_URL not set"
    return ""


_PW_SKIP = _live_playwright_skip_reason()
_BS_SKIP = _live_browserstack_skip_reason()


@unittest.skipUnless(not _PW_SKIP, _PW_SKIP or "Live Playwright prerequisites met")
class Pillar1LivePlaywrightTests(unittest.TestCase):
    """Live local/container Chromium test against a running `SELFWARE_EVOLVE_URL`."""

    def test_live_local_evolve_routes_and_csp(self) -> None:
        evolve_url = os.environ["SELFWARE_EVOLVE_URL"].strip()
        native_url = os.environ.get("SELFWARE_NATIVE_URL", "").strip() or None
        res = run_linux_playwright_suite(evolve_url, native_base_url=native_url)
        self.assertTrue(res["ok"], f"Playwright suite failed: {res}")
        self.assertIsNotNone(res["receipt"])


@unittest.skipUnless(not _BS_SKIP, _BS_SKIP or "Live BrowserStack Selenium prerequisites met")
class Pillar1LiveBrowserStackWebTests(unittest.TestCase):
    """Live BrowserStack Automate Selenium test (honestly skipped when credentials/SDK absent)."""

    def test_live_browserstack_automate_session(self) -> None:
        from selenium import webdriver  # type: ignore[import-not-found]
        from selenium.webdriver.chrome.options import Options as ChromeOptions  # type: ignore[import-not-found]

        user = os.environ["BROWSERSTACK_USERNAME"].strip()
        key = os.environ["BROWSERSTACK_ACCESS_KEY"].strip()
        target_url = os.environ.get("BROWSERSTACK_PUBLIC_URL", "http://bs-local.com:7777/").strip()
        opts = ChromeOptions()
        bstack_opts = {
            "os": "Windows",
            "osVersion": "11",
            "userName": user,
            "accessKey": key,
            "projectName": "Selfware-Pillar1-Web",
            "buildName": "selfware-m2-3-pillar1-live",
            "sessionName": "windows_11_chrome_live",
        }
        local_id = os.environ.get("BROWSERSTACK_LOCAL_IDENTIFIER", "").strip()
        if local_id:
            bstack_opts["local"] = True
            bstack_opts["localIdentifier"] = local_id
        opts.set_capability("bstack:options", bstack_opts)
        driver = webdriver.Remote("https://hub-cloud.browserstack.com/wd/hub", options=opts)
        try:
            driver.get(target_url)
            self.assertTrue(driver.title is not None)
        finally:
            driver.quit()


if __name__ == "__main__":
    unittest.main()
