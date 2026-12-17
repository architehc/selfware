"""Tier 2 Boundary & Negative Opaque-Box Tests — Requirement R2: 4-Pillar BrowserStack & All-OS (F3, F4)."""

from __future__ import annotations

import json
import os
import shutil
import unittest
from pathlib import Path
from typing import Any, Dict, List

from tests.e2e_suite.r1_r4_harness import (
    ALL_PERIPHERAL_INTERFACES,
    IsolatedEnv,
    r1_r4_meta,
    run_cli,
    run_python_script,
    run_shell_script,
)


def _base_mobile_web_receipt(slug: str = "iphone_16_pro", os_name: str = "iOS") -> Dict[str, Any]:
    if os_name == "iOS":
        ua = (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) "
            "AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1"
        )
        nav_plat = "iPhone"
    else:
        ua = (
            "Mozilla/5.0 (Linux; Android 14; SM-S928B) "
            "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36"
        )
        nav_plat = "Linux armv8l"
    return {
        "slug": slug,
        "session_id": "bs_t2_sess_001",
        "kind": "mobile_web",
        "pillar": "web_automate",
        "os": os_name,
        "status": "passed",
        "probed_at_ms": 1765700000456,
        "horizontal_overflow": False,
        "phi_overlap_px": 0,
        "web_probe": {
            "userAgent": ua,
            "platform": nav_plat,
            "viewport": {"width": 402, "height": 874, "dpr": 3, "viewportClass": "flagship"},
            "horizontalOverflow": False,
            "phiOverlapPx": 0,
            "probed_at_ms": 1765700000456,
            "capabilities": {
                "webgpu": os_name != "iOS",
                "webassembly": True,
                "webaudio_pcm": True,
                "speech_synthesis": True,
                "webauthn_passkeys": True,
            },
        },
    }


def _build_restricted_bin_without_xcode(bin_dir: Path) -> str:
    """Create a symlinked PATH dir containing POSIX tools + python3, excluding xcodebuild/xcrun."""
    bin_dir.mkdir(parents=True, exist_ok=True)
    needed_tools = (
        "bash",
        "sh",
        "python3",
        "uname",
        "mkdir",
        "rmdir",
        "rm",
        "cp",
        "cat",
        "tr",
        "sed",
        "awk",
        "find",
        "grep",
        "sort",
        "tail",
        "head",
        "date",
        "dirname",
        "basename",
        "mktemp",
        "printf",
        "env",
        "git",
        "cut",
        "wc",
    )
    for tool in needed_tools:
        found = shutil.which(tool)
        if found:
            dst = bin_dir / tool
            if not dst.exists():
                os.symlink(found, str(dst))
    return str(bin_dir)


