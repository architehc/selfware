#!/usr/bin/env python3
"""Hermetic bare-venv stdlib-only unit tests for Invisible Forces & Smart Coach BrowserStack Harness."""

from __future__ import annotations

import base64
import contextlib
import io
import json
import os
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_browserstack_invisible_forces_and_coach as if_bs  # noqa: E402
import run_browserstack_realworld_conditions as rw  # noqa: E402
import run_browserstack_wave9_visual_craft as wave9  # noqa: E402


SAMPLE_CATALOG = [
    {"os": "android", "device": "Google Pixel 9 Pro", "os_version": "15.0", "realMobile": True},
    {"os": "android", "device": "Samsung Galaxy S25 Ultra", "os_version": "15.0", "realMobile": True},
    {"os": "android", "device": "OnePlus 12R", "os_version": "14.0", "realMobile": True},
    {"os": "ios", "device": "iPhone 16 Pro Max", "os_version": "18", "realMobile": True},
    {"os": "ios", "device": "iPhone 16e", "os_version": "18.3", "realMobile": True},
    {"os": "ios", "device": "iPhone 15", "os_version": "17", "realMobile": True},
]


class TestCredentialHygieneAndMcpFallback(unittest.TestCase):
    def test_01_env_only_stays_strict_and_mcp_fallback_works_in_memory(self) -> None:
        clean_env = {
            k: v
            for k, v in os.environ.items()
            if k not in ("BROWSERSTACK_USERNAME", "BROWSERSTACK_ACCESS_KEY", "BS_USER", "BS_KEY")
        }
        with tempfile.TemporaryDirectory() as td:
            tmp = pathlib.Path(td)
            cfg1 = tmp / "missing_mcp.json"
            cfg2 = tmp / "mcp_config.json"
            cfg2.write_text(
                json.dumps(
                    {
                        "mcpServers": {
                            "browserstack": {
                                "env": {
                                    "BROWSERSTACK_USERNAME": "mcp_u_1",
                                    "BROWSERSTACK_ACCESS_KEY": "mcp_k_2",
                                }
                            }
                        }
                    }
                ),
                encoding="utf-8",
            )

            with mock.patch.dict(os.environ, clean_env, clear=True):
                # load_credentials_from_env MUST still raise RuntimeError!
                with self.assertRaises(RuntimeError):
                    rw.load_credentials_from_env()

                # allow_mcp_fallback=False MUST raise RuntimeError even when cfg2 exists
                with self.assertRaises(RuntimeError):
                    if_bs.load_browserstack_credentials((cfg1, cfg2), allow_mcp_fallback=False)

                # allow_mcp_fallback=True reads cfg2 cleanly
                u, k = if_bs.load_browserstack_credentials((cfg1, cfg2), allow_mcp_fallback=True)
                self.assertEqual((u, k), ("mcp_u_1", "mcp_k_2"))

            # Env overrides mcp_config.json
            env_with_creds = dict(clean_env)
            env_with_creds["BROWSERSTACK_USERNAME"] = "env_u"
            env_with_creds["BROWSERSTACK_ACCESS_KEY"] = "env_k"
            with mock.patch.dict(os.environ, env_with_creds, clear=True):
                u2, k2 = if_bs.load_browserstack_credentials((cfg1, cfg2), allow_mcp_fallback=True)
                self.assertEqual((u2, k2), ("env_u", "env_k"))

    def test_02_sanitize_text_redacts_secrets_and_headers(self) -> None:
        u = "secret_user_abc"
        k = "secret_key_xyz"
        b64 = base64.b64encode(f"{u}:{k}".encode("utf-8")).decode("ascii")
        dirty = f"user={u} key={k} Authorization: Basic {b64} https://{u}:{k}@api-cloud.browserstack.com"
        clean = if_bs.sanitize_text(dirty, user=u, key=k)
        self.assertNotIn(u, clean)
        self.assertNotIn(k, clean)
        self.assertNotIn(b64, clean)


