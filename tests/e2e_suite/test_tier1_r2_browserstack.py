"""Tier 1 Happy-Path Opaque-Box Tests — Requirement R2: 4-Pillar BrowserStack & All-OS (F3, F4)."""

from __future__ import annotations

import base64
import json
import os
import shutil
import subprocess
import unittest
import urllib.request
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

from tests.e2e_suite.r1_r4_harness import (
    ALL_BROWSERSTACK_RECEIPT_KINDS,
    ALL_PERIPHERAL_INTERFACES,
    CANONICAL_27_UI_WIDGETS,
    DEFAULT_MOBILE_FLEET_SLUGS,
    REPO_ROOT,
    IsolatedEnv,
    MockBrowserStackServer,
    MockCanaryOpenAIServer,
    r1_r4_meta,
    run_cli,
    run_python_script,
    run_shell_script,
)


def _valid_12_interfaces(os_family: str) -> List[Dict[str, str]]:
    return [
        {
            "interface": iface,
            "availability": "hardware_absent" if (os_family == "iOS" and iface == "usb_host") else "available",
            "permission": "granted",
        }
        for iface in ALL_PERIPHERAL_INTERFACES
    ]


def _cli_valid_receipt(kind: str, os_family: str) -> Dict[str, Any]:
    """Build a valid receipt matching `selfware mobile ingest-browserstack` schema."""
    ts = 1765700000123
    if kind == "mobile_web":
        if os_family == "iOS":
            slug = "iphone_16_pro"
            ua = (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) "
                "AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1"
            )
            nav_plat = "iPhone"
        else:
            slug = "samsung_galaxy_s24_ultra"
            ua = (
                "Mozilla/5.0 (Linux; Android 14; SM-S928B) "
                "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36"
            )
            nav_plat = "Linux armv8l"
        return {
            "slug": slug,
            "session_id": f"bs_mobweb_{os_family.lower()}_001",
            "kind": "mobile_web",
            "pillar": "web_automate",
            "os": os_family,
            "status": "passed",
            "probed_at_ms": ts,
            "horizontal_overflow": False,
            "phi_overlap_px": 0,
            "web_probe": {
                "userAgent": ua,
                "platform": nav_plat,
                "viewport": {"width": 402, "height": 874, "dpr": 3, "viewportClass": "flagship"},
                "horizontalOverflow": False,
                "phiOverlapPx": 0,
                "probed_at_ms": ts,
                "capabilities": {
                    "webgpu": os_family != "iOS",
                    "webassembly": True,
                    "webaudio_pcm": True,
                    "speech_synthesis": True,
                    "webauthn_passkeys": True,
                },
            },
        }

    if kind == "app_automate":
        is_ios = os_family == "iOS"
        slug = "iphone_15" if is_ios else "samsung_galaxy_s24_ultra"
        plat = "ios" if is_ios else "android"
        return {
            "slug": slug,
            "session_id": f"bs_app_{plat}_001",
            "kind": "app_automate",
            "pillar": "app_automate",
            "os": os_family,
            "status": "passed",
            "probed_at_ms": ts,
            "peripheral_inventory": {
                "slug": slug,
                "platform": plat,
                "probed_at_ms": ts,
                "airgap_verified": True,
                "verified_live": True,
                "ram_mib": 8192,
                "ram_measured": True,
                "usb_host_supported": not is_ios,
                "strongbox_or_secure_enclave": True,
                "cameras": {
                    "camera_count": 3,
                    "has_back_camera": True,
                    "has_front_camera": True,
                    "has_torch": True,
                },
                "interfaces": _valid_12_interfaces(os_family),
            },
        }

    if kind == "desktop_web":
        is_linux = os_family == "Linux"
        os_val = "Linux (local/container)" if is_linux else ("OS X" if os_family == "macOS" else os_family)
        return {
            "slug": f"desktop_{os_family.lower()}_01",
            "session_id": f"bs_desk_{os_family.lower()}_001",
            "kind": "desktop_web",
            "pillar": "web_automate",
            "os": os_val,
            "status": "passed",
            "probed_at_ms": ts,
            "horizontal_overflow": False,
            "phi_overlap_px": 0,
            "provenance": "local_container" if is_linux else "browserstack_cloud",
            "runner": "local_or_container_playwright_chromium" if is_linux else "browserstack_automate",
            "web_probe": {
                "viewport": {"width": 1440, "height": 900, "dpr": 2},
                "horizontalOverflow": False,
                "phiOverlapPx": 0,
                "probed_at_ms": ts,
                "capabilities": {"webassembly": True, "webaudio_pcm": True},
            },
        }

    if kind == "accessibility":
        return {
            "slug": "a11y_windows_11",
            "session_id": "bs_a11y_001",
            "kind": "accessibility",
            "pillar": "accessibility",
            "os": "Windows" if os_family == "Windows" else os_family,
            "status": "passed",
            "probed_at_ms": ts,
            "metrics": {"wcag_passed": True, "critical_issues": 0, "serious_issues": 0},
        }

    if kind == "percy":
        return {
            "slug": "percy_osx_sequoia",
            "session_id": "bs_percy_001",
            "kind": "percy",
            "pillar": "percy",
            "os": "OS X",
            "status": "passed",
            "probed_at_ms": ts,
            "metrics": {"snapshots_count": 8, "diff_count": 0, "approved": True},
        }

    if kind == "load_test":
        return {
            "slug": "load_windows_11",
            "session_id": "bs_load_001",
            "kind": "load_test",
            "pillar": "load_test",
            "os": "Windows",
            "status": "passed",
            "probed_at_ms": ts,
            "metrics": {"requests_total": 250, "error_rate_pct": 0.0, "p95_latency_ms": 42.5},
        }

    return {
        "slug": "tm_osx_sonoma",
        "session_id": "bs_tm_001",
        "kind": "test_management",
        "pillar": "test_management",
        "os": "OS X",
        "status": "passed",
        "probed_at_ms": ts,
        "metrics": {
            "test_run_id": "tm_run_001",
            "test_case_id": "TC-001",
            "total_cases": 12,
            "passed_cases": 12,
            "failed_cases": 0,
        },
    }