class TestTier2R2BrowserStack(unittest.TestCase):
    # ------------------------------------------------------------------
    # F3: Widget, Catalog, Serial & Prompt Boundary Cases (5 tests)
    # ------------------------------------------------------------------

    @r1_r4_meta(tier=2, req="R2", feature_id="F3", test_id="T2-R2-F3-01")
    def test_mobile_check_app_rejects_stale_grid_widget(self) -> None:
        spec = {
            "app_id": "stale_grid_app",
            "ui_nodes": [{"kind": "Grid", "children_count": 2, "respects_phi_safe_area": True}],
        }
        with IsolatedEnv("t2_r2_f3_01") as env:
            res = run_cli(
                ["mobile", "check-app", "-", "--json"],
                env=env,
                stdin_text=json.dumps(spec),
            )
            self.assertNotEqual(res.returncode, 0, "stale 'Grid' widget must fail check-app")
            report = res.json()
            self.assertFalse(report["overall_ok"])
            self.assertTrue(
                any("Grid" in err for err in report["global_errors"]),
                f"expected 'Grid' rejection in global_errors: {report['global_errors']}",
            )

    @r1_r4_meta(tier=2, req="R2", feature_id="F3", test_id="T2-R2-F3-02")
    def test_mobile_check_app_rejects_unknown_widget_empty_app_and_malformed_json(self) -> None:
        with IsolatedEnv("t2_r2_f3_02") as env:
            # 1. Unknown widget + empty app_id
            bad_spec = {
                "app_id": "",
                "ui_nodes": [{"kind": "NonexistentCarousel3D", "children_count": 1}],
            }
            res1 = run_cli(
                ["mobile", "check-app", "-", "--json"],
                env=env,
                stdin_text=json.dumps(bad_spec),
            )
            self.assertNotEqual(res1.returncode, 0)
            rep1 = res1.json()
            self.assertFalse(rep1["overall_ok"])
            self.assertGreaterEqual(len(rep1["global_errors"]), 2)

            # 2. Malformed JSON must fail cleanly without panic
            res2 = run_cli(
                ["mobile", "check-app", "-", "--json"],
                env=env,
                stdin_text="{broken-json",
            )
            self.assertNotEqual(res2.returncode, 0)
            self.assertNotIn("panicked at", res2.stderr)
            self.assertIn("invalid MobileAppAuditSpec JSON", res2.stderr)

    @r1_r4_meta(tier=2, req="R2", feature_id="F3", test_id="T2-R2-F3-03")
    def test_probe_adb_rejects_flag_like_serial_injection(self) -> None:
        with IsolatedEnv("t2_r2_f3_03") as env:
            # 1. Python script `--serial=-Hbad` (direct operand validation) + `--serial -Hbad`
            py_eq = run_python_script(
                "scripts/mobile_device_matrix.py",
                ["probe-adb", "--serial=-Hbad"],
                env=env,
            )
            self.assertNotEqual(py_eq.returncode, 0)
            py_obj = py_eq.json()
            self.assertFalse(py_obj["ok"])
            self.assertFalse(py_obj["verified_live"])
            self.assertEqual(py_obj["measurement_source"], "invalid_serial_operand")

            py_sep = run_python_script(
                "scripts/mobile_device_matrix.py",
                ["probe-adb", "--serial", "-Hbad"],
                env=env,
            )
            self.assertNotEqual(py_sep.returncode, 0)

            # 2. Rust CLI `selfware mobile probe-adb --serial=-Hbad --json`
            cli_res = run_cli(["mobile", "probe-adb", "--serial=-Hbad", "--json"], env=env)
            self.assertNotEqual(cli_res.returncode, 0)
            cli_obj = cli_res.json()
            self.assertFalse(cli_obj["ok"])
            self.assertFalse(cli_obj["verified_live"])
            self.assertEqual(cli_obj["measurement_source"], "invalid_serial_operand")

    @r1_r4_meta(tier=2, req="R2", feature_id="F3", test_id="T2-R2-F3-04")
    def test_mobile_prompt_max_tokens_1_fails_closed_cleanly_without_panic(self) -> None:
        with IsolatedEnv("t2_r2_f3_04") as env:
            cli_res = run_cli(["mobile", "prompt", "--max-tokens", "1", "--json"], env=env)
            self.assertNotEqual(cli_res.returncode, 0, "--max-tokens 1 must fail closed")
            self.assertNotIn("panicked at", cli_res.stderr)
            cli_obj = cli_res.json()
            self.assertFalse(cli_obj["fits"])
            self.assertGreater(cli_obj["shortfall_tokens"], 0)
            self.assertIsNone(cli_obj.get("prompt"))

            py_res = run_python_script(
                "scripts/mobile_device_matrix.py",
                ["prompt", "--max-tokens", "1", "--json"],
                env=env,
            )
            self.assertNotEqual(py_res.returncode, 0)
            py_obj = json.loads(py_res.stderr)
            self.assertFalse(py_obj["fits"])
            self.assertGreater(py_obj["shortfall_tokens"], 0)

    @r1_r4_meta(tier=2, req="R2", feature_id="F3", test_id="T2-R2-F3-05")
    def test_ios_safari_horizontal_overflow_and_phi_overlap_flagged_fail_closed(self) -> None:
        r_overflow = _base_mobile_web_receipt("iphone_16_pro", "iOS")
        r_overflow["session_id"] = "bs_ios_overflow_1"
        r_overflow["horizontal_overflow"] = True
        r_overflow["web_probe"]["horizontalOverflow"] = True

        r_phi = _base_mobile_web_receipt("iphone_15", "iOS")
        r_phi["session_id"] = "bs_ios_phi_1"
        r_phi["phi_overlap_px"] = 18
        r_phi["web_probe"]["phiOverlapPx"] = 18

        with IsolatedEnv("t2_r2_f3_05") as env:
            res = run_cli(
                ["mobile", "ingest-browserstack", "-", "--json"],
                env=env,
                stdin_text=json.dumps([r_overflow, r_phi]),
            )
            self.assertNotEqual(res.returncode, 0)
            payload = res.json()
            self.assertFalse(payload["ok"])
            self.assertEqual(payload["ingestion"]["accepted_count"], 0)
            self.assertEqual(payload["ingestion"]["rejected_count"], 2)
            reasons = " | ".join(r["reason"].lower() for r in payload["ingestion"]["rejections"])
            self.assertIn("overflow", reasons)
            self.assertIn("phi", reasons)

    # ------------------------------------------------------------------
    # F4: Receipt Honesty & Strict Simulator Gate Failures (5 tests)
    # ------------------------------------------------------------------

    @r1_r4_meta(tier=2, req="R2", feature_id="F4", test_id="T2-R2-F4-01")
    def test_ingest_browserstack_rejects_omitted_or_null_overflow_and_phi_overlap(self) -> None:
        r_no_overflow = _base_mobile_web_receipt("iphone_16_pro", "iOS")
        r_no_overflow["session_id"] = "bs_null_ov_1"
        r_no_overflow["horizontal_overflow"] = None

        r_no_phi = _base_mobile_web_receipt("iphone_15", "iOS")
        r_no_phi["session_id"] = "bs_null_phi_1"
        del r_no_phi["phi_overlap_px"]

        r_desk_null = {
            "slug": "windows_11_desktop",
            "session_id": "bs_desk_null_1",
            "kind": "desktop_web",
            "pillar": "web_automate",
            "os": "Windows",
            "status": "passed",
            "probed_at_ms": 1765700000456,
            "horizontal_overflow": None,
            "phi_overlap_px": 0,
            "web_probe": {"viewport": {"width": 1440, "height": 900, "dpr": 2}},
        }

        with IsolatedEnv("t2_r2_f4_01") as env:
            res = run_cli(
                ["mobile", "ingest-browserstack", "-", "--json"],
                env=env,
                stdin_text=json.dumps([r_no_overflow, r_no_phi, r_desk_null]),
            )
            self.assertNotEqual(res.returncode, 0)
            payload = res.json()
            self.assertEqual(payload["ingestion"]["accepted_count"], 0)
            self.assertEqual(payload["ingestion"]["rejected_count"], 3)

    @r1_r4_meta(tier=2, req="R2", feature_id="F4", test_id="T2-R2-F4-02")
    def test_ingest_browserstack_rejects_platform_ua_mismatch_and_linux_cloud_claim(self) -> None:
        # 1. Android UA on iphone_16_pro
        r_bad_ios = _base_mobile_web_receipt("iphone_16_pro", "iOS")
        r_bad_ios["session_id"] = "bs_mismatch_ios_1"
        r_bad_ios["web_probe"]["userAgent"] = (
            "Mozilla/5.0 (Linux; Android 14; Pixel 9) AppleWebKit/537.36 Chrome/130.0.0.0 Mobile Safari/537.36"
        )
        r_bad_ios["web_probe"]["platform"] = "Linux armv8l"

        # 2. iPhone UA on samsung_galaxy_s24_ultra
        r_bad_android = _base_mobile_web_receipt("samsung_galaxy_s24_ultra", "Android")
        r_bad_android["session_id"] = "bs_mismatch_and_1"
        r_bad_android["web_probe"]["userAgent"] = (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Safari/604.1"
        )
        r_bad_android["web_probe"]["platform"] = "iPhone"

        # 3. Linux claiming browserstack_cloud provenance (0 Linux rows on BrowserStack)
        r_bad_linux = {
            "slug": "linux_desktop",
            "session_id": "bs_fake_linux_1",
            "kind": "desktop_web",
            "pillar": "web_automate",
            "os": "Linux (local/container)",
            "status": "passed",
            "probed_at_ms": 1765700000456,
            "horizontal_overflow": False,
            "phi_overlap_px": 0,
            "provenance": "browserstack_cloud",
            "runner": "browserstack_automate",
            "web_probe": {"viewport": {"width": 1920, "height": 1080, "dpr": 1}},
        }

        with IsolatedEnv("t2_r2_f4_02") as env:
            res = run_cli(
                ["mobile", "ingest-browserstack", "-", "--json"],
                env=env,
                stdin_text=json.dumps([r_bad_ios, r_bad_android, r_bad_linux]),
            )
            self.assertNotEqual(res.returncode, 0)
            payload = res.json()
            self.assertEqual(payload["ingestion"]["accepted_count"], 0)
            self.assertEqual(payload["ingestion"]["rejected_count"], 3)

    @r1_r4_meta(tier=2, req="R2", feature_id="F4", test_id="T2-R2-F4-03")
    def test_ingest_browserstack_rejects_zero_viewport_missing_session_failed_and_missing_caps(self) -> None:
        r_zero_vp = _base_mobile_web_receipt("iphone_16_pro", "iOS")
        r_zero_vp["session_id"] = "bs_zero_vp"
        r_zero_vp["web_probe"]["viewport"] = {"width": 0, "height": 0, "dpr": 3}

        r_no_sess = _base_mobile_web_receipt("iphone_15", "iOS")
        r_no_sess["session_id"] = ""

        r_failed = _base_mobile_web_receipt("iphone_14", "iOS")
        r_failed["session_id"] = "bs_failed_1"
        r_failed["status"] = "failed"

        r_no_caps = _base_mobile_web_receipt("samsung_galaxy_s24_ultra", "Android")
        r_no_caps["session_id"] = "bs_no_caps_1"
        r_no_caps["web_probe"]["capabilities"] = {
            "webgpu": False,
            "webassembly": False,
            "webaudio_pcm": False,
            "speech_synthesis": True,
            "webauthn_passkeys": False,
        }

        with IsolatedEnv("t2_r2_f4_03") as env:
            res = run_cli(
                ["mobile", "ingest-browserstack", "-", "--json"],
                env=env,
                stdin_text=json.dumps([r_zero_vp, r_no_sess, r_failed, r_no_caps]),
            )
            self.assertNotEqual(res.returncode, 0)
            payload = res.json()
            self.assertEqual(payload["ingestion"]["accepted_count"], 0)
            self.assertEqual(payload["ingestion"]["rejected_count"], 4)

    @r1_r4_meta(tier=2, req="R2", feature_id="F4", test_id="T2-R2-F4-04")
    def test_ingest_browserstack_rejects_incomplete_12_interface_hal_inventory(self) -> None:
        incomplete_ifaces = [
            {"interface": iface, "availability": "available", "permission": "granted"}
            for iface in ALL_PERIPHERAL_INTERFACES[:-1]  # 11 interfaces instead of 12
        ]
        r_incomplete = {
            "slug": "samsung_galaxy_s24_ultra",
            "session_id": "bs_hal_11_001",
            "kind": "app_automate",
            "pillar": "app_automate",
            "os": "Android",
            "status": "passed",
            "probed_at_ms": 1765700000456,
            "peripheral_inventory": {
                "slug": "samsung_galaxy_s24_ultra",
                "platform": "android",
                "probed_at_ms": 1765700000456,
                "airgap_verified": True,
                "verified_live": True,
                "interfaces": incomplete_ifaces,
            },
        }
        with IsolatedEnv("t2_r2_f4_04") as env:
            res = run_cli(
                ["mobile", "ingest-browserstack", "-", "--json"],
                env=env,
                stdin_text=json.dumps([r_incomplete]),
            )
            self.assertNotEqual(res.returncode, 0)
            payload = res.json()
            self.assertEqual(payload["ingestion"]["accepted_count"], 0)
            self.assertEqual(payload["ingestion"]["rejected_count"], 1)
            self.assertIn("12-interface", payload["ingestion"]["rejections"][0]["reason"])

    @r1_r4_meta(tier=2, req="R2", feature_id="F4", test_id="T2-R2-F4-05")
    def test_mobile_simulator_validation_strict_ios_without_xcodebuild_exits_nonzero(self) -> None:
        with IsolatedEnv("t2_r2_f4_05") as env:
            restricted_path = _build_restricted_bin_without_xcode(env.root / "no_xcode_bin")
            artifacts = env.workdir / "strict_ios_artifacts"
            res = run_shell_script(
                "scripts/mobile_simulator_validation.sh",
                ["--strict", "--ios", "--artifacts-dir", str(artifacts)],
                env=env,
                extra_env={"PATH": restricted_path, "DEVELOPER_DIR": "/nonexistent_xcode"},
                timeout_s=30.0,
            )
            self.assertNotEqual(
                res.returncode,
                0,
                "--strict --ios without xcodebuild MUST fail closed (never exit 0)",
            )
