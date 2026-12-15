#!/usr/bin/env python3
"""Unit tests for scripts/run_browserstack_qwen4_moe_offload_bench.py.

100% Python 3.9+ standard-library only (passes in bare `--without-pip` venv, zero network calls).
"""

from __future__ import annotations

import base64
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

import run_browserstack_qwen4_moe_offload_bench as mod  # noqa: E402


SAMPLE_CATALOG = [
    {"os": "android", "os_version": "16.0", "device": "Google Pixel 10 Pro", "realMobile": True},
    {"os": "android", "os_version": "15.0", "device": "Samsung Galaxy S25 Ultra", "realMobile": True},
    {"os": "android", "os_version": "15.0", "device": "Samsung Galaxy Tab S10 Plus", "realMobile": True},
    {"os": "android", "os_version": "11.0", "device": "Motorola Moto G71 5G", "realMobile": True},
    {"os": "android", "os_version": "17.0 beta", "device": "Google Pixel 11 Pro", "realMobile": True},
    {"os": "ios", "os_version": "18", "device": "iPhone 16 Pro Max", "realMobile": True},
    {"os": "ios", "os_version": "18", "device": "iPad Air 13 2025", "realMobile": True},
    {"os": "ios", "os_version": "18", "device": "iPhone 16e", "realMobile": True},
    {"os": "ios", "os_version": "17", "device": "iPhone 15", "realMobile": True},
    {"os": "android", "os_version": "14.0", "device": "Emulator Fake", "realMobile": False},
]


def _make_receipt(**overrides: object) -> dict:
    base = {
        "schema": "selfware-qwen4-moe-offload/1.0",
        "platform": "android",
        "model_target": mod.MODEL_TARGET,
        "device_model": "Google Pixel 10 Pro",
        "soc_model": "Tensor G5",
        "os_version": "Android 16 (API 36)",
        "cpu_cores": 8,
        "page_size_bytes": 16384,
        "total_ram_mb": 15565,
        "total_ram_gib": 15.2,
        "avail_ram_mb": 9800,
        "os_memory_ceiling_mb": 512,
        "os_memory_ceiling_source": "android_lmk_and_vm_heap",
        "lmk_threshold_mb": 216,
        "low_memory_flag": False,
        "jetsam_avail_mb": None,
        "process_rss_mb": 94.5,
        "free_flash_gib": 78.4,
        "total_flash_gib": 118.2,
        "slab_file_mib": 64,
        "flash_write_fsync_mb_s": 420.5,
        "cold_io_ms_per_token": 48.2,
        "cold_io_mb_s": 1659.75,
        "cold_io_us_per_expert": 150.6,
        "cold_mmap_ms_per_token": 22.4,
        "cold_mmap_mb_s": 3571.4,
        "cold_mmap_us_per_expert": 70.0,
        "lru25_hit_rate_pct": 74.8,
        "lru25_ms_per_token": 15.6,
        "lru25_effective_mb_s": 5128.2,
        "lru25_us_per_expert": 48.8,
        "lru50_hit_rate_pct": 88.2,
        "lru50_ms_per_token": 9.1,
        "lru50_effective_mb_s": 8791.2,
        "lru50_us_per_expert": 28.4,
        "iq2_s_layer_ms": 10.2,
        "iq2_s_cpu_gb_s": 0.196,
        "iq2_s_proj_40l_ms": 408.0,
        "proj_tok_s_cold": 2.19,
        "proj_tok_s_lru25": 2.36,
        "proj_tok_s_lru50": 2.40,
        "ple_ngram_mean_us": 46.5,
        "ple_ngram_p50_us": 42.0,
        "ple_ngram_p95_us": 74.0,
        "cloud_egress_bytes": 0,
        "egress_method": "android_traffic_stats_uid_tx",
        "zero_egress_verified": True,
        "local_without_ple_storage_ok": True,
        "verdict": "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE",
        "verdict_reason": "RAM 15.2 GiB >= 10 GiB & free flash 78.4 GiB >= 36 GiB",
    }
    base.update(overrides)
    return base


