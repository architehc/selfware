"""Pure-stdlib offline integration suite for BrowserStack Pillars 1, 2 (Appium), 3, and 4.

Runs hermetically under `scripts/check_ci_parity.sh` in a bare Python 3.9+ venv
with zero third-party packages.
"""

from __future__ import annotations

from dataclasses import replace
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import sys
import threading
import unittest
import urllib.error
import urllib.request

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
BS_ROOT = REPO_ROOT / "tests" / "browserstack"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR), str(BS_ROOT)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

import mobile_device_matrix as mdm  # noqa: E402
from appium.capabilities import (  # noqa: E402
    build_app_automate_receipt,
    build_battery_thermal_telemetry_spec,
)
from pillar1_web.matrix import (  # noqa: E402
    CSP_CLEAN_ROUTES,
    CSP_KNOWN_VIOLATION_ROUTES,
    FIVE_OS_FAMILIES,
    IOS_SAFARI_WEBDRIVER_WORKAROUNDS,
    build_devicecontrol_session_payload,
    build_five_os_web_matrix,
    build_web_receipt,
    evaluate_csp_console_errors,
    safari_safe_get_value,
    safari_safe_scroll_and_measure,
    safari_safe_submit,
)
from pillar1_web.proxy import LoopbackHostProxy  # noqa: E402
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
from pillar4_tm_ai.tm_sync import (  # noqa: E402
    CANONICAL_PILLAR_TEST_CASES,
    build_add_test_result_payload,
    build_create_project_or_folder_payload,
    build_create_test_case_payload,
    build_create_test_run_payload,
    build_test_management_receipt,
)
from pillar4_tm_ai.tra_rca_healing import (  # noqa: E402
    build_fetch_build_insights_payload,
    build_fetch_rca_payload,
    build_fetch_self_healed_selectors_payload,
    build_get_failure_logs_payload,
    build_list_build_id_payload,
    build_list_test_ids_payload,
    build_prepare_self_healing_plan_payload,
    render_advisory_self_healing_report,
)


class _StrictLoopbackBackend(BaseHTTPRequestHandler):
    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        return

    def do_GET(self) -> None:
        host = (self.headers.get("Host") or "").split(":")[0].lower()
        if host not in ("127.0.0.1", "localhost", "::1"):
            body = json.dumps({"error": "loopback host required"}).encode("utf-8")
            self.send_response(403)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return

        body = json.dumps(
            {
                "status": "ok",
                "host": self.headers.get("Host"),
                "origin": self.headers.get("Origin"),
                "referer": self.headers.get("Referer"),
                "session": self.headers.get("x-selfware-session"),
            }
        ).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def _probe_dict(
    *,
    width: int = 1280,
    height: int = 800,
    ua: str = "",
    platform: str = "",
    passkeys: bool = True,
) -> dict:
    return {
        "userAgent": ua,
        "platform": platform,
        "viewport": {"width": width, "height": height, "dpr": 2, "viewportClass": "tablet"},
        "horizontalOverflow": False,
        "phiOverlapPx": 0,
        "capabilities": {
            "webgpu": False,
            "webassembly": True,
            "webaudio_pcm": True,
            "speech_synthesis": True,
            "webauthn_passkeys": passkeys,
        },
    }