def _http_bs(
    url: str,
    *,
    method: str = "GET",
    body: Optional[Dict[str, Any]] = None,
    user: str = "",
    key: str = "",
) -> Tuple[int, Any]:
    data = json.dumps(body).encode("utf-8") if body is not None else None
    headers: Dict[str, str] = {"Accept": "application/json"}
    if data is not None:
        headers["Content-Type"] = "application/json"
    if user or key:
        tok = base64.b64encode(f"{user}:{key}".encode("utf-8")).decode("ascii")
        headers["Authorization"] = f"Basic {tok}"
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=5.0) as resp:
            raw = resp.read().decode("utf-8")
            return int(getattr(resp, "status", 200)), json.loads(raw) if raw else None
    except urllib.error.HTTPError as exc:
        raw = exc.read().decode("utf-8", errors="replace")
        return int(exc.code), json.loads(raw) if raw.startswith("{") else raw


class TestTier1R2BrowserStack(unittest.TestCase):
    # ------------------------------------------------------------------
    # F3: 27-Widget Parity, Live Catalog & iOS Safari Caps (5 tests)
    # ------------------------------------------------------------------

    @r1_r4_meta(tier=1, req="R2", feature_id="F3", test_id="T1-R2-F3-01")
    def test_mobile_fleet_json_aligned_catalog_and_honest_provenance(self) -> None:
        with IsolatedEnv("t1_r2_f3_01") as env:
            cli_fleet = run_cli(["mobile", "fleet", "--json"], env=env).assert_ok().json()
            self.assertTrue(cli_fleet.get("ok"))
            self.assertEqual(cli_fleet.get("device_count"), 10)
            devs = cli_fleet["devices"]
            self.assertNotIn("samsung_galaxy_z_fold_6", devs)
            self.assertIn("samsung_galaxy_tab_s10_plus", devs)
            self.assertEqual(set(devs.keys()), set(DEFAULT_MOBILE_FLEET_SLUGS))
            self.assertIn("iphone_se_2022", devs)
            self.assertEqual(devs["iphone_se_2022"]["os_version"], "17")
            for slug, inv in devs.items():
                self.assertFalse(inv["verified_live"], f"{slug} static spec must not claim verified_live")
                self.assertEqual(inv["measurement_source"], "reference_spec_unprobed", slug)

            py_fleet = (
                run_python_script("scripts/mobile_device_matrix.py", ["fleet"], env=env)
                .assert_ok("scripts/mobile_device_matrix.py fleet failed")
                .json()
            )
            self.assertEqual(py_fleet.get("device_count"), 10)
            py_devs = py_fleet["devices"]
            self.assertNotIn("samsung_galaxy_z_fold_6", py_devs)
            self.assertIn("samsung_galaxy_tab_s10_plus", py_devs)
            self.assertEqual(set(py_devs.keys()), set(DEFAULT_MOBILE_FLEET_SLUGS))
            self.assertEqual(py_devs["iphone_se_2022"]["os_version"], "17")
            for slug, inv in py_devs.items():
                self.assertFalse(inv["verified_live"], slug)

    @r1_r4_meta(tier=1, req="R2", feature_id="F3", test_id="T1-R2-F3-02")
    def test_mobile_prompt_json_and_device_matrix_exact_27_widgets(self) -> None:
        with IsolatedEnv("t1_r2_f3_02") as env:
            cli_prompt = run_cli(["mobile", "prompt", "--json"], env=env).assert_ok().json()
            self.assertTrue(cli_prompt.get("fits"))
            cli_text = cli_prompt["prompt"]
            self.assertIn("27 Native 120 Hz Widgets", cli_text)
            widget_line = next(
                (ln for ln in cli_text.splitlines() if "Native 120 Hz Widgets" in ln),
                "",
            )
            self.assertNotIn("Grid", widget_line)
            for w in CANONICAL_27_UI_WIDGETS:
                self.assertIn(w, widget_line, f"CLI prompt missing canonical widget {w}")

            py_prompt = (
                run_python_script("scripts/mobile_device_matrix.py", ["prompt", "--json"], env=env)
                .assert_ok("mobile_device_matrix.py prompt --json failed")
                .json()
            )
            self.assertTrue(py_prompt.get("fits"))
            py_text = py_prompt["prompt"]
            self.assertIn("27 Native 120 Hz Widgets", py_text)
            py_widget_line = next(
                (ln for ln in py_text.splitlines() if "Native 120 Hz Widgets" in ln),
                "",
            )
            self.assertNotIn("Grid", py_widget_line)
            for w in CANONICAL_27_UI_WIDGETS:
                self.assertIn(w, py_widget_line, f"Python prompt missing canonical widget {w}")

    @r1_r4_meta(tier=1, req="R2", feature_id="F3", test_id="T1-R2-F3-03")
    def test_mobile_browserstack_plan_valid_iphone_android_caps_no_browser_version(self) -> None:
        with IsolatedEnv("t1_r2_f3_03") as env:
            for source_name, plan in (
                (
                    "selfware mobile browserstack-plan",
                    run_cli(["mobile", "browserstack-plan"], env=env).assert_ok().json(),
                ),
                (
                    "scripts/mobile_device_matrix.py browserstack-plan",
                    run_python_script("scripts/mobile_device_matrix.py", ["browserstack-plan"], env=env)
                    .assert_ok()
                    .json(),
                ),
            ):
                for batch in plan["app_automate_espresso_batches"] + plan["app_automate_xcuitest_batches"]:
                    self.assertLessEqual(len(batch), 3, f"{source_name} exceeded MCP batch size 3")
                targets = plan["automate_mobile_web_targets"]
                self.assertEqual(len(targets), 9, f"{source_name} expected 9 cloud mobile targets")
                slugs = {t["slug"] for t in targets}
                self.assertNotIn("samsung_galaxy_z_fold_6", slugs, source_name)
                self.assertIn("samsung_galaxy_tab_s10_plus", slugs, source_name)
                se = next(t for t in targets if t["slug"] == "iphone_se_2022")
                self.assertEqual(se["bstack:options"]["osVersion"], "17", source_name)

                for t in targets:
                    bopts = t["bstack:options"]
                    self.assertNotIn("browserVersion", t, source_name)
                    self.assertNotIn("browserVersion", bopts, source_name)
                    self.assertIn(str(bopts.get("realMobile")).lower(), ("true",), source_name)
                    if t["slug"].startswith("iphone"):
                        self.assertIn(t["browserName"], ("iphone", "ipad"), source_name)
                    else:
                        self.assertIn(t["browserName"], ("android", "samsung"), source_name)

    @r1_r4_meta(tier=1, req="R2", feature_id="F3", test_id="T1-R2-F3-04")
    def test_mobile_web_capability_probe_js_contains_overflow_and_phi_overlap(self) -> None:
        with IsolatedEnv("t1_r2_f3_04") as env:
            cli_plan = run_cli(["mobile", "browserstack-plan"], env=env).assert_ok().json()
            py_plan = (
                run_python_script("scripts/mobile_device_matrix.py", ["browserstack-plan"], env=env)
                .assert_ok()
                .json()
            )
            for label, plan in (("selfware", cli_plan), ("mobile_device_matrix.py", py_plan)):
                probe_js = plan["automate_mobile_web_targets"][0]["probe_script"]
                for token in (
                    "horizontalOverflow",
                    "phiOverlapPx",
                    "userAgent",
                    "platform",
                    "viewport",
                    "webassembly",
                    "webaudio_pcm",
                    "webauthn_passkeys",
                ):
                    self.assertIn(token, probe_js, f"{label} MOBILE_WEB_CAPABILITY_PROBE_JS missing {token}")

    @r1_r4_meta(tier=1, req="R2", feature_id="F3", test_id="T1-R2-F3-05")
    def test_mobile_check_app_passes_27_widget_spec_across_all_10_profiles(self) -> None:
        spec = {
            "app_id": "e2e_all_27_widgets_parity",
            "router_tools": ["create_micro_app", "run_micro_app_action"],
            "ui_nodes": [
                {
                    "kind": widget,
                    "children_count": 2,
                    "wrap_on_compact": widget == "HStack",
                    "respects_phi_safe_area": True,
                }
                for widget in CANONICAL_27_UI_WIDGETS
            ],
            "swl_actions": ["AppendRecord", "ComputeSummary"],
            "peripheral_commands": [{"cmd": "read_system_telemetry"}],
            "grants": [{"interface": "system_telemetry", "user_confirmed": True}],
            "solana_features": ["seed_vault_tee", "seeker_genesis_token"],
            "fallbacks": ["biometric_challenge", "webauthn_passkeys", "soft_perk_gate"],
            "model_tier": "tier1_router_only",
            "app_in_foreground": True,
        }
        with IsolatedEnv("t1_r2_f3_05") as env:
            res = run_cli(
                ["mobile", "check-app", "-", "--json"],
                env=env,
                stdin_text=json.dumps(spec),
            ).assert_ok("27-widget spec should pass across all 10 mobile profiles")
            report = res.json()
            self.assertTrue(report["overall_ok"], report)
            self.assertEqual(report["global_errors"], [])
            self.assertEqual(report["device_count"], 10)
            self.assertEqual(report["blocked_device_count"], 0)

    # ------------------------------------------------------------------
    # F4: Fail-Closed 4-Pillar Receipts & Simulator Gates (5 tests)
    # ------------------------------------------------------------------

    @r1_r4_meta(tier=1, req="R2", feature_id="F4", test_id="T1-R2-F4-01")
    def test_ingest_browserstack_accepts_all_7_receipt_kinds_with_verified_live(self) -> None:
        receipts = [
            _cli_valid_receipt("mobile_web", "iOS"),
            _cli_valid_receipt("app_automate", "Android"),
            _cli_valid_receipt("desktop_web", "Windows"),
            _cli_valid_receipt("accessibility", "Windows"),
            _cli_valid_receipt("percy", "macOS"),
            _cli_valid_receipt("load_test", "Windows"),
            _cli_valid_receipt("test_management", "macOS"),
        ]
        self.assertEqual({r["kind"] for r in receipts}, set(ALL_BROWSERSTACK_RECEIPT_KINDS))
        with IsolatedEnv("t1_r2_f4_01") as env:
            res = run_cli(
                ["mobile", "ingest-browserstack", "-", "--json"],
                env=env,
                stdin_text=json.dumps(receipts),
            ).assert_ok("valid 7-kind BrowserStack receipts rejected")
            payload = res.json()
            self.assertTrue(payload["ok"])
            self.assertEqual(payload["ingestion"]["accepted_count"], 7)
            self.assertEqual(payload["ingestion"]["rejected_count"], 0)
            vdevs = payload["verified_devices"]
            for slug_key, expected_prefix in (
                ("iphone_16_pro", "receipt_ingested:browserstack_web:"),
                ("samsung_galaxy_s24_ultra", "receipt_ingested:browserstack_app:"),
            ):
                entry = vdevs[slug_key]
                self.assertIs(entry["verified_live"], False, entry)
                self.assertIs(entry["ram_measured"], False, entry)
                self.assertIs(entry["airgap_verified"], False, entry)
                self.assertTrue(
                    str(entry.get("measurement_source", "")).startswith(expected_prefix),
                    entry,
                )

            # Forged contradiction receipt (`probed_at_ms: 0` + `airgap_verified: True` + `verified_live: True`)
            # must continue to be rejected fail-closed.
            forged = _cli_valid_receipt("app_automate", "Android")
            forged["session_id"] = "bs_forged_contradiction_001"
            forged["probed_at_ms"] = 0
            forged["peripheral_inventory"]["probed_at_ms"] = 0
            forged["peripheral_inventory"]["airgap_verified"] = True
            forged["peripheral_inventory"]["verified_live"] = True
            bad_res = run_cli(
                ["mobile", "ingest-browserstack", "-", "--json"],
                env=env,
                stdin_text=json.dumps([forged]),
            )
            self.assertNotEqual(bad_res.returncode, 0, "forged contradiction receipt must fail closed")
            bad_payload = bad_res.json()
            self.assertIs(bad_payload.get("ok"), False, bad_payload)
            self.assertEqual(bad_payload["ingestion"]["accepted_count"], 0)
            self.assertEqual(bad_payload["ingestion"]["rejected_count"], 1)

    @r1_r4_meta(tier=1, req="R2", feature_id="F4", test_id="T1-R2-F4-02")
    def test_ingest_browserstack_represents_all_5_os_families(self) -> None:
        receipts = [
            _cli_valid_receipt("desktop_web", "Linux"),
            _cli_valid_receipt("desktop_web", "Windows"),
            _cli_valid_receipt("desktop_web", "macOS"),
            _cli_valid_receipt("mobile_web", "iOS"),
            _cli_valid_receipt("app_automate", "Android"),
        ]
        with IsolatedEnv("t1_r2_f4_02") as env:
            res = run_cli(
                ["mobile", "ingest-browserstack", "-", "--json"],
                env=env,
                stdin_text=json.dumps(receipts),
            ).assert_ok("all-5 OS receipt ingestion failed")
            payload = res.json()
            self.assertEqual(payload["ingestion"]["accepted_count"], 5)
            self.assertEqual(payload["ingestion"]["rejected_count"], 0)
            oses = set(payload["ingestion"]["accepted_oses"].keys())
            for expected_os in ("Windows", "OS X", "iOS", "Android", "Linux (local/container)"):
                self.assertIn(expected_os, oses, f"missing OS family {expected_os} in {oses}")

    @r1_r4_meta(tier=1, req="R2", feature_id="F4", test_id="T1-R2-F4-03")
    def test_browserstack_local_tunnel_and_mock_4pillar_offline_flow(self) -> None:
        secret_key = "bs_mock_secret_987654"
        with IsolatedEnv("t1_r2_f4_03") as env:
            with MockCanaryOpenAIServer(mode="valid_completion") as local_srv:
                with MockBrowserStackServer(
                    require_auth=True,
                    expected_user="bs_e2e_user",
                    expected_key=secret_key,
                ) as bs:
                    # 1. Basic Auth enforced
                    c401, _ = _http_bs(f"{bs.base_url}/local/status")
                    self.assertEqual(c401, 401)

                    # 2. Local tunnel + localhost target health
                    c_loc, loc = _http_bs(f"{bs.base_url}/local/status", user="bs_e2e_user", key=secret_key)
                    self.assertEqual(c_loc, 200)
                    self.assertTrue(loc["running"])
                    c_h, h_body = _http_bs(local_srv.health_url)
                    self.assertEqual(c_h, 200)
                    self.assertEqual(h_body["status"], "ok")

                    # 3. Pillar 1 (Web Automate + Local), Pillar 2 (App Automate),
                    #    Pillar 3 (Percy / A11y / Load), Pillar 4 (Test Management)
                    c_w, w_sess = _http_bs(
                        f"{bs.base_url}/automate/sessions",
                        method="POST",
                        body={"browserName": "iphone", "bstack:options": {"local": True, "deviceName": "iPhone 16 Pro"}},
                        user="bs_e2e_user",
                        key=secret_key,
                    )
                    self.assertEqual(c_w, 200)
                    w_sid = w_sess["automation_session"]["hashed_id"]

                    c_up, up = _http_bs(
                        f"{bs.base_url}/app-automate/upload",
                        method="POST",
                        body={"url": "local-build"},
                        user="bs_e2e_user",
                        key=secret_key,
                    )
                    self.assertEqual(c_up, 200)
                    c_aa, aa_sess = _http_bs(
                        f"{bs.base_url}/app-automate/sessions",
                        method="POST",
                        body={"app": up["app_url"], "deviceName": "Samsung Galaxy S24 Ultra"},
                        user="bs_e2e_user",
                        key=secret_key,
                    )
                    self.assertEqual(c_aa, 200)
                    aa_sid = aa_sess["automation_session"]["hashed_id"]

                    _, percy = _http_bs(
                        f"{bs.base_url}/percy/builds",
                        method="POST",
                        body={"project": "selfware"},
                        user="bs_e2e_user",
                        key=secret_key,
                    )
                    _, a11y = _http_bs(
                        f"{bs.base_url}/accessibility/scans",
                        method="POST",
                        body={"url": local_srv.health_url},
                        user="bs_e2e_user",
                        key=secret_key,
                    )
                    _, load_r = _http_bs(
                        f"{bs.base_url}/load/runs",
                        method="POST",
                        body={"target": local_srv.health_url},
                        user="bs_e2e_user",
                        key=secret_key,
                    )
                    _, tm_r = _http_bs(
                        f"{bs.base_url}/test-management/runs",
                        method="POST",
                        body={"name": "e2e-4pillar"},
                        user="bs_e2e_user",
                        key=secret_key,
                    )

                    # Ensure no auth secrets recorded in server request logs
                    self.assertNotIn(secret_key, json.dumps(bs.requests))

                    # 4. Ingest receipts produced from the 4-pillar mock flow via CLI
                    r_mob = _cli_valid_receipt("mobile_web", "iOS")
                    r_mob["session_id"] = w_sid
                    r_app = _cli_valid_receipt("app_automate", "Android")
                    r_app["session_id"] = aa_sid
                    r_percy = _cli_valid_receipt("percy", "macOS")
                    r_percy["session_id"] = percy["percy_build_id"]
                    r_a11y = _cli_valid_receipt("accessibility", "Windows")
                    r_a11y["session_id"] = a11y["scan_id"]
                    r_load = _cli_valid_receipt("load_test", "Windows")
                    r_load["session_id"] = load_r["load_run_id"]
                    r_tm = _cli_valid_receipt("test_management", "macOS")
                    r_tm["session_id"] = tm_r["test_run_id"]

                    ingest = run_cli(
                        ["mobile", "ingest-browserstack", "-", "--json"],
                        env=env,
                        stdin_text=json.dumps([r_mob, r_app, r_percy, r_a11y, r_load, r_tm]),
                    ).assert_ok().json()
                    self.assertEqual(ingest["ingestion"]["accepted_count"], 6)
                    self.assertEqual(ingest["ingestion"]["rejected_count"], 0)

    @r1_r4_meta(tier=1, req="R2", feature_id="F4", test_id="T1-R2-F4-04")
    def test_playwright_bridge_policy_js_executes_offline(self) -> None:
        node_bin = shutil.which("node")
        self.assertIsNotNone(node_bin, "node binary required to run playwright_bridge_policy.test.js")
        with IsolatedEnv("t1_r2_f4_04") as env:
            proc = subprocess.run(
                [str(node_bin), "--test", "scripts/tests/playwright_bridge_policy.test.js"],
                cwd=str(REPO_ROOT),
                env=env.env_dict(),
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                timeout=30.0,
                check=False,
            )
            self.assertEqual(
                proc.returncode,
                0,
                f"node --test failed (rc={proc.returncode}):\nstdout={proc.stdout}\nstderr={proc.stderr}",
            )
            combined = proc.stdout + "\n" + proc.stderr
            self.assertNotIn("fail 1", combined.lower())

    @r1_r4_meta(tier=1, req="R2", feature_id="F4", test_id="T1-R2-F4-05")
    def test_mobile_simulator_validation_sh_help_and_rust_strict_contract(self) -> None:
        with IsolatedEnv("t1_r2_f4_05") as env:
            help_res = run_shell_script("scripts/mobile_simulator_validation.sh", ["--help"], env=env)
            help_res.assert_ok("mobile_simulator_validation.sh --help failed")
            for flag in ("--rust", "--macos", "--ios", "--android", "--strict"):
                self.assertIn(flag, help_res.stdout)

            artifacts = env.workdir / "mobile_val_artifacts"
            fake_bin = env.root / "mock_cargo_bin"
            fake_bin.mkdir(parents=True, exist_ok=True)
            fake_cargo = fake_bin / "cargo"
            fake_cargo.write_text(
                "#!/bin/sh\n"
                'echo "test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"\n'
                "exit 0\n",
                encoding="utf-8",
            )
            os.chmod(str(fake_cargo), 0o755)
            rust_env = {
                "PATH": f"{fake_bin}{os.pathsep}{os.environ.get('PATH', '/usr/bin:/bin')}",
            }
            rust_res = run_shell_script(
                "scripts/mobile_simulator_validation.sh",
                ["--rust", "--strict", "--artifacts-dir", str(artifacts)],
                env=env,
                extra_env=rust_env,
                timeout_s=30.0,
            )
            rust_res.assert_ok("mobile_simulator_validation.sh --rust --strict failed")
            report_fp = artifacts / "mobile_validation_report.json"
            self.assertTrue(report_fp.is_file(), f"missing report {report_fp}")
            report = json.loads(report_fp.read_text(encoding="utf-8"))
            self.assertEqual(report["overall_status"], "PASS")
            self.assertEqual(report["summary"]["skipped"], 0)
            self.assertEqual(report["summary"]["failed"], 0)