class TestPayloadsBatchingAndRealWorldConditions(unittest.TestCase):
    def test_03_batch_size_clamped_to_max_two(self) -> None:
        self.assertEqual(if_bs.clamp_batch_size(10), 2)
        self.assertEqual(if_bs.clamp_batch_size(0), 1)
        self.assertEqual(if_bs.clamp_batch_size(2), 2)

        slots = [
            {"platform": "android", "resolved_device": "Dev1-15.0"},
            {"platform": "android", "resolved_device": "Dev2-15.0"},
            {"platform": "android", "resolved_device": "Dev3-15.0"},
        ]
        batches = if_bs.plan_execution_batches(slots, "android", batch_size=99)
        self.assertEqual([len(b) for b in batches], [2, 1])

    def test_04_ios_airplane_normalized_to_no_network_and_apple_pay_conditions(self) -> None:
        and_payload = if_bs.build_invisible_forces_build_payload(
            platform="android",
            devices=["Google Pixel 9 Pro-15.0"],
            network_profile="airplane-mode",
            gps_location="47.3769,8.5417",
            enable_biometric=True,
            sim_carrier="no-sim",
            low_battery_pct=12,
        )
        ios_payload = if_bs.build_invisible_forces_build_payload(
            platform="ios",
            devices=["iPhone 16 Pro Max-18"],
            network_profile="airplane-mode",
            gps_location="47.3769,8.5417",
            enable_biometric=True,
            enable_apple_pay=True,
            sim_carrier="no-sim",
            low_battery_pct=12,
        )
        self.assertEqual(and_payload["networkProfile"], "airplane-mode")
        self.assertEqual(
            and_payload["class"],
            ["design.selfware.substrate.InvisibleForcesAndCoachInstrumentedTest"],
        )
        self.assertTrue(and_payload["enableBiometric"])
        self.assertEqual(and_payload["gpsLocation"], "47.3769,8.5417")
        self.assertFalse(and_payload["networkLogs"])

        self.assertEqual(ios_payload["networkProfile"], "no-network")
        self.assertEqual(
            ios_payload["only-testing"],
            ["SelfwareSubstrateRealDeviceUITests/InvisibleForcesAndCoachRealDeviceUITests"],
        )
        self.assertTrue(ios_payload["applePay"])
        self.assertTrue(ios_payload["enableBiometric"])
        self.assertEqual(ios_payload["environmentVariables"]["SELFWARE_SIM_SHEET"], "invisible_forces_coach")
        self.assertEqual(ios_payload["environmentVariables"]["SELFWARE_LOW_BATTERY_PCT"], "12")

        prof = rw.build_apple_pay_and_device_conditions_profile(
            platform="ios",
            devices=["iPhone 16 Pro Max-18"],
            network_profile="airplane-mode",
            sim_carrier="no-sim",
            low_battery_pct=10,
        )
        self.assertTrue(prof["verification_contract"]["ios_airplane_normalized_to_no_network"])
        self.assertTrue(prof["verification_contract"]["requires_apple_pay_passkit_airgap_guard"])
        self.assertEqual(prof["device_conditions"]["networkProfile"], "no-network")
        self.assertTrue(prof["device_conditions"]["low_battery_saver_active"])