class TestQwen4MoEOffloadBench(unittest.TestCase):
    def test_credentials_loading_and_redaction(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            cfg = pathlib.Path(td) / "mcp.json"
            cfg.write_text(
                json.dumps(
                    {
                        "mcpServers": {
                            "browserstack": {
                                "env": {
                                    "BROWSERSTACK_USERNAME": "alice_user",
                                    "BROWSERSTACK_ACCESS_KEY": "secret+key/999",
                                }
                            }
                        }
                    }
                ),
                encoding="utf-8",
            )
            with mock.patch.dict(os.environ, {}, clear=True):
                u, k = mod.load_browserstack_credentials(mcp_config_path=cfg)
                self.assertEqual((u, k), ("alice_user", "secret+key/999"))

            b64 = base64.b64encode(b"alice_user:secret+key/999").decode("ascii")
            dirty = (
                f"https://alice_user:secret+key/999@api.bs.com/?auth_token=tok123&Signature=sig456\n"
                f"Authorization: Basic {b64}\nkey=secret+key/999"
            )
            clean = mod.sanitize_text(dirty, "alice_user", "secret+key/999")
            self.assertNotIn("alice_user", clean)
            self.assertNotIn("secret+key/999", clean)
            self.assertNotIn(b64, clean)
            self.assertNotIn("tok123", clean)
            self.assertNotIn("sig456", clean)

        with mock.patch.dict(os.environ, {}, clear=True):
            with self.assertRaises(RuntimeError):
                mod.load_browserstack_credentials(mcp_config_path=None, allow_mcp_fallback=False)

    def test_batch_size_guard(self) -> None:
        with self.assertRaises(ValueError):
            mod.main(["--dry-run", "--batch-size", "3"])
        with self.assertRaises(ValueError):
            mod.main(["--dry-run", "--batch-size", "0"])

    def test_catalog_parse_and_slot_resolution(self) -> None:
        catalog = mod.parse_devices_catalog(SAMPLE_CATALOG)
        self.assertEqual(len(catalog), 9)  # Emulator Fake excluded
        self.assertTrue(any(d.is_beta for d in catalog))
        resolved = mod.resolve_device_slots(mod.TARGET_DEVICE_SLOTS, catalog)
        self.assertEqual(len(resolved), 8)
        self.assertTrue(all(r["exact_match"] for r in resolved))
        # Android-only filtering
        resolved_and = mod.resolve_device_slots(mod.TARGET_DEVICE_SLOTS, catalog, platforms=["android"])
        self.assertEqual(len(resolved_and), 4)
        self.assertTrue(all(r["platform"] == "android" for r in resolved_and))

    def test_verdict_classification_matrix(self) -> None:
        v1, _ = mod.compute_qwen4_verdict(platform="android", total_ram_gib=15.2, free_flash_gib=62.0)
        self.assertEqual(v1, "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE")
        v2, _ = mod.compute_qwen4_verdict(platform="android", total_ram_gib=11.0, free_flash_gib=24.5)
        self.assertEqual(v2, "LOCAL_STORAGE_BLOCKED_NEEDS_36GB_FLASH")
        v3, _ = mod.compute_qwen4_verdict(platform="android", total_ram_gib=5.4, free_flash_gib=90.0)
        self.assertEqual(v3, "PAIRED_LAN_REQUIRED")
        v4, _ = mod.compute_qwen4_verdict(
            platform="ios", total_ram_gib=7.5, free_flash_gib=180.0, jetsam_avail_mb=3360
        )
        self.assertEqual(v4, "PAIRED_LAN_REQUIRED")
        v5, _ = mod.compute_qwen4_verdict(
            platform="ios", total_ram_gib=15.0, free_flash_gib=200.0, jetsam_avail_mb=3800
        )
        self.assertEqual(v5, "PAIRED_LAN_REQUIRED")

    def test_parse_android_and_ios_receipt_logs(self) -> None:
        and_rec = _make_receipt()
        ios_rec = _make_receipt(
            platform="ios",
            device_model="iPhone17,2",
            soc_model="D94AP",
            total_ram_mb=7631,
            total_ram_gib=7.452,
            jetsam_avail_mb=3360,
            os_memory_ceiling_mb=3360,
            os_memory_ceiling_source="ios_jetsam_os_proc_available_memory",
            free_flash_gib=215.4,
            egress_method="ios_posix_socket_fd_delta_offline",
            verdict="PAIRED_LAN_REQUIRED",
            verdict_reason="RAM 7.452 GiB < 10 GiB and JetSam 3360 MiB",
        )
        and_log = (
            "12-14 08:50:01.111 I/SelfwareQwen4MoE: SELFWARE_QWEN4_MOE_OFFLOAD_RECEIPT:"
            + json.dumps(and_rec)
            + "\n12-14 08:50:01.112 I/SelfwareQwen4MoE: TrafficStats UID TX delta=0 B\n"
        )
        ios_log = (
            "    t =     6.12s SELFWARE_QWEN4_MOE_OFFLOAD_RECEIPT:"
            + json.dumps(ios_rec)
            + " (0.00s)\n"
        )

        p_and = mod.parse_session_logs([and_log])
        self.assertEqual(p_and["receipt_count"], 1)
        self.assertEqual(p_and["traffic_stats_deltas"], [0])
        rec_and = mod.extract_device_record(
            slot={"slot_id": "android_pixel_10_pro_16gb", "platform": "android", "silicon_vendor": "Google", "silicon_tier": "Tensor G5", "form_factor": "phone"},
            device_key="Google Pixel 10 Pro-16.0",
            build_id="b_and_1",
            session_id="s_and_1",
            dashboard_url="https://app-automate.browserstack.com/dashboard/v2/builds/b_and_1",
            session_status="passed",
            testcases_passed=1,
            testcases_total=1,
            parsed_logs=p_and,
        )
        self.assertTrue(rec_and["receipt_present"])
        self.assertEqual(rec_and["feasibility"]["verdict"], "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE")
        self.assertTrue(rec_and["egress"]["zero_egress_verified"])
        self.assertAlmostEqual(rec_and["benchmarks"]["lru50_speedup_vs_cold_io"], round(48.2 / 9.1, 2))

        p_ios = mod.parse_session_logs([ios_log])
        rec_ios = mod.extract_device_record(
            slot={"slot_id": "ios_iphone_16_pro_max_a18p", "platform": "ios", "silicon_vendor": "Apple", "silicon_tier": "A18 Pro", "form_factor": "phone"},
            device_key="iPhone 16 Pro Max-18",
            build_id="b_ios_1",
            session_id="s_ios_1",
            dashboard_url="https://app-automate.browserstack.com/dashboard/v2/builds/b_ios_1",
            session_status="passed",
            testcases_passed=1,
            testcases_total=1,
            parsed_logs=p_ios,
        )
        self.assertEqual(rec_ios["feasibility"]["verdict"], "PAIRED_LAN_REQUIRED")
        self.assertEqual(rec_ios["hardware"]["jetsam_avail_mb"], 3360)
        self.assertTrue(rec_ios["egress"]["zero_egress_verified"])

    def test_dry_run_reparse_and_png_renderer(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out = pathlib.Path(td) / "out"
            dev_json = pathlib.Path(td) / "devices.json"
            dev_json.write_text(json.dumps(SAMPLE_CATALOG), encoding="utf-8")

            rc = mod.main(["--dry-run", "--output-dir", str(out), "--devices-json", str(dev_json)])
            self.assertEqual(rc, 0)
            summary = json.loads((out / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["mode"], "dry_run")
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["devices_total"], 8)

            png_path = out / "browserstack_qwen4_moe_offload_leaderboard.png"
            w, h = mod.inspect_png_header(png_path.read_bytes())
            self.assertEqual(w, 1760)
            self.assertGreater(h, 700)

            # Simulate live saved logs & verify --reparse-dir works 100% offline
            live_dir = pathlib.Path(td) / "live"
            live_dir.mkdir(parents=True)
            dev_dir = live_dir / "android_google_pixel_10_pro_16_0"
            dev_dir.mkdir(parents=True)
            (dev_dir / "01_device.log").write_text(
                "SELFWARE_QWEN4_MOE_OFFLOAD_RECEIPT:" + json.dumps(_make_receipt()) + "\n",
                encoding="utf-8",
            )
            seed_summary = {
                "mode": "live",
                "timestamp_utc": "2026-12-14T14:00:00Z",
                "device_resolution": [
                    {
                        "slot_id": "android_pixel_10_pro_16gb",
                        "platform": "android",
                        "silicon_vendor": "Google",
                        "silicon_tier": "Google Tensor G5 (16 GB)",
                        "form_factor": "phone",
                        "resolved_device": "Google Pixel 10 Pro-16.0",
                    }
                ],
                "builds": [{"batch": 1, "platform": "android", "build_id": "b1", "status": "passed", "devices": ["Google Pixel 10 Pro-16.0"]}],
                "devices": [
                    {
                        "slot_id": "android_pixel_10_pro_16gb",
                        "platform": "android",
                        "device_key": "Google Pixel 10 Pro-16.0",
                        "build_id": "b1",
                        "session_id": "s1",
                        "session_status": "passed",
                        "testcases_passed": 1,
                        "testcases_total": 1,
                    }
                ],
            }
            (live_dir / "summary.json").write_text(json.dumps(seed_summary), encoding="utf-8")
            rc2 = mod.main(["--reparse-dir", str(live_dir)])
            self.assertEqual(rc2, 0)
            reparsed = json.loads((live_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(reparsed["trust_state"], "live_real_device_measured")
            self.assertEqual(reparsed["devices_measured"], 1)
            self.assertTrue(reparsed["all_devices_zero_egress_verified"])
            report_md = (live_dir / "report.md").read_text(encoding="utf-8")
            self.assertIn("LOCAL_MMAP_EXPERT_LRU_ELIGIBLE", report_md)
            self.assertIn("Google Pixel 10 Pro-16.0", report_md)

    def test_native_test_sources_emit_canonical_receipt_marker(self) -> None:
        repo_root = SCRIPTS_DIR.parent
        kt = (
            repo_root
            / "mobile/android/SelfwareSubstrate/app/src/androidTest/java/design/selfware/substrate/"
            "Qwen4MoEExpertOffloadBenchmarkTest.kt"
        )
        sw = (
            repo_root
            / "mobile/ios/SelfwareSubstrateApp/UITests/Qwen4MoEExpertOffloadRealDeviceUITests.swift"
        )
        self.assertTrue(kt.is_file(), f"Missing Android test: {kt}")
        self.assertTrue(sw.is_file(), f"Missing iOS test: {sw}")
        self.assertIn(mod.RECEIPT_MARKER, kt.read_text(encoding="utf-8"))
        self.assertIn(mod.RECEIPT_MARKER, sw.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