class BrowserStackPillarsIntegrationTests(unittest.TestCase):
    """Pure-stdlib integration tests across all 4 BrowserStack pillars and 5 OS families."""

    def test_top_level_imports_require_no_optional_packages(self) -> None:
        probe_script = "\n".join(
            [
                "import json",
                "from pathlib import Path",
                "import sys",
                "for path_str in sys.argv[1:]:",
                "    if path_str not in sys.path:",
                "        sys.path.insert(0, path_str)",
                "import mobile_device_matrix",
                "import appium",
                "import appium.capabilities",
                "import pillar1_web",
                "import pillar1_web.linux_playwright",
                "import pillar1_web.matrix",
                "import pillar1_web.proxy",
                "import pillar3_quality",
                "import pillar3_quality.accessibility_wcag",
                "import pillar3_quality.load_bench",
                "import pillar3_quality.visual_percy",
                "import pillar4_tm_ai",
                "import pillar4_tm_ai.tm_sync",
                "import pillar4_tm_ai.tra_rca_healing",
                "appium_mod = sys.modules.get('appium')",
                "appium_raw = str(getattr(appium_mod, '__file__', ''))",
                "appium_file = str(Path(appium_raw).resolve()) if appium_mod is not None else None",
                "print(json.dumps({'loaded_modules': sorted(sys.modules.keys()), 'appium_file': appium_file}))",
            ]
        )
        proc = subprocess.run(
            [
                sys.executable,
                "-c",
                probe_script,
                str(REPO_ROOT),
                str(SCRIPTS_DIR),
                str(BS_ROOT),
            ],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            check=False,
            timeout=30,
        )
        self.assertEqual(
            proc.returncode,
            0,
            f"Isolated import probe failed (rc={proc.returncode}):\nstdout={proc.stdout}\nstderr={proc.stderr}",
        )
        probe = json.loads(proc.stdout)
        loaded_modules = set(probe["loaded_modules"])
        for opt_mod in ("playwright", "selenium", "aiohttp", "locust", "appium.webdriver"):
            self.assertNotIn(
                opt_mod,
                loaded_modules,
                f"Optional dependency '{opt_mod}' was eagerly imported at module load time",
            )
        if "appium" in loaded_modules:
            self.assertIsNotNone(probe["appium_file"])
            appium_file = Path(probe["appium_file"]).resolve()
            self.assertEqual(appium_file.parent, (BS_ROOT / "appium").resolve())

    def test_loopback_proxy_enables_bs_local_without_weakening_403_guard(self) -> None:
        srv = ThreadingHTTPServer(("127.0.0.1", 0), _StrictLoopbackBackend)
        up_port = srv.server_address[1]
        thr = threading.Thread(target=srv.serve_forever, daemon=True)
        thr.start()
        try:
            # Direct bs-local.com Host header receives 403 Forbidden.
            raw_req = urllib.request.Request(
                f"http://127.0.0.1:{up_port}/api/graph",
                headers={"Host": f"bs-local.com:{up_port}"},
            )
            with self.assertRaises(urllib.error.HTTPError) as err:
                urllib.request.urlopen(raw_req, timeout=5.0)
            self.assertEqual(err.exception.code, 403)
            err.exception.close()

            # Through LoopbackHostProxy, Host/Origin/Referer rewrite to 127.0.0.1:<up_port>.
            with LoopbackHostProxy(upstream_port=up_port) as proxy:
                req = urllib.request.Request(
                    f"{proxy.proxy_url}/api/graph",
                    headers={
                        "Host": f"bs-local.com:{proxy.port}",
                        "Origin": f"http://bs-local.com:{proxy.port}",
                        "Referer": f"http://bs-local.com:{proxy.port}/phi/",
                        "x-selfware-session": "sess_pillar1",
                    },
                )
                with urllib.request.urlopen(req, timeout=5.0) as resp:
                    self.assertEqual(resp.status, 200)
                    data = json.loads(resp.read().decode("utf-8"))
                self.assertEqual(data["host"], f"127.0.0.1:{up_port}")
                self.assertEqual(data["origin"], f"http://127.0.0.1:{up_port}")
                self.assertEqual(data["referer"], f"http://127.0.0.1:{up_port}/phi/")
                self.assertEqual(data["session"], "sess_pillar1")
        finally:
            srv.shutdown()
            srv.server_close()
            thr.join(timeout=2.0)

    def test_all_pillar_receipt_builders_pass_matrix_ingestion(self) -> None:
        ts = 1734200000000
        fleet = mdm.default_mobile_fleet()
        receipts = [
            # Pillar 1: Windows, OS X, Linux (desktop_web) + iOS, Android (mobile_web)
            build_web_receipt(
                slug="windows_11_chrome",
                session_id="bs_win11_01",
                os_name="Windows",
                web_probe=_probe_dict(passkeys=False),
                probed_at_ms=ts,
            ),
            build_web_receipt(
                slug="osx_sequoia_safari",
                session_id="bs_osx_01",
                os_name="OS X",
                web_probe=_probe_dict(passkeys=False),
                probed_at_ms=ts,
            ),
            build_web_receipt(
                slug="linux_local_container_chromium",
                session_id="pw_linux_01",
                os_name="Linux (local/container)",
                web_probe=_probe_dict(passkeys=False),
                probed_at_ms=ts,
                provenance="local_container",
                runner="local_or_container_playwright_chromium",
            ),
            build_web_receipt(
                slug="iphone_se_2022",
                session_id="bs_ios_se_01",
                os_name="iOS",
                web_probe=_probe_dict(
                    width=375,
                    height=667,
                    ua="Mozilla/5.0 (iPhone; CPU iPhone OS 15_0 like Mac OS X) AppleWebKit/605.1.15",
                    platform="iPhone",
                    passkeys=True,
                ),
                probed_at_ms=ts,
            ),
            build_web_receipt(
                slug="google_pixel_9_pro",
                session_id="bs_android_p9p_01",
                os_name="Android",
                web_probe=_probe_dict(
                    width=412,
                    height=915,
                    ua="Mozilla/5.0 (Linux; Android 15; Pixel 9 Pro) AppleWebKit/537.36",
                    platform="Linux aarch64",
                    passkeys=True,
                ),
                probed_at_ms=ts,
            ),
            # Pillar 2: App Automate (unprobed fleet receipt cannot claim airgap_verified=True; Rule 2 approved 2026-12-14T16:59:43Z)
            build_app_automate_receipt(
                slug="samsung_galaxy_s24_ultra",
                session_id="bs_app_s24u_01",
                status="passed",
                airgap_verified=False,
                probed_at_ms=ts,
            ),
            # Pillar 3: Percy, Accessibility, Load Test
            build_percy_receipt(
                slug="osx_sonoma_percy",
                session_id="percy_01",
                os_name="OS X",
                snapshots_count=4,
                diff_count=0,
                approved=True,
                probed_at_ms=ts,
            ),
            build_accessibility_receipt(
                slug="windows_11_wcag",
                session_id="a11y_01",
                os_name="Windows",
                critical_issues=0,
                serious_issues=0,
                wcag_passed=True,
                probed_at_ms=ts,
            ),
            build_load_test_receipt(
                slug="linux_local_load",
                session_id="load_01",
                os_name="Linux",
                requests_total=40,
                error_rate_pct=0.0,
                p95_latency_ms=14.2,
                probed_at_ms=ts,
            ),
            # Pillar 4: Test Management
            build_test_management_receipt(
                slug="linux_tm_01",
                session_id="tm_01",
                os_name="Linux",
                test_run_id="TR-99",
                test_case_ids=["TC-1", "TC-2", "TC-3", "TC-4"],
                failed_cases=0,
                probed_at_ms=ts,
            ),
        ]

        ing = mdm.ingest_browserstack_receipts(fleet, receipts)
        self.assertEqual(ing["accepted_count"], 9, f"Unexpected acceptance/rejection: {ing}")
        self.assertEqual(ing["rejected_count"], 1)
        self.assertEqual(
            set(ing["accepted_oses"].keys()),
            {"Windows", "OS X", "Linux (local/container)", "iOS", "Android"},
        )
        self.assertEqual(
            ing["accepted_pillars"],
            {
                "web_automate": 5,
                "percy": 1,
                "accessibility": 1,
                "load_test": 1,
                "test_management": 1,
            },
        )
        self.assertFalse(fleet["samsung_galaxy_s24_ultra"].verified_live)
        self.assertFalse(fleet["samsung_galaxy_s24_ultra"].ram_measured)
        self.assertFalse(fleet["iphone_se_2022"].verified_live)
        self.assertEqual(
            fleet["iphone_se_2022"].measurement_source,
            "receipt_ingested:browserstack_web:bs_ios_se_01",
        )

        # Positive check: explicitly probed MobileDeviceProfile + airgap_verified=True is accepted
        # without promoting fleet[slug].verified_live or fleet[slug].ram_measured.
        probed_profile = replace(
            mdm.default_mobile_fleet()["samsung_galaxy_s24_ultra"],
            verified_live=True,
            ram_measured=True,
            measurement_source="adb_live_probe",
            probed_at_ms=ts,
        )
        probed_app_rec = build_app_automate_receipt(
            slug="samsung_galaxy_s24_ultra",
            session_id="bs_app_s24u_probed_01",
            status="passed",
            profile=probed_profile,
            airgap_verified=True,
            probed_at_ms=ts,
        )
        probed_fleet = mdm.default_mobile_fleet()
        probed_ing = mdm.ingest_browserstack_receipts(probed_fleet, [probed_app_rec])
        self.assertEqual(probed_ing["accepted_count"], 1, f"Unexpected rejections: {probed_ing}")
        self.assertEqual(probed_ing["rejected_count"], 0)
        self.assertEqual(probed_ing["accepted_pillars"], {"app_automate": 1})
        self.assertFalse(probed_fleet["samsung_galaxy_s24_ultra"].verified_live)
        self.assertFalse(probed_fleet["samsung_galaxy_s24_ultra"].ram_measured)
        self.assertEqual(
            probed_fleet["samsung_galaxy_s24_ultra"].measurement_source,
            "receipt_ingested:browserstack_app:bs_app_s24u_probed_01",
        )

    def test_fail_closed_negative_receipts_and_builders(self) -> None:
        ts = 1734200000000
        fleet = mdm.default_mobile_fleet()

        # Builder rejections
        with self.assertRaises(ValueError):
            build_web_receipt(
                slug="linux_bad",
                session_id="pw_bad_1",
                os_name="Linux",
                web_probe=_probe_dict(passkeys=False),
                provenance="browserstack",
            )
        with self.assertRaises(ValueError):
            build_web_receipt(
                slug="win_zero_ts",
                session_id="bs_bad_ts",
                os_name="Windows",
                web_probe=_probe_dict(passkeys=False),
                probed_at_ms=0,
            )
        with self.assertRaises(ValueError):
            build_accessibility_receipt(
                slug="a11y_crit",
                session_id="a11y_bad",
                os_name="Windows",
                critical_issues=1,
            )
        with self.assertRaises(ValueError):
            build_percy_receipt(
                slug="percy_diff",
                session_id="percy_bad",
                os_name="OS X",
                snapshots_count=4,
                diff_count=2,
            )
        with self.assertRaises(ValueError):
            build_load_test_receipt(
                slug="load_err",
                session_id="load_bad",
                os_name="Linux",
                requests_total=100,
                error_rate_pct=6.0,
                p95_latency_ms=10.0,
            )
        with self.assertRaises(ValueError):
            build_load_test_receipt(
                slug="load_nan",
                session_id="load_bad_nan",
                os_name="Linux",
                requests_total=100,
                error_rate_pct=0.0,
                p95_latency_ms=float("nan"),
            )
        with self.assertRaises(ValueError):
            build_test_management_receipt(
                slug="tm_fail",
                session_id="tm_bad",
                os_name="Linux",
                test_run_id="TR-1",
                test_case_ids=["TC-1"],
                failed_cases=1,
            )

        # Mutated raw receipts must be rejected fail-closed by ingest_browserstack_receipts
        valid_linux = build_web_receipt(
            slug="linux_local_container_chromium",
            session_id="pw_mut_1",
            os_name="Linux",
            web_probe=_probe_dict(passkeys=False),
            probed_at_ms=ts,
        )
        valid_linux["provenance"] = "browserstack"
        valid_linux["runner"] = "browserstack_automate"

        valid_win = build_web_receipt(
            slug="win_zero",
            session_id="bs_mut_2",
            os_name="Windows",
            web_probe=_probe_dict(passkeys=False),
            probed_at_ms=ts,
        )
        valid_win["probed_at_ms"] = 0

        valid_a11y = build_accessibility_receipt(
            slug="a11y_crit_mut",
            session_id="a11y_mut_3",
            os_name="Windows",
            probed_at_ms=ts,
        )
        valid_a11y["metrics"]["critical_issues"] = 2

        valid_percy = build_percy_receipt(
            slug="percy_diff_mut",
            session_id="percy_mut_4",
            os_name="OS X",
            snapshots_count=4,
            probed_at_ms=ts,
        )
        valid_percy["metrics"]["diff_count"] = 1

        valid_load = build_load_test_receipt(
            slug="load_err_mut",
            session_id="load_mut_5",
            os_name="Linux",
            requests_total=10,
            error_rate_pct=0.0,
            p95_latency_ms=5.0,
            probed_at_ms=ts,
        )
        valid_load["metrics"]["error_rate_pct"] = 8.5

        valid_tm = build_test_management_receipt(
            slug="tm_fail_mut",
            session_id="tm_mut_6",
            os_name="Linux",
            test_run_id="TR-2",
            test_case_ids=["TC-1"],
            probed_at_ms=ts,
        )
        valid_tm["metrics"]["failed_cases"] = 1

        # Forged-contradiction app_automate receipts must fail closed
        base_app_inv = fleet["samsung_galaxy_s24_ultra"].to_peripheral_inventory_json()
        forged_zero_ts_airgap = {
            "slug": "samsung_galaxy_s24_ultra",
            "session_id": "bs_app_forged_zero_ts",
            "kind": "app_automate",
            "pillar": "app_automate",
            "os": "Android",
            "status": "passed",
            "peripheral_inventory": {
                **base_app_inv,
                "probed_at_ms": 0,
                "airgap_verified": True,
                "verified_live": True,
            },
        }
        forged_unverified_airgap = {
            "slug": "samsung_galaxy_s24_ultra",
            "session_id": "bs_app_forged_unverified_airgap",
            "kind": "app_automate",
            "pillar": "app_automate",
            "os": "Android",
            "status": "passed",
            "peripheral_inventory": {
                **base_app_inv,
                "probed_at_ms": ts,
                "airgap_verified": True,
                "verified_live": False,
            },
        }

        neg = mdm.ingest_browserstack_receipts(
            fleet,
            [
                valid_linux,
                valid_win,
                valid_a11y,
                valid_percy,
                valid_load,
                valid_tm,
                forged_zero_ts_airgap,
                forged_unverified_airgap,
            ],
        )
        self.assertEqual(neg["accepted_count"], 0)
        self.assertEqual(neg["rejected_count"], 8)

    def test_mcp_schemas_safari_helpers_and_appium_badge_alignment(self) -> None:
        # Pillar 1 matrix + Safari helpers + CSP rules
        m = build_five_os_web_matrix()
        self.assertEqual(tuple(m["os_families"]), FIVE_OS_FAMILIES)
        self.assertGreaterEqual(len(IOS_SAFARI_WEBDRIVER_WORKAROUNDS), 3)
        dc_android = build_devicecontrol_session_payload(
            os_name="Android",
            session_name="phi_s24u",
            device_name="Samsung Galaxy S24 Ultra",
            os_version="14.0",
            browser_name="android",
        )
        self.assertEqual(dc_android["real_mobile"], "true")
        self.assertNotIn("browser_version", dc_android)

        events = []

        class _Drv:
            def get_element_attribute(self, el: object, attr: str) -> str:
                events.append(("attr", attr))
                return "val"

            def scroll_to_element(self, el: object) -> None:
                events.append(("scroll_to", el))

            def click_element(self, el: object) -> None:
                events.append(("click", el))

            def scroll_page(self, y: int) -> None:
                events.append(("scroll_page", y))

            def execute_script(self, s: str) -> dict:
                events.append(("exec", len(s)))
                return {"ok": True}

        drv = _Drv()
        self.assertEqual(safari_safe_get_value(drv, "el"), "val")
        safari_safe_submit(drv, "submit")
        safari_safe_scroll_and_measure(drv)
        self.assertEqual([e[0] for e in events], ["attr", "scroll_to", "click", "scroll_page", "exec"])
        self.assertTrue(evaluate_csp_console_errors(CSP_CLEAN_ROUTES[0], [])["ok"])
        self.assertTrue(
            evaluate_csp_console_errors(
                next(iter(CSP_KNOWN_VIOLATION_ROUTES)),
                ["Content Security Policy blocked inline script"],
            )["csp_violation_observed"]
        )

        # Track C Appium badge sync
        ios_spec = build_battery_thermal_telemetry_spec("ios")
        android_spec = build_battery_thermal_telemetry_spec("android")
        self.assertEqual(ios_spec["airgap_badge_text"], "HARD-LOCKED (UNMEASURED)")
        self.assertEqual(android_spec["airgap_badge_text"], "AIR-GAP 0 B OK")
        self.assertIn("OS TX UNSUPPORTED", android_spec["accepted_airgap_badge_texts"])

        # Pillar 3 schemas + stdlib load runner
        self.assertEqual(len(PERCY_SNAPSHOT_MANIFEST), 4)
        self.assertEqual(build_percy_integration_payload()["integrationType"], "web")
        self.assertEqual(build_percy_scan_payload()["projectName"], "Selfware-Pillar3-Visual")
        self.assertEqual(build_percy_approval_payload("bld1")["action"], "approve")
        self.assertEqual(
            build_start_accessibility_scan_payload(
                name="phi_wcag",
                page_url="http://127.0.0.1:7777/phi/",
            )["wcagVersion"],
            "wcag22aa",
        )
        self.assertEqual(build_fetch_accessibility_issues_payload(scan_id="sc_1")["scanId"], "sc_1")
        self.assertTrue(
            evaluate_wcag_dom_audit(
                {
                    "lang": "en",
                    "title": "Phi",
                    "imagesMissingAlt": [],
                    "unnamedButtons": 0,
                    "unlabeledInputs": 0,
                    "landmarksCount": 1,
                    "duplicateIds": [],
                    "horizontalOverflow": False,
                }
            )["wcag_passed"]
        )
        self.assertEqual(build_create_load_test_payload(name="k6_smoke")["testType"], "plu")
        self.assertIn("k6/http", render_k6_script())
        self.assertIn("HttpUser", render_locustfile())
        self.assertTrue(evaluate_load_sla(requests_total=5, error_rate_pct=0.0, p95_latency_ms=4.0)["sla_passed"])

        srv = ThreadingHTTPServer(("127.0.0.1", 0), _StrictLoopbackBackend)
        port = srv.server_address[1]
        thr = threading.Thread(target=srv.serve_forever, daemon=True)
        thr.start()
        try:
            res = run_http_load_benchmark(
                urls=[(f"http://127.0.0.1:{port}/health", {})],
                iterations=2,
                concurrency=1,
                prefer_aiohttp=False,
            )
            self.assertEqual(res["backend"], "urllib_threadpool")
            self.assertEqual(res["requests_total"], 2)
            self.assertTrue(res["sla_passed"])
        finally:
            srv.shutdown()
            srv.server_close()
            thr.join(timeout=2.0)

        # Pillar 4 schemas
        self.assertEqual(len(CANONICAL_PILLAR_TEST_CASES), 4)
        self.assertEqual(
            build_create_project_or_folder_payload(project_name="P", folder_name="F")["folder_name"],
            "F",
        )
        self.assertEqual(
            build_create_test_case_payload(
                project_identifier="PR-1",
                folder_id="1",
                name="Case",
                steps=[{"step": "s", "result": "r"}],
            )["project_identifier"],
            "PR-1",
        )
        self.assertEqual(
            build_create_test_run_payload(
                project_identifier="PR-1",
                run_name="Run",
                test_cases=["TC-1"],
            )["test_run"]["name"],
            "Run",
        )
        self.assertEqual(
            build_add_test_result_payload(
                project_identifier="PR-1",
                test_run_id="TR-1",
                test_case_id="TC-1",
            )["test_result"]["status"],
            "passed",
        )
        self.assertEqual(build_list_build_id_payload(project_name="P")["browserStackProjectName"], "P")
        self.assertEqual(build_fetch_build_insights_payload("b1")["buildId"], "b1")
        self.assertEqual(build_list_test_ids_payload("b1")["buildId"], "b1")
        self.assertEqual(build_fetch_rca_payload([1, 2, 3]), {"testId": [1, 2, 3]})
        self.assertEqual(build_get_failure_logs_payload(session_id="s1")["sessionId"], "s1")
        self.assertEqual(
            build_fetch_self_healed_selectors_payload(build_uuid="uuid-1"),
            {"buildUuid": "uuid-1"},
        )
        plan = build_prepare_self_healing_plan_payload(
            [
                {
                    "sessionId": "s1",
                    "locators": [
                        {
                            "original": {"strategy": "css", "value": ".old"},
                            "healed": {"strategy": "css", "value": ".new"},
                        }
                    ],
                }
            ]
        )
        rep = render_advisory_self_healing_report(plan)
        self.assertTrue(rep["advisory_only"])
        self.assertEqual(rep["mutated_files"], [])


if __name__ == "__main__":
    unittest.main()
