#!/usr/bin/env python3
"""Hermetic unit tests for scripts/run_browserstack_real_device_benchmarks.py.

100% Python 3.9+ standard-library only (bare `--without-pip` venv safe).
Zero network calls, zero live BrowserStack requests, and zero secret writes.
"""

from __future__ import annotations

import base64
import json
import os
import pathlib
import struct
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_browserstack_real_device_benchmarks as bench  # noqa: E402


def _make_elf64_so(p_align: int) -> bytes:
    """Create a minimal valid ELF64 binary with one PT_LOAD header of `p_align`."""
    ehdr = bytearray(64)
    ehdr[0:4] = b"\x7fELF"
    ehdr[4] = 2  # ELFCLASS64
    ehdr[5] = 1  # ELFDATA2LSB
    ehdr[6] = 1  # EV_CURRENT
    struct.pack_into("<Q", ehdr, 32, 64)  # e_phoff
    struct.pack_into("<H", ehdr, 54, 56)  # e_phentsize
    struct.pack_into("<H", ehdr, 56, 1)  # e_phnum
    phdr = bytearray(56)
    struct.pack_into("<I", phdr, 0, 1)  # PT_LOAD
    struct.pack_into("<Q", phdr, 48, p_align)
    return bytes(ehdr + phdr)


def _sample_android_logs(cloud_bytes: int = 0, tx_delta: int = 0) -> list[str]:
    probe_v2 = {
        "schema_version": "selfware-device-probe-v2",
        "ok": True,
        "device_model": "samsung SM-S938U",
        "soc_model": "SM8750",
        "os_version": "Android 15 (API 35)",
        "device_group": "dg1_android_flagship",
        "probe_sha256": "a" * 64,
        "hardware": {
            "cpu_cores": 8,
            "perf_cpu_cores": 2,
            "cpu_isa": "aarch64-neon-dotprod-i8mm",
            "total_ram_mb": 11420,
            "available_ram_mb": 6420,
            "rss_mb": 284,
            "page_size_bytes": 4096,
            "hsm_posture": "sb",
            "thermal_level": 0,
            "battery_pct": 95,
        },
        "backend_verification": {
            "cpu_simd": {
                "isa": "aarch64-neon-dotprod-i8mm",
                "all_formats_parity_passed": True,
                "formats": [
                    {"format": "Q4_0", "proj_270m_tok_per_sec": 124.5, "proj_1_7b_tok_per_sec": 19.6, "elapsed_ms": 0.09, "parity_passed": True},
                    {"format": "Q8_0", "proj_270m_tok_per_sec": 118.2, "proj_1_7b_tok_per_sec": 18.4, "elapsed_ms": 0.10, "parity_passed": True},
                ],
            }
        },
        "kv_compression_matrix": [
            {"precision": "f16", "compression_vs_f16": 1.0, "append_ms": 8.4},
            {"precision": "rotated_q4_0", "compression_vs_f16": 3.56, "append_ms": 9.1},
            {"precision": "turboquant_k3v2", "compression_vs_f16": 5.57, "append_ms": 7.8},
        ],
        "pq_security_verification": {
            "passed": True,
            "elapsed_ms": 1.42,
            "cloud_egress_bytes": cloud_bytes,
        },
    }
    p2_raw = json.dumps(probe_v2)
    mid = len(p2_raw) // 2
    gpu_end = {
        "pass": True,
        "vulkan_compute": {
            "available": True,
            "passed": True,
            "device_name": "Adreno (TM) 830",
            "elapsed_ms": 48.2,
            "kernels_verified": 10,
        },
        "opencl_compute": {
            "available": True,
            "passed": True,
            "device_name": "QUALCOMM Adreno(TM)",
            "elapsed_ms": 4.1,
        },
        "sme2_parity": {
            "available": False,
            "svl_bytes": 0,
            "iq4_xs_neon_us": 140.2,
            "iq4_xs_sme2_us": 0.0,
            "iq4_xs_speedup": 0.0,
        },
        "matvec_q4_0": {
            "proj_270m_18l_tok_per_sec": 128.4,
            "elapsed_ms": 15.8,
            "single_proj_ms": 0.062,
        },
    }
    tool_report = {
        "device": "samsung SM-S938U (Android 15 API 35)",
        "all_13_passed": True,
        "suites": {
            "01_hardware_adaptive_scaffolds": {"pass": True},
            "12_zero_byte_airgap_invariant": {
                "pass": (cloud_bytes == 0 and tx_delta == 0),
                "ledger_cloud_bytes": cloud_bytes,
                "kernel_tx_delta_bytes": tx_delta,
            },
        },
    }
    periph = {
        "jni_boundary_us": 18.4,
        "ble_decode_jni_us": 24.6,
        "ndef_decode_jni_us": 29.1,
        "probe_inventory_12_ms": 4.2,
        "read_system_telemetry_ms": 1.3,
        "rust_hal_benchmark": {
            "metrics": [
                {"name": "ble_hr_decode", "ops_per_sec": 412500.0, "mean_us": 2.4},
                {"name": "policy_gate", "ops_per_sec": 620000.0, "mean_us": 1.6},
            ]
        },
    }
    log_text = "\n".join(
        [
            "12-14 12:00:01.000 I SelfwareToolVerify: SELFWARE_GPU_ENDURANCE_TELEMETRY:" + json.dumps(gpu_end),
            "12-14 12:00:02.000 I SelfwareToolVerify: SELFWARE_PROBE_V2_BEGIN:chunks=2:bytes=" + str(len(p2_raw)),
            "12-14 12:00:02.001 I SelfwareToolVerify: SELFWARE_PROBE_V2_CHUNK:0/2:" + p2_raw[:mid],
            "12-14 12:00:02.002 I SelfwareToolVerify: SELFWARE_PROBE_V2_CHUNK:1/2:" + p2_raw[mid:],
            "12-14 12:00:02.003 I SelfwareToolVerify: SELFWARE_PROBE_V2_END",
            "12-14 12:00:03.000 I SelfwareToolVerify: SELFWARE_TOOL_E2E_REPORT:" + json.dumps(tool_report),
            "12-14 12:00:04.000 I SelfwarePeripheralsBench: SELFWARE_PERIPHERALS_BENCH_JSON=" + json.dumps(periph),
        ]
    )
    return [log_text]