class TestReceiptParsingTrustStateAndDryRun(unittest.TestCase):
    def test_05_receipt_parser_verifies_zero_egress_and_catches_violations(self) -> None:
        android_good = [
            "I/InvisibleForcesCoachTest: TrafficStats UID TX delta=0 B (InvisibleForcesAndCoach)",
            'I/InvisibleForcesCoachTest: SELFWARE_INVISIBLE_FORCES_RECEIPT:{"suite":"invisible_forces_and_coach_android","platform":"android","ambient_egress_bytes":0,"cloud_egress_bytes":0,"zero_egress_verified":true,"rf_tx_refusal_verified":true,"nyquist_16k_vs_48k_verified":true,"ble_wifi_ocr_quarantine_verified":true,"smart_coach_snooze_undo_burn_verified":true,"touch_target_violations_count":0,"clipped_elements_count":0}',
        ]
        res_a = if_bs.parse_invisible_forces_logs(android_good, platform="android")
        self.assertTrue(res_a["zero_egress_verified"])
        self.assertEqual(res_a["ambient_egress_bytes"], 0)
        self.assertEqual(res_a["violations"], [])

        ios_good = [
            'SELFWARE_INVISIBLE_FORCES_RECEIPT:{"suite":"invisible_forces_and_coach_ios","platform":"ios","ambient_egress_bytes":0,"cloud_egress_bytes":0,"zero_egress_verified":true,"assertions":{"rf_tx_fail_closed_verified":true,"nyquist_honesty_verified":true,"quarantine_fences_verified":true,"smart_coach_undo_verified":true,"apple_pay_airgap_guard_verified":true,"zero_cloud_egress":true,"clipped_elements_count":0,"touch_target_violations_count":0}}'
        ]
        res_i = if_bs.parse_invisible_forces_logs(ios_good, platform="ios")
        self.assertTrue(res_i["zero_egress_verified"])
        self.assertEqual(res_i["violations"], [])

        bad_logs = [
            "TrafficStats UID TX delta=128 B",
            'SELFWARE_INVISIBLE_FORCES_RECEIPT:{"platform":"android","ambient_egress_bytes":128,"rf_tx_refusal_verified":false,"touch_target_violations_count":2}',
        ]
        res_bad = if_bs.parse_invisible_forces_logs(bad_logs, platform="android")
        self.assertFalse(res_bad["zero_egress_verified"])
        self.assertGreaterEqual(len(res_bad["violations"]), 3)

        missing_proof = if_bs.parse_invisible_forces_logs(["no receipt here"], platform="ios")
        self.assertFalse(missing_proof["zero_egress_verified"])

    def test_06_honest_trust_state_and_contact_sheet_and_cli_dry_run(self) -> None:
        s_ok = if_bs.build_summary(
            mode="live",
            resolved_slots=[],
            builds=[],
            records=[
                {"session_status": "passed", "zero_egress_verified": True},
                {"session_status": "passed", "zero_egress_verified": True},
            ],
        )
        self.assertEqual(s_ok["trust_state"], "live_real_device_verified")

        s_bad = if_bs.build_summary(
            mode="live",
            resolved_slots=[],
            builds=[],
            records=[
                {"session_status": "passed", "zero_egress_verified": True},
                {"session_status": "passed", "zero_egress_verified": False},
            ],
        )
        self.assertEqual(s_bad["trust_state"], "live_partial_or_failed")

        with tempfile.TemporaryDirectory() as td:
            tmp = pathlib.Path(td)
            cat_file = tmp / "catalog.json"
            cat_file.write_text(json.dumps(SAMPLE_CATALOG), encoding="utf-8")
            out_dir = tmp / "out"

            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = if_bs.main(
                    [
                        "--dry-run",
                        "--catalog-file",
                        str(cat_file),
                        "--output-dir",
                        str(out_dir),
                        "--batch-size",
                        "8",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertIn("batch_size=2", buf.getvalue())

            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["trust_state"], "dry_run_catalog_resolved")
            self.assertEqual(summary["concurrency_limit"], 2)
            self.assertEqual(summary["live_uploads_performed"], 0)
            self.assertEqual(summary["devices_total"], 4)
            self.assertTrue((out_dir / "report.md").is_file())
            sheet_path = out_dir / "invisible_forces_real_device_contact_sheet.png"
            self.assertTrue(sheet_path.is_file())
            decoded = wave9.decode_png_bytes(sheet_path.read_bytes())
            self.assertGreater(decoded.width, 800)
            self.assertGreater(decoded.height, 400)

    def test_07_merge_platform_results_preserves_passing_slots(self) -> None:
        existing = {
            "resolved_slots": [
                {"slot_id": "ios_iphone_flagship", "resolved_device": "iPhone 16 Pro Max-18"},
                {"slot_id": "ios_iphone_compact", "resolved_device": "iPhone 16e-18"},
            ],
            "builds": [{"build_id": "old_b1"}],
            "records": [
                {"slot_id": "ios_iphone_flagship", "device_key": "iPhone 16 Pro Max-18", "session_status": "running", "zero_egress_verified": False},
                {"slot_id": "ios_iphone_compact", "device_key": "iPhone 16e-18", "session_status": "passed", "zero_egress_verified": True},
            ],
        }
        m_res, m_builds, m_recs = if_bs.merge_platform_results(
            existing,
            [{"slot_id": "ios_iphone_flagship", "resolved_device": "iPhone 16 Pro-18"}],
            [{"build_id": "new_b2"}],
            [{"slot_id": "ios_iphone_flagship", "device_key": "iPhone 16 Pro-18", "session_status": "passed", "zero_egress_verified": True}],
            preserve_passing=True,
        )
        by_slot = {r["slot_id"]: r for r in m_recs}
        self.assertEqual(by_slot["ios_iphone_compact"]["device_key"], "iPhone 16e-18")
        self.assertEqual(by_slot["ios_iphone_compact"]["session_status"], "passed")
        self.assertEqual(by_slot["ios_iphone_flagship"]["device_key"], "iPhone 16 Pro-18")
        self.assertEqual(by_slot["ios_iphone_flagship"]["session_status"], "passed")
        self.assertEqual(len(m_builds), 2)
        self.assertEqual(len(m_res), 2)


if __name__ == "__main__":
    unittest.main()
