#!/usr/bin/env python3
"""Hermetic stdlib-only unit tests for `scripts/calibrate_device_gym_sim2real.py`.

Verified under bare `python3 -m venv --without-pip` (100% Python 3.9+ stdlib).
"""

from __future__ import annotations

import contextlib
import io
import json
import pathlib
import sys
import tempfile
import unittest

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parents[1]
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import calibrate_device_gym_sim2real as cal  # noqa: E402


class TestCalibrateDeviceGymSim2Real(unittest.TestCase):
    """Comprehensive verification of Sim-to-Real BrowserStack Telemetry Calibration."""

    def setUp(self) -> None:
        self.payload = cal.build_calibration_payload(
            use_embedded_snapshot=True,
            timestamp_utc="2026-12-14T16:50:00Z",
        )

    def test_12_calibrated_device_coverage_and_counts(self) -> None:
        counts = self.payload["calibration_metrics"]["counts"]
        self.assertEqual(counts["calibrated_devices_total"], 12)
        self.assertEqual(counts["measured_physical_devices"], 8)
        self.assertEqual(counts["spec_bounded_sibling_devices"], 4)
        devices = self.payload["calibrated_devices"]
        self.assertEqual(len(devices), 12)
        self.assertEqual(len({d["profile_id"] for d in devices}), 12)
        self.assertEqual(len({d["device_key"] for d in devices}), 12)

    def test_all_12_canonical_wire_groups_dg1_to_dg12_mapped(self) -> None:
        groups = self.payload["device_groups"]
        expected_ids = [g["group_id"] for g in cal.CANONICAL_12_DEVICE_GROUPS]
        self.assertEqual(len(expected_ids), 12)
        self.assertEqual(set(groups.keys()), set(expected_ids))

        measured_groups = [gid for gid, g in groups.items() if g["provenance"] == cal.PROVENANCE_MEASURED]
        spec_groups = [gid for gid, g in groups.items() if g["provenance"] == cal.PROVENANCE_SPEC_BOUNDED]
        self.assertEqual(
            set(measured_groups),
            {
                "dg2_ios_mid_iphone",
                "dg3_ios_flagship_sme2",
                "dg4_ios_pro_tablet_m5",
                "dg6_android_legacy_nongms",
                "dg7_android_flagship_vulkan",
                "dg10_android_mediatek_dimensity",
            },
        )
        self.assertEqual(
            set(spec_groups),
            {
                "dg1_ios_floor_tablet",
                "dg5_android_floor_tablet",
                "dg8_android_adreno840_guard",
                "dg9_android_seeker_hsm",
                "dg11_web_webgpu_128m",
                "dg12_web_wasm_simd_cpu",
            },
        )
        self.assertEqual(sum(g["measured_device_count"] for g in groups.values()), 8)

    def test_honest_provenance_tagging_no_fabricated_real_metrics(self) -> None:
        measured = [d for d in self.payload["calibrated_devices"] if d["provenance"] == cal.PROVENANCE_MEASURED]
        spec = [d for d in self.payload["calibrated_devices"] if d["provenance"] == cal.PROVENANCE_SPEC_BOUNDED]
        self.assertEqual(len(measured), 8)
        self.assertEqual(len(spec), 4)

        for d in measured:
            self.assertIn(d["provenance"], cal.VALID_PROVENANCES)
            self.assertTrue(d["is_physically_measured"])
            ev = d["browserstack_evidence"]
            self.assertIsInstance(ev, dict)
            self.assertTrue(ev["bench_build_id"])
            self.assertTrue(ev["offload_build_id"])
            self.assertEqual(len(ev["probe_sha256"]), 64)
            self.assertIsNotNone(d["ram_calibration"]["real_measured_ram_mib"])
            self.assertIsNotNone(d["offload_calibration"]["real_verdict"])

        for d in spec:
            self.assertFalse(d["is_physically_measured"])
            self.assertIsNone(d["browserstack_evidence"])
            self.assertIsNone(d["ram_calibration"]["real_measured_ram_mib"])
            self.assertIsNone(d["ram_calibration"]["ram_error_pct"])
            self.assertIsNone(d["offload_calibration"]["real_verdict"])
            self.assertIsNone(d["pq_passport_calibration"]["real_mldsa65_verify_ms"])
            self.assertIsNone(d["egress_calibration"]["total_measured_egress_bytes"])
            self.assertGreaterEqual(len(d["spec_bounding"]["anchor_measured_devices"]), 1)

    def test_zero_percent_ram_and_jetsam_drift_on_all_8_measured(self) -> None:
        ram = self.payload["calibration_metrics"]["ram_jetsam_fidelity"]
        self.assertEqual(ram["post_calibration_mae_pct"], 0.0)
        self.assertEqual(ram["post_calibration_max_abs_error_pct"], 0.0)
        self.assertEqual(ram["post_calibration_total_ram_max_abs_error_pct"], 0.0)
        self.assertTrue(ram["zero_drift_all_measured"])
        self.assertEqual(ram["ios_jetsam_min_mib"], 3064)
        self.assertEqual(ram["ios_jetsam_max_mib"], 5112)
        self.assertAlmostEqual(ram["android_total_ram_min_gib"], 5.355, places=3)
        self.assertAlmostEqual(ram["android_total_ram_max_gib"], 15.18, places=3)
        self.assertEqual(ram["android_avail_mem_min_mib"], 2911)
        self.assertEqual(ram["android_avail_mem_max_mib"], 9900)
        # Pre-calibration static ceilings drifted meaningfully (> 10% MAE) before this bridge
        self.assertGreater(ram["pre_calibration_static_mae_pct"], 10.0)
        self.assertGreater(ram["pre_calibration_static_max_abs_error_pct"], 40.0)

        for d in self.payload["calibrated_devices"]:
            if d["provenance"] == cal.PROVENANCE_MEASURED:
                rc = d["ram_calibration"]
                self.assertEqual(rc["sim_ram_mib"], rc["real_measured_ram_mib"])
                self.assertEqual(rc["ram_error_pct"], 0.0)
                self.assertEqual(rc["total_ram_error_pct"], 0.0)
                self.assertEqual(rc["dgr3_avail_ram_mb_bound"], rc["real_measured_ram_mib"])

    def test_qwen4_moe_offload_8_of_8_decision_boundary_parity(self) -> None:
        off = self.payload["calibration_metrics"]["nvme_offload_and_decision_parity"]
        self.assertEqual(off["offload_verdict_matches"], 8)
        self.assertEqual(off["offload_verdict_total"], 8)
        self.assertEqual(off["offload_verdict_parity_pct"], 100.0)
        self.assertEqual(off["local_mmap_eligible_count"], 3)
        self.assertEqual(off["paired_lan_required_count"], 5)
        self.assertEqual(off["lru50_post_calibration_mae_pct"], 0.0)
        self.assertAlmostEqual(off["ios_fnocache_cold_io_min_mb_s"], 458.048, places=3)
        self.assertAlmostEqual(off["ios_fnocache_cold_io_max_mb_s"], 918.033, places=3)
        self.assertAlmostEqual(off["lru50_latency_min_ms"], 2.351, places=3)
        self.assertAlmostEqual(off["lru50_latency_max_ms"], 7.264, places=3)

        local_keys = {
            d["device_key"]
            for d in self.payload["calibrated_devices"]
            if d["provenance"] == cal.PROVENANCE_MEASURED
            and d["offload_calibration"]["sim_verdict"] == cal.VERDICT_LOCAL_MMAP
        }
        self.assertEqual(
            local_keys,
            {
                "Google Pixel 10 Pro-16.0",
                "Samsung Galaxy S25 Ultra-15.0",
                "Samsung Galaxy Tab S10 Plus-15.0",
            },
        )

    def test_offload_verdict_boundary_edge_cases(self) -> None:
        # iOS JetSam 5112 MiB (< 5120 MiB) must stay PAIRED_LAN_REQUIRED even with 12 GiB RAM
        v_ios_block, _ = cal.simulate_qwen4_offload_verdict(
            platform="ios", total_ram_gib=12.0, free_flash_gib=100.0, jetsam_avail_mib=5112
        )
        self.assertEqual(v_ios_block, cal.VERDICT_PAIRED_LAN)

        # iOS JetSam >= 5120 MiB + RAM >= 10 GiB + flash >= 36 GiB -> LOCAL_MMAP
        v_ios_ok, _ = cal.simulate_qwen4_offload_verdict(
            platform="ios", total_ram_gib=12.0, free_flash_gib=64.0, jetsam_avail_mib=5120
        )
        self.assertEqual(v_ios_ok, cal.VERDICT_LOCAL_MMAP)

        # Android sufficient RAM but < 36 GiB free flash -> LOCAL_STORAGE_BLOCKED
        v_flash, _ = cal.simulate_qwen4_offload_verdict(
            platform="android", total_ram_gib=12.0, free_flash_gib=24.0
        )
        self.assertEqual(v_flash, cal.VERDICT_STORAGE_BLOCKED)

        # Web browser always routes 35B MoE to paired LAN
        v_web, _ = cal.simulate_qwen4_offload_verdict(
            platform="web", total_ram_gib=16.0, free_flash_gib=100.0
        )
        self.assertEqual(v_web, cal.VERDICT_PAIRED_LAN)

    def test_throughput_sme2_and_vulkan_calibration(self) -> None:
        tok = self.payload["calibration_metrics"]["throughput_and_accelerator_fidelity"]
        self.assertEqual(tok["post_calibration_mae_pct"], 0.0)
        self.assertEqual(tok["peak_device"], "iPhone 16 Pro Max-18")
        self.assertAlmostEqual(tok["measured_q4_0_270m_max_tok_s"], 251.9, places=1)
        self.assertAlmostEqual(tok["measured_q4_0_270m_min_tok_s"], 42.3, places=1)
        self.assertEqual(tok["sme2_measured_devices"], 2)
        self.assertAlmostEqual(tok["sme2_speedup_min"], 1.31, places=2)
        self.assertAlmostEqual(tok["sme2_speedup_max"], 1.32, places=2)
        self.assertEqual(tok["vulkan_10of10_android_devices"], 4)

        for d in self.payload["calibrated_devices"]:
            ttft = d["throughput_calibration"]["ttft_band"]
            self.assertGreater(ttft["warm_ttft_ms"], 0.0)
            self.assertGreater(ttft["cold_ttft_ms"], ttft["warm_ttft_ms"])

    def test_mldsa65_passport_verify_latency_calibration(self) -> None:
        pq = self.payload["calibration_metrics"]["mldsa65_passport_verify_calibration"]
        self.assertAlmostEqual(pq["measured_min_ms"], 1.09, places=2)
        self.assertAlmostEqual(pq["measured_max_ms"], 5.29, places=2)
        self.assertAlmostEqual(pq["measured_median_ms"], 1.735, places=3)
        self.assertEqual(pq["post_calibration_mae_pct"], 0.0)
        self.assertTrue(pq["all_measured_within_10ms_sla"])
        self.assertTrue(pq["ios_all_within_2ms_fast_path"])

    def test_zero_bytes_ambient_egress_invariant(self) -> None:
        eg = self.payload["calibration_metrics"]["zero_egress_baseline"]
        self.assertEqual(eg["measured_devices_verified"], 8)
        self.assertEqual(eg["measured_devices_total"], 8)
        self.assertEqual(eg["measured_sessions_verified"], 22)
        self.assertEqual(eg["total_measured_egress_bytes"], 0)
        self.assertTrue(eg["all_measured_zero_egress"])

        for d in self.payload["calibrated_devices"]:
            if d["provenance"] == cal.PROVENANCE_MEASURED:
                self.assertEqual(d["egress_calibration"]["total_measured_egress_bytes"], 0)
                self.assertTrue(d["egress_calibration"]["zero_egress_verified"])
            else:
                self.assertEqual(d["egress_calibration"]["sim_airgap_policy_bytes"], 0)

    def test_embedded_fallback_snapshot_when_external_paths_missing(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            missing_dir = pathlib.Path(tmp) / "does_not_exist"
            p = cal.build_calibration_payload(
                bench_summary=missing_dir / "bench.json",
                offload_summary=missing_dir / "offload.json",
                wave9_summary=missing_dir / "wave9.json",
                use_embedded_snapshot=False,
                timestamp_utc="2026-12-14T16:50:00Z",
            )
            self.assertEqual(p["telemetry_sources"]["ingestion_source"], "embedded_measured_snapshot")
            self.assertEqual(p["trust_state"], "calibrated_from_embedded_measured_snapshot")
            self.assertEqual(p["payload_sha256"], self.payload["payload_sha256"])

    def test_live_disk_json_ingestion_and_sha256_provenance(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            bench_devices = []
            offload_devices = []
            for row in cal.EMBEDDED_MEASURED_DEVICES:
                bench_devices.append({
                    "slot_id": row["profile_id"],
                    "platform": row["platform"],
                    "silicon_vendor": row["silicon_vendor"],
                    "silicon_tier": row["silicon_tier"],
                    "form_factor": row["form_factor"],
                    "device_key": row["device_key"],
                    "device_model": row["device_model"],
                    "soc_model": row["soc_model"],
                    "os_version": row["os_version"],
                    "device_group": row["device_group"],
                    "probe_sha256": row["probe_sha256"],
                    "build_id": row["bench_build_id"],
                    "session_id": row["bench_session_id"],
                    "hardware": {
                        "cpu_cores": row["cpu_cores"],
                        "perf_cpu_cores": row["perf_cpu_cores"],
                        "cpu_isa": row["cpu_isa"],
                        "total_ram_mb": row["bench_total_ram_mib"],
                        "available_ram_mb": row["bench_avail_ram_mib"],
                        "jetsam_mb": row["jetsam_avail_mib"],
                        "page_size_bytes": row["page_size_bytes"],
                        "hsm_posture": row["hsm_posture"],
                    },
                    "benchmarks": {
                        "q4_0_270m_tok_per_sec": row["q4_0_270m_tok_per_sec"],
                        "q4_0_elapsed_ms": row["q4_0_elapsed_ms"],
                        "q4_0_single_proj_ms": row["q4_0_single_proj_ms"],
                        "cpu_simd_formats": {
                            "Q4_0": {"proj_1_7b_tok_per_sec": row["cpu_simd_q4_1_7b_tok_s"]},
                            "IQ4_XS": {"proj_1_7b_tok_per_sec": row["cpu_simd_iq4xs_1_7b_tok_s"]},
                        },
                        "sme2_available": row["sme2_available"],
                        "sme2_svl_bytes": row["sme2_svl_bytes"],
                        "iq4_xs_neon_us": row["iq4_xs_neon_us"],
                        "iq4_xs_sme2_us": row["iq4_xs_sme2_us"],
                        "sme2_speedup": row["sme2_speedup"],
                        "gpu_backend": row["gpu_backend"],
                        "gpu_device_name": row["gpu_device_name"],
                        "gpu_compute_ms": row["gpu_compute_ms"],
                        "vulkan_kernels_verified": row["vulkan_kernels_verified"],
                        "kv_turboquant_ratio": row["kv_turboquant_ratio"],
                        "kv_turboquant_append_ms": row["kv_turboquant_append_ms"],
                        "pq_roundtrip_ms": row["pq_roundtrip_ms"],
                    },
                    "egress": {"cloud_egress_bytes": row["bench_egress_bytes"], "zero_egress_verified": True},
                })
                offload_devices.append({
                    "device_key": row["device_key"],
                    "soc_model": row["soc_model"],
                    "build_id": row["offload_build_id"],
                    "session_id": row["offload_session_id"],
                    "hardware": {
                        "cpu_cores": row["cpu_cores"],
                        "page_size_bytes": row["page_size_bytes"],
                        "total_ram_mb": row["total_ram_mib"],
                        "total_ram_gib": row["total_ram_gib"],
                        "avail_ram_mb": row["avail_ram_mib"],
                        "jetsam_avail_mb": row["jetsam_avail_mib"],
                        "lmk_threshold_mb": row["lmk_threshold_mib"],
                        "free_flash_gib": row["free_flash_gib"],
                    },
                    "benchmarks": {
                        "cold_io_mb_s": row["cold_io_mb_s"],
                        "cold_mmap_ms_per_token": row["cold_mmap_ms_per_token"],
                        "lru25_ms_per_token": row["lru25_ms_per_token"],
                        "lru50_ms_per_token": row["lru50_ms_per_token"],
                        "lru50_effective_mb_s": row["lru50_effective_mb_s"],
                        "lru50_speedup_vs_cold_io": row["lru50_speedup_vs_cold_io"],
                        "proj_tok_s_lru50": row["proj_tok_s_lru50"],
                        "ple_ngram_mean_us": row["ple_ngram_mean_us"],
                    },
                    "feasibility": {"verdict": row["offload_verdict"]},
                    "egress": {"cloud_egress_bytes": row["offload_egress_bytes"], "zero_egress_verified": True},
                })
            bp = root / "bench.json"
            op = root / "offload.json"
            bp.write_text(json.dumps({"timestamp_utc": "2026-12-14T12:36:50Z", "devices": bench_devices}), encoding="utf-8")
            op.write_text(json.dumps({"timestamp_utc": "2026-12-14T13:59:44Z", "devices": offload_devices}), encoding="utf-8")

            live_payload = cal.build_calibration_payload(
                bench_summary=bp,
                offload_summary=op,
                wave9_summary=root / "absent_wave9.json",
            )
            self.assertEqual(live_payload["telemetry_sources"]["ingestion_source"], "live_disk_json")
            self.assertEqual(len(live_payload["telemetry_sources"]["bench_summary_sha256"]), 64)
            self.assertEqual(len(live_payload["telemetry_sources"]["offload_summary_sha256"]), 64)
            self.assertEqual(live_payload["calibration_metrics"]["nvme_offload_and_decision_parity"]["offload_verdict_matches"], 8)
            self.assertEqual(live_payload["calibration_metrics"]["ram_jetsam_fidelity"]["post_calibration_max_abs_error_pct"], 0.0)

    def test_live_disk_ingestion_rejects_mismatched_device_sets(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            bp = root / "bench.json"
            op = root / "offload.json"
            bp.write_text(json.dumps({"devices": [{"device_key": "Device A"}]}), encoding="utf-8")
            op.write_text(json.dumps({"devices": [{"device_key": "Device B"}]}), encoding="utf-8")
            with self.assertRaises(ValueError):
                cal.build_calibration_payload(bench_summary=bp, offload_summary=op)

    def test_png_rendering_valid_header_and_nonzero_content(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            png_path = pathlib.Path(tmp) / "calibration.png"
            meta = cal.render_calibration_png(self.payload, png_path)
            self.assertTrue(png_path.exists())
            raw = png_path.read_bytes()
            w, h = cal.inspect_png_header(raw)
            self.assertEqual((w, h), (1840, 1326))
            self.assertEqual(meta["width"], 1840)
            self.assertEqual(meta["height"], 1326)
            self.assertGreater(meta["size_bytes"], 20000)
            self.assertEqual(len(meta["sha256"]), 64)

    def test_cli_end_to_end_flags_and_json_stdout(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            out_json = root / "cal.json"
            out_dir = root / "artifacts"
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = cal.main([
                    "--out-json", str(out_json),
                    "--out-dir", str(out_dir),
                    "--render-png",
                    "--use-embedded-snapshot",
                    "--json",
                ])
            self.assertEqual(rc, 0)
            summary = json.loads(buf.getvalue())
            self.assertEqual(summary["schema_version"], cal.SUMMARY_SCHEMA_VERSION)
            self.assertEqual(summary["calibration_metrics"]["counts"]["calibrated_devices_total"], 12)
            self.assertTrue(out_json.exists())
            self.assertTrue((out_dir / "summary.json").exists())
            self.assertTrue((out_dir / "report.md").exists())
            self.assertTrue((out_dir / "device_gym_sim2real_calibration.png").exists())

    def test_cli_explicit_render_png_path(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            out_json = root / "cal.json"
            custom_png = root / "nested" / "custom_chart.png"
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = cal.main([
                    "--out-json", str(out_json),
                    "--render-png", str(custom_png),
                    "--use-embedded-snapshot",
                ])
            self.assertEqual(rc, 0)
            self.assertTrue(custom_png.exists())
            self.assertEqual(cal.inspect_png_header(custom_png.read_bytes()), (1840, 1326))

    def test_versioned_calibration_artifact_on_disk_tamper_evident(self) -> None:
        artifact_path = REPO_ROOT / cal.DEFAULT_OUT_JSON
        self.assertTrue(artifact_path.exists(), f"Missing versioned artifact: {artifact_path}")
        data = json.loads(artifact_path.read_text(encoding="utf-8"))
        self.assertEqual(data["schema_version"], cal.SCHEMA_VERSION)
        recorded_sha = data["payload_sha256"]
        copy_without_sha = {k: v for k, v in data.items() if k != "payload_sha256"}
        self.assertEqual(recorded_sha, cal._sha256_bytes(cal._canonical_json_bytes(copy_without_sha)))
        self.assertEqual(data["calibration_metrics"]["counts"]["calibrated_devices_total"], 12)
        self.assertEqual(data["calibration_metrics"]["counts"]["measured_physical_devices"], 8)
        self.assertEqual(data["calibration_metrics"]["counts"]["spec_bounded_sibling_devices"], 4)
        self.assertEqual(data["calibration_metrics"]["ram_jetsam_fidelity"]["post_calibration_max_abs_error_pct"], 0.0)
        self.assertEqual(data["calibration_metrics"]["nvme_offload_and_decision_parity"]["offload_verdict_matches"], 8)
        self.assertTrue(data["calibration_metrics"]["zero_egress_baseline"]["all_measured_zero_egress"])
        repo_block = data.get("repo_physical_benchmarks")
        self.assertIsInstance(repo_block, dict)
        self.assertGreaterEqual(repo_block["model_benchmarks_ingested_count"], 9)
        self.assertGreaterEqual(repo_block["capability_maps_ingested_count"], 5)
        self.assertIn("dg8_android_adreno840_guard", repo_block["measured_wire_groups_covered_by_repo"])
        self.assertIn("dg9_android_seeker_hsm", repo_block["measured_wire_groups_covered_by_repo"])
        for cap_row in repo_block["capability_maps"]:
            self.assertIs(
                cap_row["airgap_verified"],
                False,
                f"unmeasured legacy capability map must fail closed to airgap_verified=False: {cap_row}",
            )

    def test_ingest_repo_capability_maps_and_model_benchmarks_skips_virtual_targets(self) -> None:
        caps = cal.ingest_capability_maps(REPO_ROOT / "benchmarks/mobile/capability_maps")
        bms = cal.ingest_model_benchmarks(REPO_ROOT / "benchmarks/mobile/model_benchmarks")
        self.assertGreaterEqual(len(caps), 5)
        self.assertGreaterEqual(len(bms), 9)
        cap_files = {c["source_file"] for c in caps}
        bm_files = {b["source_file"] for b in bms}
        for virtual_name in (
            "android_emulator-5554_adb.json",
            "ios_simulator_iphone_17_pro.json",
            "adb_sdk_gphone64_arm64_emulator_5554.json",
            "macos_host_metal.json",
            "summary.json",
        ):
            self.assertNotIn(virtual_name, cap_files)
            self.assertNotIn(virtual_name, bm_files)
        by_dg = {b["device_group"]: b for b in bms}
        self.assertIn("dg8_android_adreno840_guard", by_dg)
        self.assertEqual(by_dg["dg8_android_adreno840_guard"]["soc_model"], "SM8850")
        self.assertIn("dg9_android_seeker_hsm", by_dg)
        self.assertEqual(by_dg["dg9_android_seeker_hsm"]["soc_model"], "MT6878")
        for row in bms:
            self.assertEqual(len(row["source_sha256"]), 64)
        # Legacy repo capability_maps lack measured OS-socket zero-egress witness -> must default to False
        for cap_row in caps:
            self.assertIs(
                cap_row["airgap_verified"],
                False,
                f"Legacy unmeasured capability map {cap_row['source_file']} must not propagate airgap_verified=True",
            )

    def test_airgap_verified_requires_measured_os_socket_zero_egress_witness_and_blocks_ios(self) -> None:
        # 1. Legacy receipt with airgap_verified=True but no os_socket_egress_measured witness -> False
        self.assertIs(
            cal._evaluate_capability_map_airgap_verified(
                {"platform": "android", "airgap_verified": True},
                platform="android",
            ),
            False,
        )

        # 2. Android receipt with explicit measured OS-socket witness + 0 post-lock TX + 0 cloud bytes -> True
        valid_android = {
            "platform": "android",
            "airgap_verified": True,
            "os_socket_egress_measured": True,
            "post_lock_tx_bytes": 0,
            "cloud_egress_bytes": 0,
        }
        self.assertIs(
            cal._evaluate_capability_map_airgap_verified(valid_android, platform="android"),
            True,
        )

        # Nested witness dict is also honored when all three conditions hold
        nested_android = {
            "platform": "android",
            "airgap_witness": {
                "os_socket_egress_measured": True,
                "post_lock_tx_bytes": 0,
                "cloud_bytes": 0,
            },
        }
        self.assertIs(
            cal._evaluate_capability_map_airgap_verified(nested_android, platform="android"),
            True,
        )

        # 3. Non-boolean os_socket_egress_measured, non-zero post-lock TX, non-zero cloud bytes, or explicit False -> False
        for bad_case in (
            {**valid_android, "os_socket_egress_measured": False},
            {**valid_android, "os_socket_egress_measured": 1},
            {**valid_android, "os_socket_egress_measured": "true"},
            {**valid_android, "post_lock_tx_bytes": 12},
            {**valid_android, "cloud_egress_bytes": 1},
            {**valid_android, "airgap_verified": False},
            {"platform": "android", "os_socket_egress_measured": True, "post_lock_tx_bytes": 0},
            {"platform": "android", "os_socket_egress_measured": True, "cloud_egress_bytes": 0},
        ):
            self.assertIs(
                cal._evaluate_capability_map_airgap_verified(bad_case, platform="android"),
                False,
                f"Expected False for {bad_case}",
            )

        # 4. iOS / iPadOS sandboxed receipts MUST NEVER report airgap_verified=True even if witness fields claim 0
        forged_ios = {
            "platform": "ios",
            "airgap_verified": True,
            "os_socket_egress_measured": True,
            "post_lock_tx_bytes": 0,
            "cloud_egress_bytes": 0,
        }
        self.assertIs(cal._evaluate_capability_map_airgap_verified(forged_ios, platform="ios"), False)
        self.assertIs(cal._evaluate_capability_map_airgap_verified(forged_ios, platform="ipados"), False)

    def test_include_repo_benchmarks_upgrades_dg8_and_dg9_honestly_and_renders_png(self) -> None:
        payload = cal.build_calibration_payload(
            use_embedded_snapshot=True,
            include_repo_benchmarks=True,
            timestamp_utc="2026-12-20T00:00:00Z",
        )
        counts = payload["calibration_metrics"]["counts"]
        self.assertEqual(counts["calibrated_devices_total"], 12)
        self.assertEqual(counts["measured_physical_devices"], 10)
        self.assertEqual(counts["spec_bounded_sibling_devices"], 2)
        self.assertEqual(counts["canonical_wire_groups_measured"], 8)
        self.assertEqual(counts["canonical_wire_groups_spec_bounded"], 4)
        self.assertEqual(counts["measured_browserstack_sessions_total"], 24)
        # dg8 and dg9 upgraded to measured; unprobed axes remain None (Rule 3 honesty)
        by_dg = {d["device_group"]: d for d in payload["calibrated_devices"]}
        dg8 = by_dg["dg8_android_adreno840_guard"]
        dg9 = by_dg["dg9_android_seeker_hsm"]
        self.assertEqual(dg8["provenance"], cal.PROVENANCE_MEASURED)
        self.assertEqual(dg8["soc_model"], "SM8850")
        self.assertEqual(dg8["ram_calibration"]["real_measured_ram_mib"], 5305)
        self.assertAlmostEqual(dg8["throughput_calibration"]["real_q4_0_270m_tok_per_sec"], 86.7, places=1)
        self.assertIsNone(dg8["offload_calibration"]["real_lru50_ms_per_token"])
        self.assertIsNone(dg8["pq_passport_calibration"]["real_mldsa65_verify_ms"])
        self.assertEqual(dg9["provenance"], cal.PROVENANCE_MEASURED)
        self.assertEqual(dg9["soc_model"], "MT6878")
        self.assertEqual(dg9["ram_calibration"]["real_measured_ram_mib"], 4080)
        # Unmeasured web & floor tablet groups stay honestly spec-bounded
        for gid in ("dg1_ios_floor_tablet", "dg5_android_floor_tablet", "dg11_web_webgpu_128m", "dg12_web_wasm_simd_cpu"):
            self.assertEqual(payload["device_groups"][gid]["provenance"], cal.PROVENANCE_SPEC_BOUNDED)
        # PNG chart still renders cleanly with 10 measured devices
        with tempfile.TemporaryDirectory() as tmp:
            png_path = pathlib.Path(tmp) / "cal_10_measured.png"
            meta = cal.render_calibration_png(payload, png_path)
            self.assertEqual((meta["width"], meta["height"]), (1840, 1326))
            self.assertEqual(len(meta["sha256"]), 64)

    def test_synthetic_tab_a9_and_ipad_9th_upgrade_keeps_web_groups_spec_bounded_and_egress_honest(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bm_dir = pathlib.Path(tmp) / "model_benchmarks"
            cap_dir = pathlib.Path(tmp) / "capability_maps"
            bm_dir.mkdir()
            cap_dir.mkdir()
            # Copy real S26 and Seeker benchmarks + add synthetic Tab A9+ (missing egress) and iPad 9th Gen
            for fname in ("bs_android_samsung_galaxy_s26.json", "adb_seeker_sm02g4061995835.json"):
                src = REPO_ROOT / "benchmarks/mobile/model_benchmarks" / fname
                (bm_dir / fname).write_bytes(src.read_bytes())
            (bm_dir / "bs_android_samsung_galaxy_tab_a9_plus.json").write_text(json.dumps({
                "target": "browserstack-android",
                "device": "Samsung Galaxy Tab A9 Plus",
                "build_id": "b_taba9",
                "session_id": "s_taba9",
                "benchmark": {
                    "platform": "android",
                    "device_model": "SM-X210",
                    "soc_model": "SM6375",
                    "android_release": "14",
                    "total_ram_mb": 3482,
                    "initial_telemetry": {"available_ram_mb": 1075, "available_storage_mb": 38912},
                    "records": [{"model_id": "functiongemma-270m-it", "status": "measured", "decode_tps": 41.2, "compute_backend": "cpu-simd"}],
                },
            }), encoding="utf-8")
            (bm_dir / "bs_ios_ipad_9th.json").write_text(json.dumps({
                "target": "browserstack-ios",
                "device": "iPad 9th",
                "build_id": "b_ipad9",
                "session_id": "s_ipad9",
                "benchmark": {
                    "platform": "ios",
                    "device_model": "iPad12,2",
                    "os_version": "18.6",
                    "total_ram_mb": 2952,
                    "cloud_egress_bytes": 0,
                    "initial_telemetry": {"jetsam_available_ram_mb": 1833, "available_storage_mb": 43008, "cloud_egress_bytes": 0},
                    "records": [{"model_id": "functiongemma-270m-it", "status": "measured", "decode_tps": 107.5, "compute_backend": "apple-metal"}],
                },
            }), encoding="utf-8")
            payload = cal.build_calibration_payload(
                use_embedded_snapshot=True,
                capability_maps_dir=cap_dir,
                model_benchmarks_dir=bm_dir,
                include_repo_benchmarks=True,
            )
            counts = payload["calibration_metrics"]["counts"]
            self.assertEqual(counts["measured_physical_devices"], 12)
            self.assertEqual(counts["spec_bounded_sibling_devices"], 0)
            self.assertEqual(counts["canonical_wire_groups_measured"], 10)
            self.assertEqual(counts["canonical_wire_groups_spec_bounded"], 2)
            # Web wire groups ALWAYS remain CONSERVATIVE_SPEC_BOUNDED
            self.assertEqual(payload["device_groups"]["dg11_web_webgpu_128m"]["provenance"], cal.PROVENANCE_SPEC_BOUNDED)
            self.assertEqual(payload["device_groups"]["dg12_web_wasm_simd_cpu"]["provenance"], cal.PROVENANCE_SPEC_BOUNDED)
            # Tab A9+ omitted cloud_egress_bytes -> must NOT falsely claim zero_egress_verified
            dg5 = next(d for d in payload["calibrated_devices"] if d["device_group"] == "dg5_android_floor_tablet")
            self.assertFalse(dg5["egress_calibration"]["zero_egress_verified"])
            self.assertIsNone(dg5["egress_calibration"]["total_measured_egress_bytes"])
            self.assertFalse(payload["calibration_metrics"]["zero_egress_baseline"]["all_measured_zero_egress"])

    def test_capability_map_airgap_verified_honest_witness_policy(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            cap_dir = pathlib.Path(tmp) / "capability_maps"
            cap_dir.mkdir()
            # 1. Legacy unmeasured `airgap_verified: true` without OS socket witness -> False
            (cap_dir / "legacy_true.json").write_text(
                json.dumps({
                    "platform": "android",
                    "device_model": "Pixel 11 Pro",
                    "soc_or_platform": "Tensor G6",
                    "airgap_verified": True,
                }),
                encoding="utf-8",
            )
            # 2. Explicit measured witness on Android (`os_socket_egress_measured=True` + 0 post-lock TX + 0 cloud) -> True
            (cap_dir / "measured_witness_true.json").write_text(
                json.dumps({
                    "platform": "android",
                    "device_model": "SM-S931B",
                    "soc_or_platform": "SM8750",
                    "airgap_verified": True,
                    "os_socket_egress_measured": True,
                    "post_lock_tx_bytes": 0,
                    "cloud_bytes_sent": 0,
                }),
                encoding="utf-8",
            )
            # 3. Explicit measured failure `airgap_verified: false` -> False preserved even with 0 counters
            (cap_dir / "explicit_false.json").write_text(
                json.dumps({
                    "platform": "android",
                    "device_model": "Seeker",
                    "soc_or_platform": "MT6878",
                    "airgap_verified": False,
                    "os_socket_egress_measured": True,
                    "post_lock_tx_bytes": 0,
                    "cloud_bytes_sent": 0,
                }),
                encoding="utf-8",
            )
            # 4. iOS sandboxed platform -> False fail-closed even if legacy fields claim true
            (cap_dir / "ios_sandboxed.json").write_text(
                json.dumps({
                    "platform": "ios",
                    "device_model": "iPhone17,1",
                    "soc_or_platform": "A18 Pro",
                    "airgap_verified": True,
                    "os_socket_egress_measured": True,
                    "post_lock_tx_bytes": 0,
                    "cloud_bytes_sent": 0,
                }),
                encoding="utf-8",
            )

            rows = {r["source_file"]: r for r in cal.ingest_capability_maps(cap_dir)}
            self.assertIs(rows["legacy_true.json"]["airgap_verified"], False)
            self.assertIs(rows["measured_witness_true.json"]["airgap_verified"], True)
            self.assertIs(rows["explicit_false.json"]["airgap_verified"], False)
            self.assertIs(rows["ios_sandboxed.json"]["airgap_verified"], False)


if __name__ == "__main__":
    unittest.main()