def _sample_ios_logs(cloud_bytes: int = 0) -> list[str]:
    report = {
        "device": "iPhone17,2 (iOS 18.4)",
        "all_passed": True,
        "suites_passed": 15,
        "suites_total": 15,
        "suites": {
            "12_airgap_zero_bytes": {"pass": cloud_bytes == 0, "detail": f"cloud_bytes_sent={cloud_bytes} B"},
            "13_metal_gpu_compute": {
                "pass": True,
                "detail": "Apple A18 Pro GPU 1024f compute ok in 0.42ms (maxErr=0.0)",
            },
            "14_live_inference_kv_jetsam_endurance": {"pass": True, "detail": "Q4_0 264.2 tok/s"},
            "14_live_inference_kv_jetsam_endurance_raw": {
                "cloud_egress_bytes": cloud_bytes,
                "hardware_ram_total_mb": 7710,
                "hardware_ram_available_mb": 3420,
                "matvec_q4_0": {
                    "proj_270m_18l_tok_per_sec": 264.2,
                    "elapsed_ms": 7.6,
                    "single_proj_ms": 0.03,
                },
                "sme2_parity": {
                    "available": True,
                    "svl_bytes": 64,
                    "iq4_xs_neon_us": 28.0,
                    "iq4_xs_sme2_us": 19.2,
                    "iq4_xs_speedup": 1.46,
                },
                "memory_endurance": {
                    "rss_after_mb": 218.0,
                    "ios_jetsam_after_mb": 3401,
                },
            },
            "14b_verified_device_probe_v2": {"pass": True, "detail": "ok"},
            "14b_verified_device_probe_v2_raw": {
                "schema_version": "selfware-device-probe-v2",
                "device_model": "iPhone17,2",
                "soc_model": "iPhone17,2",
                "os_version": "iOS 18.4",
                "device_group": "dg3_ios_flagship",
                "probe_sha256": "b" * 64,
                "hardware": {
                    "cpu_cores": 6,
                    "perf_cpu_cores": 2,
                    "cpu_isa": "aarch64-sme2",
                    "total_ram_mb": 7710,
                    "available_ram_mb": 3420,
                    "rss_mb": 218,
                    "jetsam_mb": 3401,
                    "page_size_bytes": 16384,
                    "hsm_posture": "se",
                    "thermal_level": 0,
                    "battery_pct": 100,
                },
                "backend_verification": {
                    "metal": {"available": True, "device_name": "Apple A18 Pro GPU", "family": "Metal3"},
                    "cpu_simd": {"isa": "aarch64-sme2", "formats": []},
                },
                "kv_compression_matrix": [
                    {"precision": "f16", "compression_vs_f16": 1.0, "append_ms": 4.4},
                    {"precision": "rotated_q4_0", "compression_vs_f16": 3.56, "append_ms": 4.1},
                    {"precision": "turboquant_k3v2", "compression_vs_f16": 5.57, "append_ms": 4.3},
                ],
                "pq_security_verification": {
                    "passed": True,
                    "elapsed_ms": 0.94,
                    "cloud_egress_bytes": cloud_bytes,
                },
            },
        },
    }
    return [f"t = 14.22s Start Activity: SELFWARE_TOOL_E2E_REPORT:{json.dumps(report)} (0.01s)"]


class TestBrowserStackRealDeviceBenchmarks(unittest.TestCase):
    def test_slot_matrix_covers_8_diverse_cross_silicon_devices(self) -> None:
        self.assertEqual(len(bench.CROSS_SILICON_SLOTS), 8)
        android_slots = [s for s in bench.CROSS_SILICON_SLOTS if s.platform == "android"]
        ios_slots = [s for s in bench.CROSS_SILICON_SLOTS if s.platform == "ios"]
        self.assertEqual(len(android_slots), 4)
        self.assertEqual(len(ios_slots), 4)
        vendors = {s.silicon_vendor for s in bench.CROSS_SILICON_SLOTS}
        self.assertTrue({"Qualcomm", "Google", "MediaTek", "Apple"}.issubset(vendors))
        self.assertEqual(bench.MAX_CONCURRENT_SESSIONS, 2)

    def test_credentials_loading_and_sanitization(self) -> None:
        secret_user = "test_user_999"
        secret_key = "Sup3rSecr3t+Key/=="
        b64 = base64.b64encode(f"{secret_user}:{secret_key}".encode()).decode()

        with mock.patch.dict(
            os.environ,
            {"BROWSERSTACK_USERNAME": secret_user, "BROWSERSTACK_ACCESS_KEY": secret_key},
            clear=False,
        ):
            u, k = bench.load_browserstack_credentials(allow_mcp_fallback=False)
            self.assertEqual((u, k), (secret_user, secret_key))

        with tempfile.TemporaryDirectory() as td:
            cfg_path = pathlib.Path(td) / "mcp_config.json"
            cfg_path.write_text(
                json.dumps(
                    {
                        "mcpServers": {
                            "browserstack": {
                                "env": {
                                    "BROWSERSTACK_USERNAME": "mcp_user_1",
                                    "BROWSERSTACK_ACCESS_KEY": "mcp_key_1",
                                }
                            }
                        }
                    }
                ),
                encoding="utf-8",
            )
            with mock.patch.dict(os.environ, {}, clear=True):
                u2, k2 = bench.load_browserstack_credentials(mcp_config_path=cfg_path)
                self.assertEqual((u2, k2), ("mcp_user_1", "mcp_key_1"))
                with self.assertRaises(RuntimeError):
                    bench.load_browserstack_credentials(
                        mcp_config_path=pathlib.Path(td) / "missing.json"
                    )

        noisy = (
            f"https://{secret_user}:{secret_key}@api.example/x?auth_token=abc123 "
            f"Authorization: Basic {b64} key={secret_key}"
        )
        redacted = bench.sanitize_text(noisy, user=secret_user, key=secret_key)
        self.assertNotIn(secret_user, redacted)
        self.assertNotIn(secret_key, redacted)
        self.assertNotIn(b64, redacted)
        self.assertNotIn("abc123", redacted)

    def test_catalog_parsing_and_dynamic_resolution(self) -> None:
        raw_catalog = [
            {"os": "android", "device": "Samsung Galaxy S26 Ultra", "os_version": "16.0", "realMobile": True},
            {"os": "android", "device": "Google Pixel 10 Pro", "os_version": "16.0", "realMobile": True},
            {"os": "android", "device": "Google Pixel 9", "os_version": "18 Beta", "realMobile": True},
            {"os": "android", "device": "Motorola Moto G71 5G", "os_version": "11.0", "realMobile": True},
            {"os": "android", "device": "Samsung Galaxy Tab S10 Plus", "os_version": "15.0", "realMobile": True},
            {"os": "ios", "device": "iPhone 16 Pro Max", "os_version": "18", "realMobile": True},
            {"os": "ios", "device": "iPhone 16e", "os_version": "18", "realMobile": True},
            {"os": "ios", "device": "iPhone 15", "os_version": "17", "realMobile": True},
            {"os": "ios", "device": "iPad Air 13 2025", "os_version": "18", "realMobile": True},
            {"os": "ios", "device": "iPhone Simulator", "os_version": "18", "realMobile": False},
        ]
        parsed = bench.parse_devices_catalog(raw_catalog)
        self.assertFalse(any("Simulator" in d.device for d in parsed))
        resolved = bench.resolve_silicon_slots(bench.CROSS_SILICON_SLOTS, parsed)
        self.assertEqual(len(resolved), 8)
        by_id = {r["slot_id"]: r for r in resolved}
        # S25 Ultra absent -> cleanly falls back to S26 Ultra-16.0!
        self.assertEqual(by_id["android_snapdragon_8_elite"]["resolved_device"], "Samsung Galaxy S26 Ultra-16.0")
        self.assertEqual(by_id["android_snapdragon_8_elite"]["resolution_status"], "fallback_match")
        self.assertEqual(by_id["android_google_tensor"]["resolution_status"], "exact_match")
        self.assertEqual(by_id["ios_apple_a18_pro"]["resolution_status"], "exact_match")
        resolved_keys = [r["resolved_device"] for r in resolved]
        self.assertEqual(len(resolved_keys), len(set(resolved_keys)))


    def test_apk_16kb_elf_alignment_probe(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            apk_ok = pathlib.Path(td) / "aligned.apk"
            with zipfile.ZipFile(apk_ok, "w") as zf:
                zf.writestr("lib/arm64-v8a/libselfware_mobile.so", _make_elf64_so(16384))
            res_ok = bench.inspect_apk_16kb_elf_alignment(apk_ok)
            self.assertTrue(res_ok["checked"])
            self.assertTrue(res_ok["all_16kb_aligned"])

            apk_bad = pathlib.Path(td) / "unaligned.apk"
            with zipfile.ZipFile(apk_bad, "w") as zf:
                zf.writestr("lib/arm64-v8a/libselfware_mobile.so", _make_elf64_so(4096))
            res_bad = bench.inspect_apk_16kb_elf_alignment(apk_bad)
            self.assertTrue(res_bad["checked"])
            self.assertFalse(res_bad["all_16kb_aligned"])

    def test_android_and_ios_log_parsing_and_zero_egress(self) -> None:
        and_parsed = bench.parse_session_logs(_sample_android_logs(cloud_bytes=0, tx_delta=0))
        and_rec = bench.extract_device_benchmark_record(
            slot={
                "slot_id": "android_snapdragon_8_elite",
                "platform": "android",
                "silicon_vendor": "Qualcomm",
                "silicon_tier": "Snapdragon 8 Elite (Adreno)",
                "form_factor": "phone",
            },
            device_key="Samsung Galaxy S25 Ultra-15.0",
            build_id="bld_and_1",
            session_id="sess_and_1",
            dashboard_url="https://example.invalid/bld_and_1",
            session_status="passed",
            testcases_passed=5,
            testcases_total=5,
            parsed_logs=and_parsed,
            apk_elf_16kb={"checked": True, "all_16kb_aligned": True},
        )
        self.assertEqual(and_rec["hardware"]["cpu_cores"], 8)
        self.assertEqual(and_rec["hardware"]["total_ram_mb"], 11420)
        self.assertTrue(and_rec["hardware"]["apk_elf_16kb_aligned"])
        self.assertAlmostEqual(and_rec["benchmarks"]["q4_0_270m_tok_per_sec"], 128.4)
        self.assertEqual(and_rec["benchmarks"]["gpu_backend"], "Vulkan+OpenCL")
        self.assertTrue(and_rec["benchmarks"]["gpu_compute_passed"])
        self.assertAlmostEqual(and_rec["benchmarks"]["kv_turboquant_ratio"], 5.57)
        self.assertAlmostEqual(and_rec["benchmarks"]["pq_roundtrip_ms"], 1.42)
        self.assertAlmostEqual(and_rec["benchmarks"]["hal_peak_ops_per_sec"], 620000.0)
        self.assertTrue(and_rec["egress"]["zero_egress_verified"])
        self.assertEqual(and_rec["egress"]["cloud_egress_bytes"], 0)

        # Non-zero egress violation MUST fail zero_egress_verified!
        bad_parsed = bench.parse_session_logs(_sample_android_logs(cloud_bytes=64, tx_delta=128))
        bad_rec = bench.extract_device_benchmark_record(
            slot={"slot_id": "x", "platform": "android", "silicon_vendor": "Qualcomm", "silicon_tier": "X", "form_factor": "phone"},
            device_key="Test-15.0",
            build_id="b",
            session_id="s",
            dashboard_url=None,
            session_status="passed",
            testcases_passed=1,
            testcases_total=1,
            parsed_logs=bad_parsed,
        )
        self.assertFalse(bad_rec["egress"]["zero_egress_verified"])
        self.assertEqual(bad_rec["egress"]["cloud_egress_bytes"], 128)

        ios_parsed = bench.parse_session_logs(_sample_ios_logs(cloud_bytes=0))
        ios_rec = bench.extract_device_benchmark_record(
            slot={
                "slot_id": "ios_apple_a18_pro",
                "platform": "ios",
                "silicon_vendor": "Apple",
                "silicon_tier": "Apple A18 Pro",
                "form_factor": "phone",
            },
            device_key="iPhone 16 Pro Max-18",
            build_id="bld_ios_1",
            session_id="sess_ios_1",
            dashboard_url="https://example.invalid/bld_ios_1",
            session_status="passed",
            testcases_passed=2,
            testcases_total=2,
            parsed_logs=ios_parsed,
        )
        self.assertEqual(ios_rec["hardware"]["page_size_bytes"], 16384)
        self.assertTrue(ios_rec["hardware"]["is_16kb_page_size"])
        self.assertAlmostEqual(ios_rec["benchmarks"]["q4_0_270m_tok_per_sec"], 264.2)
        self.assertEqual(ios_rec["benchmarks"]["gpu_backend"], "Metal")
        self.assertAlmostEqual(ios_rec["benchmarks"]["metal_elapsed_ms"], 0.42)
        self.assertTrue(ios_rec["benchmarks"]["sme2_available"])
        self.assertAlmostEqual(ios_rec["benchmarks"]["sme2_speedup"], 1.46)
        self.assertTrue(ios_rec["egress"]["zero_egress_verified"])

    def test_pure_python_png_renderer_and_dry_run_cli(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "out"
            with self.assertRaises(ValueError):
                bench.main(["--dry-run", "--batch-size", "3", "--output-dir", str(out_dir)])

            rc = bench.main(["--dry-run", "--output-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            summary_p = out_dir / "summary.json"
            report_p = out_dir / "report.md"
            chart_p = out_dir / "real_device_benchmark_leaderboard.png"
            self.assertTrue(summary_p.is_file())
            self.assertTrue(report_p.is_file())
            self.assertTrue(chart_p.is_file())

            summary = json.loads(summary_p.read_text(encoding="utf-8"))
            self.assertEqual(summary["mode"], "dry_run")
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["devices_total"], 8)
            w, h = bench.inspect_png_header(chart_p.read_bytes())
            self.assertEqual(w, 1680)
            self.assertGreater(h, 600)

            # Render a populated live-style chart and verify PNG validity too
            and_rec = bench.extract_device_benchmark_record(
                slot={"slot_id": "a", "platform": "android", "silicon_vendor": "Qualcomm", "silicon_tier": "Snapdragon 8 Elite", "form_factor": "phone"},
                device_key="Samsung Galaxy S25 Ultra-15.0",
                build_id="b1",
                session_id="s1",
                dashboard_url=None,
                session_status="passed",
                testcases_passed=5,
                testcases_total=5,
                parsed_logs=bench.parse_session_logs(_sample_android_logs()),
            )
            ios_rec = bench.extract_device_benchmark_record(
                slot={"slot_id": "i", "platform": "ios", "silicon_vendor": "Apple", "silicon_tier": "Apple A18 Pro", "form_factor": "phone"},
                device_key="iPhone 16 Pro Max-18",
                build_id="b2",
                session_id="s2",
                dashboard_url=None,
                session_status="passed",
                testcases_passed=2,
                testcases_total=2,
                parsed_logs=bench.parse_session_logs(_sample_ios_logs()),
            )
            live_chart = pathlib.Path(td) / "live_leaderboard.png"
            meta = bench.render_leaderboard_png([and_rec, ios_rec], live_chart, mode="live")
            self.assertEqual(meta["width"], 1680)
            self.assertGreater(meta["size_bytes"], 5000)

    def test_truncated_logcat_recovery_and_reparse_dir(self) -> None:
        trunc_periph = (
            '12-14 12:25:59 I/SelfwarePeripheralsBench(1): SELFWARE_PERIPHERALS_BENCH_JSON='
            '{"device_model":"SM-S938B","jni_boundary_us":26.2,"ble_decode_jni_us":42.5,'
            '"ndef_decode_jni_us":47.1,"probe_inventory_12_ms":2.0,"read_system_telemetry_ms":1.6,'
            '"rust_hal_benchmark":{"metrics":[{"name":"usb_ep","ops_per_sec":12380906.0,"mean_ns":80.8}]},'
            '"hardware_inventory":{"platform":"android","interfaces":[{"interface":"nfc_trun'
        )
        trunc_e2e = (
            '12-14 12:25:40 I/SelfwareToolVerify(1): SELFWARE_TOOL_E2E_REPORT:'
            '{"device":"samsung SM-S938B (Android 15 API 35)","all_13_passed":true,"all_12_passed":true,"suites":{"01":'
        )
        parsed = bench.parse_session_logs([trunc_periph, trunc_e2e])
        self.assertIsNotNone(parsed["peripherals_bench"])
        self.assertIsNotNone(parsed["tool_e2e_report"])
        rec = bench.extract_device_benchmark_record(
            slot={"slot_id": "android_snapdragon_8_elite", "platform": "android", "silicon_vendor": "Qualcomm", "silicon_tier": "Snapdragon 8 Elite", "form_factor": "phone"},
            device_key="Samsung Galaxy S25 Ultra-15.0",
            build_id="bld1",
            session_id="sess1",
            dashboard_url=None,
            session_status="passed",
            testcases_passed=6,
            testcases_total=6,
            parsed_logs=parsed,
        )
        self.assertEqual(rec["tool_suites_passed"], 13)
        self.assertEqual(rec["benchmarks"]["hal_peak_ops_per_sec"], 12380906.0)
        self.assertEqual(rec["egress"]["kernel_tx_delta_bytes"], 0)
        self.assertTrue(rec["egress"]["zero_egress_verified"])

        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            dev_dir = root / "android_samsung_galaxy_s25_ultra_15_0"
            dev_dir.mkdir(parents=True)
            (dev_dir / "01_tc_device.log").write_text(trunc_periph + "\n" + trunc_e2e + "\n", encoding="utf-8")
            (root / "summary.json").write_text(
                json.dumps(
                    {
                        "mode": "live",
                        "timestamp_utc": "2026-12-14T12:36:50Z",
                        "device_resolution": [
                            {
                                "slot_id": "android_snapdragon_8_elite",
                                "platform": "android",
                                "silicon_vendor": "Qualcomm",
                                "silicon_tier": "Snapdragon 8 Elite",
                                "form_factor": "phone",
                            }
                        ],
                        "builds": [],
                        "devices": [rec],
                    }
                ),
                encoding="utf-8",
            )
            rc = bench.main(["--reparse-dir", str(root)])
            self.assertEqual(rc, 0)
            reparsed = json.loads((root / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(reparsed["devices"][0]["benchmarks"]["hal_peak_ops_per_sec"], 12380906.0)
            self.assertTrue((root / "real_device_benchmark_leaderboard.png").is_file())


if __name__ == "__main__":
    unittest.main()
