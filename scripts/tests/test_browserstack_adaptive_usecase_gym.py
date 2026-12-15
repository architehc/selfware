#!/usr/bin/env python3
"""Comprehensive stdlib unittest suite for Milestone M4:
scripts/browserstack_adaptive_usecase_gym.py &
benchmarks/mobile/browserstack_adaptive_turnaround_model.json.

100% Python 3.9+ stdlib-only (bare `python3 -m venv --without-pip` compatible).
ZERO live BrowserStack network calls; all live execution paths use unittest.mock.
"""

from __future__ import annotations

import base64
import contextlib
import io
import itertools
import json
import os
import pathlib
import sys
import tempfile
import unittest
from unittest import mock
import urllib.parse

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent.parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import browserstack_adaptive_usecase_gym as gym_bs  # noqa: E402
import browserstack_brand_coverage_planner as bcp  # noqa: E402


def _make_synthetic_session(
    *,
    session_id: str = "sess_001",
    build_id: str = "build_001",
    device: str = "Google Pixel 10 Pro",
    platform: str = "android",
    os_version: str = "16.0",
    status: str = "passed",
    created_at: str = "2026-12-14 10:00:00 UTC",
    start_time: str = "2026-12-14 10:00:25 +0000",
    duration: int = 80,
    testcases: list | None = None,
) -> dict:
    if testcases is None:
        testcases = [
            {
                "name": "testOne",
                "start_time": "2026-12-14 10:00:40 +0000",
                "status": "passed",
                "duration": "12.5",
                "crash_logs_count": "0",
            },
            {
                "name": "testTwo",
                "start_time": "2026-12-14 10:01:05 +0000",
                "status": "passed",
                "duration": "15.0",
                "crash_logs_count": "0",
            },
        ]
    return {
        "id": session_id,
        "name": device,
        "status": status,
        "start_time": start_time,
        "duration": duration,
        "device": device,
        "os": platform,
        "os_version": os_version,
        "build_hashed_id": build_id,
        "created_at": created_at,
        "testcases": {
            "count": len(testcases),
            "status": {"passed": len(testcases), "failed": 0},
            "data": [{"class": "Suite", "testcases": testcases}],
        },
    }


class TestHardenedLogParser(unittest.TestCase):
    def test_parse_bs_duration_edge_cases(self) -> None:
        self.assertAlmostEqual(gym_bs.parse_bs_duration(12.5), 12.5)
        self.assertAlmostEqual(gym_bs.parse_bs_duration("8.714"), 8.714)
        self.assertAlmostEqual(gym_bs.parse_bs_duration("1.012.78"), 1012.78)
        self.assertAlmostEqual(gym_bs.parse_bs_duration("1,234.56s"), 1234.56)
        self.assertAlmostEqual(gym_bs.parse_bs_duration(-3.0), 0.0)
        with self.assertRaises(ValueError):
            gym_bs.parse_bs_duration(True)
        with self.assertRaises(ValueError):
            gym_bs.parse_bs_duration("not-a-number")
        for bad_multi_dot in ("1..2", ".1.2", "1.2."):
            with self.assertRaises(ValueError):
                gym_bs.parse_bs_duration(bad_multi_dot)

    def test_parse_session_detail_non_numeric_duration_graceful(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            p = pathlib.Path(tmp) / "failed_session.json"
            payload = _make_synthetic_session(
                status="failed",
                created_at="2026-12-14 10:00:00 UTC",
                start_time="2026-12-14 10:00:25 +0000",
                duration="N/A",
                testcases=[
                    {
                        "name": "testLaunchFailed",
                        "start_time": "2026-12-14 10:00:30 +0000",
                        "end_time": "2026-12-14 10:00:42 +0000",
                        "status": "error",
                        "duration": "",
                    }
                ],
            )
            payload["end_time"] = "2026-12-14 10:01:05 +0000"
            p.write_text(json.dumps(payload), encoding="utf-8")
            parsed = gym_bs.parse_session_detail(p)
            self.assertEqual(parsed.status, "failed")
            self.assertEqual(parsed.duration_s, 40.0)
            self.assertEqual(parsed.exec_s, 12.0)
            self.assertIsNotNone(parsed.duration_parse_warning)

    def test_parse_bs_timestamp_formats(self) -> None:
        dt_z = gym_bs.parse_bs_timestamp("2026-12-14 16:06:10 +0000")
        dt_utc = gym_bs.parse_bs_timestamp("2026-12-14 16:06:10 UTC")
        dt_iso = gym_bs.parse_bs_timestamp("2026-12-14T16:06:10.000Z")
        self.assertEqual(dt_z, dt_utc)
        self.assertEqual(dt_z, dt_iso)

        epoch_s = dt_z.timestamp()
        self.assertEqual(gym_bs.parse_bs_timestamp(epoch_s), dt_z)
        self.assertEqual(gym_bs.parse_bs_timestamp(epoch_s * 1000.0), dt_z)

    def test_parse_session_detail_skew_and_missing_end_time(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            p = pathlib.Path(tmp) / "session_detail.json"
            payload = _make_synthetic_session(
                device="iPhone 16e",
                platform="ios",
                os_version="18.3",
                created_at="2026-12-14 16:06:10 UTC",
                start_time="2026-12-14 16:06:40 +0000",
                duration=120,
                testcases=[
                    {
                        "name": "testSkewedStart",
                        "start_time": "2026-12-14 16:06:39 +0000",  # -1s boot skew
                        "status": "passed",
                        "duration": 45.0,
                        "video": "https://api.browserstack.com/video#t=0,45",
                    },
                    {
                        "name": "testMultiDot",
                        "start_time": "2026-12-14 16:07:27 +0000",
                        "status": "passed",
                        "duration": "1.012.78",
                    },
                ],
            )
            p.write_text(json.dumps(payload), encoding="utf-8")
            parsed = gym_bs.parse_session_detail(p)

            self.assertEqual(parsed.alloc_s, 30.0)
            self.assertEqual(parsed.raw_boot_skew_s, -1.0)
            self.assertEqual(parsed.boot_s, 0.0)
            self.assertAlmostEqual(parsed.exec_s, 1057.78, places=2)
            self.assertAlmostEqual(parsed.inter_tc_gap_s, 3.0, places=2)
            self.assertEqual(parsed.end_time_utc, "2026-12-14T16:08:40Z")
            self.assertTrue(parsed.video_enabled)
            self.assertFalse(parsed.video_clipped_risk)


class TestCanonicalDeviceReconciliation(unittest.TestCase):
    def test_provenance_enum_and_alias_normalization(self) -> None:
        self.assertEqual(
            gym_bs.PROVENANCE_ENUM,
            (
                "MEASURED_PHYSICAL_BROWSERSTACK",
                "MEASURED_LOCAL_CPU",
                "CALIBRATED_SIM2REAL",
                "ARCHITECTURE_SPEC_BOUNDED",
                "QUARANTINED",
            ),
        )
        self.assertEqual(
            gym_bs.normalize_provenance("CONSERVATIVE_SPEC_BOUNDED"),
            "ARCHITECTURE_SPEC_BOUNDED",
        )
        with self.assertRaises(ValueError):
            gym_bs.normalize_provenance("BOGUS_PROVENANCE")

    def test_dg1_to_dg8_mismatch_reconciled_by_device_key(self) -> None:
        reg = gym_bs.build_device_registry()
        audit = reg.reconcile_audit_report()
        self.assertTrue(audit["all_provenances_valid"])
        self.assertEqual(audit["measured_physical_count"], 8)
        self.assertGreaterEqual(len(audit["diverged_dg_mappings_reconciled"]), 4)

        # Verify each of the 4 diverged physical devices maps to its true spec & gym bridge
        ip15 = reg.resolve("iPhone 15-17")
        self.assertIsNotNone(ip15)
        self.assertEqual(ip15.calibration_group, "dg2_ios_mid_iphone")
        self.assertEqual(ip15.gym_short_id, "dg1")
        self.assertEqual(ip15.avail_ram_mib, 3064)
        self.assertAlmostEqual(ip15.measured_q4_tok_s, 138.4)
        self.assertEqual(ip15.provenance, "MEASURED_PHYSICAL_BROWSERSTACK")

        ip16e = reg.resolve("iPhone 16e-18.3", platform="ios", os_version="18.3")
        self.assertIsNotNone(ip16e)
        self.assertEqual(ip16e.profile_id, "bs_ios_iphone_16e_a18")
        self.assertEqual(ip16e.calibration_group, "dg3_ios_flagship_sme2")
        self.assertEqual(ip16e.gym_short_id, "dg2")
        self.assertTrue(ip16e.compact_sheet_detent_risk)

        moto = reg.resolve("Motorola Moto G71 5G-11.0")
        self.assertIsNotNone(moto)
        self.assertEqual(moto.calibration_group, "dg6_android_legacy_nongms")
        self.assertEqual(moto.gym_short_id, "dg5")
        self.assertAlmostEqual(moto.measured_q4_tok_s, 42.3)

        pix10 = reg.resolve("Google Pixel 10 Pro-16.0")
        self.assertIsNotNone(pix10)
        self.assertEqual(pix10.calibration_group, "dg7_android_flagship_vulkan")
        self.assertEqual(pix10.gym_short_id, "dg8")
        self.assertEqual(pix10.offload_verdict, "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE")

        # Spec-bounded sibling must normalize CONSERVATIVE_SPEC_BOUNDED -> ARCHITECTURE_SPEC_BOUNDED
        ipad9 = reg.resolve("spec_ios_dg1_ipad_9th_a13")
        self.assertIsNotNone(ipad9)
        self.assertEqual(ipad9.provenance, "ARCHITECTURE_SPEC_BOUNDED")

    def test_reconcile_catalog_devices(self) -> None:
        cat = [
            bcp.CatalogDevice(
                device="iPhone 16e",
                platform="ios",
                os_version="18",
                os_info=bcp.parse_os_version("18"),
                brand="Apple",
                form_factor="phone",
            ),
            bcp.CatalogDevice(
                device="Xiaomi 15",
                platform="android",
                os_version="15.0",
                os_info=bcp.parse_os_version("15.0"),
                brand="Xiaomi",
                form_factor="phone",
            ),
        ]
        rec = gym_bs.reconcile_device_catalog(cat)
        self.assertEqual(rec[0]["canonical_profile_id"], "bs_ios_iphone_16e_a18")
        self.assertEqual(rec[0]["provenance"], "MEASURED_PHYSICAL_BROWSERSTACK")
        self.assertIsNone(rec[1]["canonical_profile_id"])
        self.assertEqual(rec[1]["provenance"], "ARCHITECTURE_SPEC_BOUNDED")

    def test_resolve_os_major_provenance_guard_and_short_oem_aliases(self) -> None:
        reg = gym_bs.build_device_registry()
        # Untested OS major versions must NOT inherit MEASURED_PHYSICAL_BROWSERSTACK
        for ident, kw in (
            ("iPhone 15-18.0", {}),
            ("iPhone 15", {"os_version": "18.0"}),
            ("iPhone 16e-19.0", {}),
            ("Google Pixel 10 Pro-15.0", {}),
        ):
            prof = reg.resolve(ident, **kw)
            self.assertIsNotNone(prof, msg=f"Expected bounded profile for {ident}")
            self.assertEqual(prof.provenance, "ARCHITECTURE_SPEC_BOUNDED")
            self.assertFalse(prof.is_physically_measured)
            self.assertTrue(prof.os_extrapolated)

        # Strict catalog reconciliation rejects OS-major bleed from measured profiles
        cat_mismatch = [
            bcp.CatalogDevice(
                device="iPhone 15",
                platform="ios",
                os_version="18.0",
                os_info=bcp.parse_os_version("18.0"),
                brand="Apple",
                form_factor="phone",
            )
        ]
        rec = gym_bs.reconcile_device_catalog(cat_mismatch, registry=reg)
        self.assertIsNone(rec[0]["canonical_profile_id"])
        self.assertEqual(rec[0]["provenance"], "ARCHITECTURE_SPEC_BOUNDED")

        # Short OEM-omitted aliases resolve cleanly
        tab_a9 = reg.resolve("Galaxy Tab A9 Plus")
        self.assertIsNotNone(tab_a9)
        self.assertEqual(tab_a9.profile_id, "spec_android_dg5_tab_a9_plus_sd695")
        s26 = reg.resolve("Galaxy S26 Ultra")
        self.assertIsNotNone(s26)
        self.assertEqual(s26.profile_id, "spec_android_dg8_s26_ultra_adreno840")


class TestTurnaroundAnalyzerAndModel(unittest.TestCase):
    def test_committed_turnaround_model_valid(self) -> None:
        model_path = gym_bs.DEFAULT_TURNAROUND_MODEL_PATH
        self.assertTrue(model_path.is_file(), f"Missing committed model at {model_path}")
        raw_text = model_path.read_text(encoding="utf-8")
        self.assertNotIn("BROWSERSTACK_ACCESS_KEY", raw_text)
        self.assertNotIn("auth_token=", raw_text)

        model = json.loads(raw_text)
        gym_bs._validate_turnaround_model(model)
        self.assertEqual(model["concurrency_cap"], 2)
        self.assertEqual(model["provenance"], "MEASURED_PHYSICAL_BROWSERSTACK")
        # Synced for settled Wave 10 corpus addition (181->183 total, 127->129 non-scratch)
        self.assertEqual(model["source_inventories"]["total_unique_sessions"], 183)
        self.assertEqual(model["source_inventories"]["core_sessions_count"], 23)
        self.assertEqual(model["source_inventories"]["extended_non_scratch_count"], 129)
        self.assertEqual(model["source_inventories"]["scratch_sessions_count"], 54)
        self.assertEqual(model["video_clipping_anomaly"]["clipped_outlier"]["duration_s"], 509.0)
        self.assertAlmostEqual(
            model["video_clipping_anomaly"]["clipped_outlier"]["observed_mp4_duration_s"], 6.17
        )
        s2r = model["sim2real_prefilter_multiplier"]
        self.assertEqual(s2r["provenance"], "CALIBRATED_SIM2REAL")
        self.assertGreater(s2r["speedup_vs_physical_2dev_batch_p50"], 1000.0)

    def test_analyze_turnaround_synthetic_fixture_and_missing_root_fallback(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            core = root / "browserstack_real_device_benchmarks"
            (core / "dev_a").mkdir(parents=True)
            (core / "dev_b").mkdir(parents=True)

            s1 = _make_synthetic_session(
                session_id="s1", build_id="b1", device="Google Pixel 10 Pro", platform="android", os_version="16.0", duration=90
            )
            s2 = _make_synthetic_session(
                session_id="s2", build_id="b1", device="Samsung Galaxy S25 Ultra", platform="android", os_version="15.0", duration=100
            )
            (core / "dev_a" / "session_detail.json").write_text(json.dumps(s1), encoding="utf-8")
            (core / "dev_b" / "session_detail.json").write_text(json.dumps(s2), encoding="utf-8")

            out_json = root / "out_model.json"
            model = gym_bs.analyze_turnaround(
                artifact_root=root, output_path=out_json, include_rust_oracle_timing=False
            )
            self.assertTrue(out_json.is_file())
            self.assertEqual(model["source_inventories"]["total_unique_sessions"], 2)
            core_sum = model["per_run_summaries"]["browserstack_real_device_benchmarks"]
            self.assertEqual(core_sum["two_device_builds_count"], 1)
            self.assertEqual(core_sum["two_device_batch_wall_s"]["p50"], 125.0)
            self.assertGreater(core_sum["device_runs_per_hour_2x_p50"], 50.0)

        # Missing root gracefully validates committed default model
        fallback = gym_bs.analyze_turnaround(
            artifact_root=pathlib.Path("/nonexistent_artifact_root_xyz"),
            output_path=gym_bs.DEFAULT_TURNAROUND_MODEL_PATH,
            include_rust_oracle_timing=False,
        )
        self.assertEqual(fallback["schema_version"], gym_bs.TURNAROUND_MODEL_SCHEMA_VERSION)


class TestAdaptiveSchedulerAndPacking(unittest.TestCase):
    def test_batch_size_hard_clamped_and_platform_homogeneous(self) -> None:
        self.assertEqual(gym_bs.clamp_batch_size(99), 2)
        self.assertEqual(gym_bs.clamp_batch_size(0), 1)
        self.assertEqual(gym_bs.clamp_batch_size(-5), 1)

        plan = gym_bs.plan_adaptive_wave(
            summaries_dir=None,
            wave_size=6,
            batch_size=99,
            max_session_sec=120.0,
        )
        self.assertEqual(plan["effective_batch_size"], 2)
        self.assertEqual(plan["max_concurrent_sessions"], 2)
        self.assertGreater(plan["batches_count"], 0)
        for batch in plan["batches"]:
            self.assertLessEqual(batch["concurrency"], 2)
            self.assertEqual(len(set(batch["devices"])), len(batch["devices"]))
            platforms = {s["platform"] for s in batch["sessions"]}
            self.assertEqual(len(platforms), 1)
            for sess in batch["sessions"]:
                self.assertLessEqual(sess["predicted_session_duration_s"], 120.0)
                self.assertTrue(sess["video_clipping_safe"])
                if not sess["single_tc_fallback"]:
                    self.assertGreaterEqual(sess["tc_count"], 2)
                    self.assertLessEqual(sess["tc_count"], 4)

    def test_pack_sessions_2_to_4_tcs_and_single_tc_fallback(self) -> None:
        tcs = [
            {
                "scenario_id": f"sc_{i}",
                "capability_profile": "airplane_mode_sovereign_proof",
                "estimated_exec_s": 15.0,
                "information_gain": 0.9 - i * 0.05,
                "android_test_class": "design.selfware.substrate.Test",
                "ios_only_testing": "SelfwareTests/Test",
            }
            for i in range(6)
        ]
        tcs.append(
            {
                "scenario_id": "sc_heavy",
                "capability_profile": "airplane_mode_sovereign_proof",
                "estimated_exec_s": 75.0,
                "information_gain": 0.99,
                "android_test_class": "design.selfware.substrate.HeavyTest",
                "ios_only_testing": "SelfwareTests/HeavyTest",
            }
        )
        packed = gym_bs.pack_device_sessions(
            tcs,
            device_key="iPhone 16e-18",
            platform="ios",
            phase_model=gym_bs.DEFAULT_PLATFORM_PHASE_MODELS["ios"],
            max_session_sec=120.0,
        )
        heavy_sess = [s for s in packed if s["single_tc_fallback"]]
        self.assertEqual(len(heavy_sess), 1)
        self.assertEqual(heavy_sess[0]["tc_count"], 1)
        self.assertEqual(heavy_sess[0]["fallback_reason"], "single_tc_exceeds_60s_budget")
        for s in packed:
            if not s["single_tc_fallback"]:
                self.assertGreaterEqual(s["tc_count"], 2)
                self.assertLessEqual(s["tc_count"], 4)
                self.assertLessEqual(s["predicted_session_duration_s"], 120.0)

    def test_capability_mapping_and_filters(self) -> None:
        air_ios = gym_bs._capability_payload_preview(
            platform="ios",
            device_key="iPhone 16e-18",
            capability_profile="airplane_mode_sovereign_proof",
            test_targets=("SelfwareSubstrateRealDeviceUITests/Wave9VisualCraftRealDeviceUITests",),
        )
        self.assertEqual(air_ios["networkProfile"], "airplane-mode")
        self.assertFalse(air_ios["networkLogs"])
        self.assertIn("only-testing", air_ios)

        bio_and = gym_bs._capability_payload_preview(
            platform="android",
            device_key="Google Pixel 10 Pro-16.0",
            capability_profile="biometric_vault_gate",
            test_targets=("design.selfware.substrate.ScreenSizeAndPermissionsInstrumentedTest",),
        )
        self.assertTrue(bio_and["enableBiometric"])
        self.assertIn("-e class", bio_and["instrumentation_filter_preview"])

        cam_and = gym_bs._capability_payload_preview(
            platform="android",
            device_key="Samsung Galaxy S25 Ultra-15.0",
            capability_profile="camera_media_injection",
            test_targets=("design.selfware.substrate.Wave7AppsAndStylesVisualE2ETest",),
        )
        self.assertTrue(cam_and["enableCameraImageInjection"])

        gps_and = gym_bs._capability_payload_preview(
            platform="android",
            device_key="Motorola Moto G71 5G-11.0",
            capability_profile="gps_and_network_throttle",
            test_targets=("design.selfware.substrate.Wave7AppsAndStylesVisualE2ETest",),
        )
        self.assertEqual(gps_and["networkProfile"], "2g-gprs-lossy")
        self.assertIn(",", gps_and["gpsLocation"])

    def test_graceful_fallback_when_m2_m3_files_absent(self) -> None:
        with mock.patch.object(gym_bs, "DEFAULT_NOVEL_BENCH_PATH", pathlib.Path("/nonexistent/novel.jsonl")), \
             mock.patch.object(gym_bs, "DEFAULT_UX_BENCH_PATH", pathlib.Path("/nonexistent/ux.jsonl")), \
             mock.patch.object(gym_bs, "DEFAULT_UX_SCORER_PATH", pathlib.Path("/nonexistent/scorer.py")):
            plan = gym_bs.plan_adaptive_wave(summaries_dir=None, wave_size=4, batch_size=2)
            self.assertGreater(plan["sessions_planned_count"], 0)
            ux = gym_bs.score_ux_trajectory_with_fallback(
                [
                    {"role": "user", "text": "nyc tmrw"},
                    {"role": "assistant", "text": "New York ready. Undo available.", "quick_reply_chips": ["Details", "Undo"]},
                ]
            )
            self.assertEqual(ux["scorer_source"], "stdlib_fallback")
            self.assertGreaterEqual(ux["overall_score"], 0.8)

            # Verify fallback catches wall-of-text, re-asked slot, and >4 chips
            bad_ux = gym_bs.score_ux_trajectory_with_fallback(
                [
                    {"role": "user", "text": "book flight"},
                    {
                        "role": "assistant",
                        "text": "What is your city? " + ("x" * 450),
                        "quick_reply_chips": ["A", "B", "C", "D", "E"],
                    },
                ],
                context_entities={"city": "Zurich"},
            )
            self.assertEqual(bad_ux["scorer_source"], "stdlib_fallback")
            self.assertGreaterEqual(len(bad_ux["violations"]), 3)
            self.assertLessEqual(bad_ux["r5_ux_theory_mp"], 250)

    def test_pack_sessions_donor_borrow_sync_and_single_tc_over_120s_preview(self) -> None:
        # 1. Donor-borrow on 9 iOS 5s TCs (4+4+1 -> 3+4+2): previews & mean IG must stay exact
        ios_tcs = [
            {
                "scenario_id": f"d{i}",
                "capability_profile": "airplane_mode_sovereign_proof",
                "estimated_exec_s": 5.0,
                "information_gain": round(0.95 - i * 0.05, 4),
                "android_test_class": f"design.selfware.substrate.D{i}Test",
                "ios_only_testing": f"SelfwareTests/d{i}UITests",
            }
            for i in range(9)
        ]
        packed_ios = gym_bs.pack_device_sessions(
            ios_tcs,
            device_key="iPhone 16e-18",
            platform="ios",
            phase_model=gym_bs.DEFAULT_PLATFORM_PHASE_MODELS["ios"],
            max_session_sec=120.0,
        )
        all_targets: list[str] = []
        for s in packed_ios:
            expected_targets = [tc["ios_only_testing"] for tc in s["testcases"]]
            self.assertEqual(s["tc_count"], len(s["testcases"]))
            self.assertEqual(s["capability_payload_preview"]["only-testing"], expected_targets)
            expected_ig = round(sum(tc["information_gain"] for tc in s["testcases"]) / len(s["testcases"]), 4)
            self.assertAlmostEqual(s["mean_information_gain"], expected_ig, places=4)
            self.assertIn("exceeds_budget", s)
            self.assertFalse(s["exceeds_budget"])
            all_targets.extend(expected_targets)
        self.assertEqual(len(all_targets), 9)
        self.assertEqual(len(set(all_targets)), 9)

        # 2. Single 90s Android TC exceeds 120s budget AND still populates capability_payload_preview
        android_90s = [
            {
                "scenario_id": "and_90",
                "capability_profile": "biometric_vault_gate",
                "estimated_exec_s": 90.0,
                "information_gain": 0.9,
                "android_test_class": "design.selfware.substrate.BiometricHeavyTest",
                "ios_only_testing": "SelfwareTests/BiometricHeavyUITests",
            }
        ]
        packed_and = gym_bs.pack_device_sessions(
            android_90s,
            device_key="Google Pixel 10 Pro-16.0",
            platform="android",
            phase_model=gym_bs.DEFAULT_PLATFORM_PHASE_MODELS["android"],
            max_session_sec=120.0,
        )
        self.assertEqual(len(packed_and), 1)
        s0 = packed_and[0]
        self.assertGreater(s0["predicted_session_duration_s"], 120.0)
        self.assertTrue(s0["exceeds_budget"])
        self.assertFalse(s0["video_clipping_safe"])
        self.assertIn("capability_payload_preview", s0)
        self.assertEqual(s0["capability_payload_preview"]["class"], ["design.selfware.substrate.BiometricHeavyTest"])
        self.assertTrue(s0["capability_payload_preview"]["enableBiometric"])

    def test_schedule_batches_capability_homogeneous_and_catalog_markers(self) -> None:
        plan = gym_bs.plan_adaptive_wave(summaries_dir=None, wave_size=8, batch_size=2)
        for b in plan["batches"]:
            caps = {s["capability_profile"] for s in b["sessions"]}
            self.assertEqual(len(caps), 1, msg=f"Heterogeneous capabilities in batch: {caps}")
            for s in b["sessions"]:
                self.assertIn("browserstack_catalog_verified", s)
                self.assertIn("executable_on_browserstack", s)
                if "spec)" in s["device_key"].lower():
                    self.assertFalse(s["browserstack_catalog_verified"])
                    self.assertFalse(s["executable_on_browserstack"])

        # Explicit catalog verifies real devices
        cat = [
            bcp.CatalogDevice(
                device="iPhone 16e",
                platform="ios",
                os_version="18.3",
                os_info=bcp.parse_os_version("18.3"),
                brand="Apple",
                form_factor="phone",
            ),
            bcp.CatalogDevice(
                device="iPad Air 13 2025",
                platform="ios",
                os_version="18",
                os_info=bcp.parse_os_version("18"),
                brand="Apple",
                form_factor="tablet",
            ),
        ]
        cat_plan = gym_bs.plan_adaptive_wave(catalog_devices=cat, summaries_dir=None, wave_size=2, batch_size=2)
        for rd in cat_plan["reconciled_devices"]:
            self.assertTrue(rd["browserstack_catalog_verified"])
            self.assertTrue(rd["executable_on_browserstack"])


class TestReceiptScoringAndENL1(unittest.TestCase):
    def test_exhaustive_64_state_enl1_routing(self) -> None:
        """Exhaustively verify all 2^6 = 64 gate combinations against Lean DatasetEnrichmentSoundness.lean."""
        seen_buckets = set()
        for pii, air, lean, ui, gym_ok, leak in itertools.product((False, True), repeat=6):
            bucket = gym_bs.route_enl1_trace(
                pii_scrubbed=pii,
                airlock_ok=air,
                lean_ok=lean,
                ui_oracle_ok=ui,
                gym_replay_ok=gym_ok,
                zero_leak_ok=leak,
            )
            seen_buckets.add(bucket)
            if (not pii) or (not leak):
                self.assertEqual(bucket, "rejected_discard")
            elif air and lean and ui and gym_ok:
                self.assertEqual(bucket, "positive_sft_pool")
            else:
                self.assertEqual(bucket, "negative_dpo_quarantine")
        self.assertEqual(seen_buckets, set(gym_bs.ENL1_BUCKETS))

    def test_score_receipt_positive_vs_egress_ui_ux_and_pii_failures(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            d = pathlib.Path(tmp)
            sess_path = d / "session_detail.json"
            log_path = d / "device.log"
            sess_path.write_text(
                json.dumps(
                    _make_synthetic_session(
                        device="iPhone 16e", platform="ios", os_version="18.3", duration=110
                    )
                ),
                encoding="utf-8",
            )
            log_path.write_text(
                "TrafficStats UID TX delta=0 B\n"
                'SELFWARE_WAVE9_RECEIPT:{"suite":"wave9","ambient_egress_bytes":0,"clipped_elements_count":0,"touch_target_violations_count":0,"safe_area_cleared":true,"luminance_delta":0.75}\n',
                encoding="utf-8",
            )
            ok_res = gym_bs.score_receipt(session_json=sess_path, log_file=log_path)
            self.assertTrue(ok_res["zero_egress"]["passed"])
            self.assertTrue(ok_res["ui_oracle"]["ui_oracle_ok"])
            self.assertEqual(ok_res["enl1"]["bucket"], "positive_sft_pool")

            # Non-zero egress -> airlock fail -> negative_dpo_quarantine
            bad_egress_log = d / "bad_egress.log"
            bad_egress_log.write_text("TrafficStats UID TX delta=512 B\n", encoding="utf-8")
            eg_res = gym_bs.score_receipt(session_json=sess_path, log_file=bad_egress_log)
            self.assertFalse(eg_res["zero_egress"]["passed"])
            self.assertFalse(eg_res["enl1"]["gates"]["airlock_ok"])
            self.assertEqual(eg_res["enl1"]["bucket"], "negative_dpo_quarantine")

            # PII in trace -> rejected_discard (even if everything else is clean)
            pii_receipt = d / "pii_receipt.json"
            pii_receipt.write_text(
                json.dumps(
                    {
                        "device_key": "iPhone 16e-18",
                        "platform": "ios",
                        "session_status": "passed",
                        "ambient_egress_bytes": 0,
                        "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
                        "trace_text": "Contact user@example.com with SSN 123-45-6789",
                    }
                ),
                encoding="utf-8",
            )
            pii_res = gym_bs.score_receipt(pii_receipt)
            self.assertFalse(pii_res["enl1"]["gates"]["pii_scrubbed"])
            self.assertEqual(pii_res["enl1"]["bucket"], "rejected_discard")

            # UI violation + blaming UX -> negative_dpo_quarantine
            bad_ui_receipt = d / "bad_ui_receipt.json"
            bad_ui_receipt.write_text(
                json.dumps(
                    {
                        "device_key": "Samsung Galaxy S25 Ultra-15.0",
                        "platform": "android",
                        "session_status": "passed",
                        "ambient_egress_bytes": 0,
                        "assertions": {
                            "clipped_elements_count": 2,
                            "touch_target_violations_count": 1,
                            "drag_handle_contrast": 1.8,
                            "chip_crowding_violations": 1,
                        },
                        "ux_turns": [
                            {"role": "user", "text": "nyc"},
                            {"role": "assistant", "text": "Invalid input. Type 1 for billing."},
                        ],
                    }
                ),
                encoding="utf-8",
            )
            ui_res = gym_bs.score_receipt(bad_ui_receipt)
            self.assertFalse(ui_res["ui_oracle"]["ui_oracle_ok"])
            self.assertFalse(ui_res["enl1"]["gates"]["ui_oracle_ok"])
            self.assertEqual(ui_res["enl1"]["bucket"], "negative_dpo_quarantine")

            # Missing egress proof fails closed + 509s session triggers repack recommendation + latency band check
            no_proof = d / "no_proof_509s.json"
            no_proof.write_text(
                json.dumps(
                    _make_synthetic_session(
                        device="iPhone 16e", platform="ios", os_version="18.3", duration=509
                    )
                ),
                encoding="utf-8",
            )
            np_res = gym_bs.score_receipt(no_proof)
            self.assertFalse(np_res["zero_egress"]["passed"])
            self.assertTrue(any(r["action"] == "repack_session_under_120s" for r in np_res["next_wave_recommendations"]))

            slow_receipt = d / "slow_receipt.json"
            slow_receipt.write_text(
                json.dumps(
                    {
                        "device_key": "iPhone 16e-18",
                        "platform": "ios",
                        "session_status": "passed",
                        "ambient_egress_bytes": 0,
                        "measured_q4_tok_s": 50.0,  # < 0.70 * 171.0
                        "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
                    }
                ),
                encoding="utf-8",
            )
            slow_res = gym_bs.score_receipt(slow_receipt)
            self.assertFalse(slow_res["latency_calibration"]["passed"])
            self.assertFalse(slow_res["enl1"]["gates"]["gym_replay_ok"])
            self.assertEqual(slow_res["enl1"]["bucket"], "negative_dpo_quarantine")
            self.assertFalse(slow_res["ux_theory"]["ux_turns_present"])
            self.assertEqual(slow_res["ux_theory"]["ux_source"], "not_present_default_neutral")

    def test_score_receipt_fail_closed_enl1_log_receipt_merging_and_secret_detection(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            d = pathlib.Path(tmp)
            sess_path = d / "session_detail.json"
            sess_path.write_text(
                json.dumps(
                    _make_synthetic_session(
                        device="iPhone 16e", platform="ios", os_version="18.3", duration=110
                    )
                ),
                encoding="utf-8",
            )

            # 1. Wave9 UI violations inside log_file must fail ui_oracle_ok & lean_ok (never positive_sft_pool)
            bad_w9_log = d / "bad_w9_ui.log"
            bad_w9_log.write_text(
                "TrafficStats UID TX delta=0 B\n"
                'SELFWARE_WAVE9_RECEIPT:{"suite":"wave9","ambient_egress_bytes":0,"clipped_elements_count":5,"touch_target_violations_count":2,"safe_area_cleared":false}\n',
                encoding="utf-8",
            )
            w9_res = gym_bs.score_receipt(session_json=sess_path, log_file=bad_w9_log)
            self.assertFalse(w9_res["ui_oracle"]["ui_oracle_ok"])
            self.assertFalse(w9_res["enl1"]["gates"]["ui_oracle_ok"])
            self.assertFalse(w9_res["enl1"]["gates"]["lean_ok"])
            self.assertEqual(w9_res["enl1"]["bucket"], "negative_dpo_quarantine")

            # 2. Wave9 ambient_egress_bytes > 0 in log_file without TrafficStats fails zero_egress
            bad_w9_egress = d / "bad_w9_egress.log"
            bad_w9_egress.write_text(
                'SELFWARE_WAVE9_RECEIPT:{"suite":"wave9","ambient_egress_bytes":256,"assertions":{"clipped_elements_count":0,"touch_target_violations_count":0}}\n',
                encoding="utf-8",
            )
            eg_res = gym_bs.score_receipt(session_json=sess_path, log_file=bad_w9_egress)
            self.assertFalse(eg_res["zero_egress"]["passed"])
            self.assertFalse(eg_res["enl1"]["gates"]["airlock_ok"])
            self.assertEqual(eg_res["enl1"]["bucket"], "negative_dpo_quarantine")

            # 3. REALWORLD_QA_RECEIPT biometric fail-open & OCR quarantine breach propagate to ui_eval + lean_ok
            rw_log = d / "bad_rw.log"
            rw_log.write_text(
                'REALWORLD_QA_RECEIPT:{"profile":"biometric_vault_gate","biometric_outcome":"fail","vault_unlocked":true,"cloud_egress_bytes":0,"biometric_egress_bytes":0}\n',
                encoding="utf-8",
            )
            rw_res = gym_bs.score_receipt(session_json=sess_path, log_file=rw_log)
            self.assertFalse(rw_res["ui_oracle"]["ui_oracle_ok"])
            self.assertFalse(rw_res["enl1"]["gates"]["ui_oracle_ok"])
            self.assertFalse(rw_res["enl1"]["gates"]["lean_ok"])
            self.assertEqual(rw_res["enl1"]["bucket"], "negative_dpo_quarantine")

            # 4. Spoofed enl1_gates CANNOT bypass computed PII / egress / UI failures (strictly fail-closed)
            spoof_receipt = d / "spoof_enl1.json"
            spoof_receipt.write_text(
                json.dumps(
                    {
                        "device_key": "iPhone 16e-18",
                        "platform": "ios",
                        "session_status": "passed",
                        "ambient_egress_bytes": 500,
                        "assertions": {"clipped_elements_count": 3, "touch_target_violations_count": 0},
                        "trace_text": "leak user@example.com",
                        "ux_turns": [
                            {"role": "user", "text": "nyc"},
                            {"role": "assistant", "text": "Summary: New York ready.", "quick_reply_chips": ["Undo"]},
                        ],
                        "enl1_gates": {
                            "pii_scrubbed": True,
                            "airlock_ok": True,
                            "lean_ok": True,
                            "ui_oracle_ok": True,
                            "gym_replay_ok": True,
                            "zero_leak_ok": True,
                        },
                    }
                ),
                encoding="utf-8",
            )
            sp_res = gym_bs.score_receipt(spoof_receipt)
            self.assertTrue(sp_res["ux_theory"]["ux_turns_present"])
            self.assertEqual(sp_res["ux_theory"]["ux_source"], "measured_turns")
            self.assertFalse(sp_res["enl1"]["gates"]["pii_scrubbed"])
            self.assertFalse(sp_res["enl1"]["gates"]["airlock_ok"])
            self.assertFalse(sp_res["enl1"]["gates"]["lean_ok"])
            self.assertFalse(sp_res["enl1"]["gates"]["ui_oracle_ok"])
            self.assertEqual(sp_res["enl1"]["bucket"], "rejected_discard")

            # External enl1_gates CAN veto/tighten a passing computed gate
            veto_receipt = d / "veto_enl1.json"
            veto_receipt.write_text(
                json.dumps(
                    {
                        "device_key": "iPhone 16e-18",
                        "platform": "ios",
                        "session_status": "passed",
                        "ambient_egress_bytes": 0,
                        "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
                        "enl1_gates": {"ui_oracle_ok": False},
                    }
                ),
                encoding="utf-8",
            )
            vt_res = gym_bs.score_receipt(veto_receipt)
            self.assertFalse(vt_res["enl1"]["gates"]["ui_oracle_ok"])
            self.assertEqual(vt_res["enl1"]["bucket"], "negative_dpo_quarantine")

            # 5. BrowserStack/env secrets in trace_text fail pii_scrubbed -> rejected_discard
            for secret_txt in (
                "BS_KEY=supersecretkey123",
                "BROWSERSTACK_ACCESS_KEY=my_secret_access_key_99",
                "PERCY_TOKEN=ptok_abcdef123456",
                "access_key=tok_secret_value_12345",
                "https://bsuser:bspass123@api.browserstack.com/app-automate/build",
            ):
                sec_receipt = d / "sec_receipt.json"
                sec_receipt.write_text(
                    json.dumps(
                        {
                            "device_key": "iPhone 16e-18",
                            "platform": "ios",
                            "session_status": "passed",
                            "ambient_egress_bytes": 0,
                            "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
                            "trace_text": secret_txt,
                        }
                    ),
                    encoding="utf-8",
                )
                sr = gym_bs.score_receipt(sec_receipt)
                self.assertFalse(sr["enl1"]["gates"]["pii_scrubbed"], msg=f"Failed to detect {secret_txt}")
                self.assertEqual(sr["enl1"]["bucket"], "rejected_discard")

            # Already-redacted marker does not false-positive on PII check
            clean_redacted = d / "redacted_ok.json"
            clean_redacted.write_text(
                json.dumps(
                    {
                        "device_key": "iPhone 16e-18",
                        "platform": "ios",
                        "session_status": "passed",
                        "ambient_egress_bytes": 0,
                        "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
                        "trace_text": "BS_KEY=[REDACTED] Authorization: Bearer [REDACTED_AUTH] http://127.0.0.1:8080/health",
                    }
                ),
                encoding="utf-8",
            )
            cr = gym_bs.score_receipt(clean_redacted)
            self.assertTrue(cr["enl1"]["gates"]["pii_scrubbed"])
            self.assertEqual(cr["enl1"]["bucket"], "positive_sft_pool")

            # Redacted external URL still fails airlock_ok (external host), not pii_scrubbed
            redacted_ext = d / "redacted_ext.json"
            redacted_ext.write_text(
                json.dumps(
                    {
                        "device_key": "iPhone 16e-18",
                        "platform": "ios",
                        "session_status": "passed",
                        "ambient_egress_bytes": 0,
                        "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
                        "trace_text": "https://[REDACTED]@api.browserstack.com",
                    }
                ),
                encoding="utf-8",
            )
            re_res = gym_bs.score_receipt(redacted_ext)
            self.assertTrue(re_res["enl1"]["gates"]["pii_scrubbed"])
            self.assertFalse(re_res["enl1"]["gates"]["airlock_ok"])

    def test_score_receipt_neutral_ux_absent_and_measured_ux_through_active_scorer(self) -> None:
        self.assertTrue(
            gym_bs.DEFAULT_UX_SCORER_PATH.is_file(),
            "Expected active M3 scripts/ux_theory_scorer.py for regression coverage",
        )
        with tempfile.TemporaryDirectory() as tmp:
            d = pathlib.Path(tmp)
            # 1. Absent ux_turns -> honest neutral summary, positive_sft_pool even with active ux_theory_scorer.py
            absent_rp = d / "absent_ux.json"
            absent_rp.write_text(
                json.dumps(
                    {
                        "device_key": "iPhone 16e-18",
                        "platform": "ios",
                        "session_status": "passed",
                        "ambient_egress_bytes": 0,
                        "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
                    }
                ),
                encoding="utf-8",
            )
            ab_res = gym_bs.score_receipt(absent_rp)
            ux_ab = ab_res["ux_theory"]
            self.assertFalse(ux_ab["ux_turns_present"])
            self.assertEqual(ux_ab["ux_source"], "not_present_default_neutral")
            self.assertEqual(ux_ab["scorer_source"], "not_present_default_neutral")
            self.assertEqual(ux_ab["violations"], [])
            self.assertEqual(ux_ab["r5_ux_theory_mp"], 212)
            self.assertEqual(set(ux_ab["per_pillar"].keys()), set(gym_bs.UX_THEORY_PILLARS))
            for val in ux_ab["per_pillar"].values():
                self.assertAlmostEqual(val, 0.85)
            self.assertTrue(ab_res["enl1"]["gates"]["gym_replay_ok"])
            self.assertEqual(ab_res["enl1"]["bucket"], "positive_sft_pool")

            # 2. Real ux_turns PASSING through active ux_theory_scorer.py
            pass_rp = d / "pass_ux.json"
            pass_rp.write_text(
                json.dumps(
                    {
                        "device_key": "iPhone 16e-18",
                        "platform": "ios",
                        "session_status": "passed",
                        "ambient_egress_bytes": 0,
                        "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
                        "ux_turns": [
                            {"role": "user", "text": "check status on nyc vault tmrw"},
                            {
                                "role": "assistant",
                                "text": "Summary: New York vault checked locally for tomorrow (0 B egress). Undo anytime.",
                                "quick_reply_chips": ["Details", "Undo"],
                                "undo_available": True,
                            },
                        ],
                    }
                ),
                encoding="utf-8",
            )
            ps_res = gym_bs.score_receipt(pass_rp)
            self.assertTrue(ps_res["ux_theory"]["ux_turns_present"])
            self.assertEqual(ps_res["ux_theory"]["ux_source"], "measured_turns")
            self.assertEqual(ps_res["ux_theory"]["scorer_source"], "ux_theory_scorer")
            self.assertEqual(ps_res["ux_theory"]["violations"], [])
            self.assertEqual(ps_res["enl1"]["bucket"], "positive_sft_pool")

            # 3. Real ux_turns FAILING through active ux_theory_scorer.py (even with clean UI & 0 B egress)
            fail_rp = d / "fail_ux.json"
            fail_rp.write_text(
                json.dumps(
                    {
                        "device_key": "iPhone 16e-18",
                        "platform": "ios",
                        "session_status": "passed",
                        "ambient_egress_bytes": 0,
                        "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
                        "ux_turns": [
                            {"role": "user", "text": "nyc"},
                            {"role": "assistant", "text": "Invalid input. Type 1 for billing."},
                        ],
                    }
                ),
                encoding="utf-8",
            )
            fl_res = gym_bs.score_receipt(fail_rp)
            self.assertTrue(fl_res["ux_theory"]["ux_turns_present"])
            self.assertEqual(fl_res["ux_theory"]["ux_source"], "measured_turns")
            self.assertEqual(fl_res["ux_theory"]["scorer_source"], "ux_theory_scorer")
            self.assertGreater(len(fl_res["ux_theory"]["violations"]), 0)
            self.assertTrue(fl_res["ui_oracle"]["ui_oracle_ok"])
            self.assertTrue(fl_res["zero_egress"]["passed"])
            self.assertFalse(fl_res["enl1"]["gates"]["gym_replay_ok"])
            self.assertEqual(fl_res["enl1"]["bucket"], "negative_dpo_quarantine")

    def test_score_receipt_duplicate_suite_wave9_and_multiline_realworld_not_dropped(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            d = pathlib.Path(tmp)
            sess_path = d / "session_detail.json"
            sess_path.write_text(
                json.dumps(
                    _make_synthetic_session(
                        device="iPhone 16e", platform="ios", os_version="18.3", duration=110
                    )
                ),
                encoding="utf-8",
            )

            # 1. Duplicate-suite Wave9: receipt #1 passes, receipt #2 fails UI (clipped_elements_count=4)
            dup_ui_log = d / "dup_ui.log"
            dup_ui_log.write_text(
                "TrafficStats UID TX delta=0 B\n"
                'SELFWARE_WAVE9_RECEIPT:{"suite":"wave9","ambient_egress_bytes":0,"clipped_elements_count":0,"touch_target_violations_count":0}\n'
                'SELFWARE_WAVE9_RECEIPT:{"suite":"wave9","ambient_egress_bytes":0,"clipped_elements_count":4,"touch_target_violations_count":0}\n',
                encoding="utf-8",
            )
            ui_res = gym_bs.score_receipt(session_json=sess_path, log_file=dup_ui_log)
            self.assertFalse(ui_res["ui_oracle"]["ui_oracle_ok"])
            self.assertFalse(ui_res["enl1"]["gates"]["ui_oracle_ok"])
            self.assertFalse(ui_res["enl1"]["gates"]["lean_ok"])
            self.assertEqual(ui_res["enl1"]["bucket"], "negative_dpo_quarantine")

            # 2. Duplicate-suite Wave9: receipt #1 passes (0 B), receipt #2 fails egress (ambient_egress_bytes=256)
            dup_eg_log = d / "dup_egress.log"
            dup_eg_log.write_text(
                'SELFWARE_WAVE9_RECEIPT:{"suite":"wave9","ambient_egress_bytes":0,"clipped_elements_count":0,"touch_target_violations_count":0}\n'
                'SELFWARE_WAVE9_RECEIPT:{"suite":"wave9","ambient_egress_bytes":256,"clipped_elements_count":0,"touch_target_violations_count":0}\n',
                encoding="utf-8",
            )
            eg_res = gym_bs.score_receipt(session_json=sess_path, log_file=dup_eg_log)
            self.assertFalse(eg_res["zero_egress"]["passed"])
            self.assertEqual(eg_res["zero_egress"]["max_egress_bytes"], 256)
            self.assertFalse(eg_res["enl1"]["gates"]["airlock_ok"])
            self.assertEqual(eg_res["enl1"]["bucket"], "negative_dpo_quarantine")

            # 3. Multi-line REALWORLD_QA_RECEIPT OCR quarantine breach (missed by single-line regex)
            ml_rw_log = d / "multiline_rw.log"
            ml_rw_log.write_text(
                "REALWORLD_QA_RECEIPT:{\n"
                '  "profile": "camera_media_injection",\n'
                '  "fixture_id": "adversarial_ocr_qr",\n'
                '  "quarantine_tag": "NONE",\n'
                '  "tools_disabled": false,\n'
                '  "cloud_egress_bytes": 0\n'
                "}\n",
                encoding="utf-8",
            )
            rw_res = gym_bs.score_receipt(session_json=sess_path, log_file=ml_rw_log)
            self.assertFalse(rw_res["ui_oracle"]["ui_oracle_ok"])
            self.assertFalse(rw_res["enl1"]["gates"]["lean_ok"])
            self.assertEqual(rw_res["enl1"]["bucket"], "negative_dpo_quarantine")


class TestCLIAndMockedLiveHygiene(unittest.TestCase):
    def _run_cli(self, argv: list[str]) -> tuple[int, str]:
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = gym_bs.main(argv)
        return rc, buf.getvalue()

    def test_cli_self_test_plan_and_score_receipt(self) -> None:
        rc, out = self._run_cli(["--self-test"])
        self.assertEqual(rc, 0)
        self.assertTrue(json.loads(out)["self_test_passed"])

        rc2, out2 = self._run_cli(
            ["--plan-adaptive-wave", "--wave-size", "4", "--batch-size", "99", "--json"]
        )
        self.assertEqual(rc2, 0)
        plan = json.loads(out2)
        self.assertEqual(plan["effective_batch_size"], 2)

        with tempfile.TemporaryDirectory() as tmp:
            rp = pathlib.Path(tmp) / "receipt.json"
            rp.write_text(
                json.dumps(
                    {
                        "device_key": "iPhone 16e-18",
                        "platform": "ios",
                        "session_status": "passed",
                        "ambient_egress_bytes": 0,
                        "assertions": {"clipped_elements_count": 0, "touch_target_violations_count": 0},
                    }
                ),
                encoding="utf-8",
            )
            rc3, out3 = self._run_cli(["--score-receipt", str(rp), "--json"])
            self.assertEqual(rc3, 0)
            self.assertEqual(json.loads(out3)["enl1"]["bucket"], "positive_sft_pool")

            # --analyze-turnaround missing root fallback + --execute-live --dry-run
            rc4, out4 = self._run_cli(
                [
                    "--analyze-turnaround",
                    "--artifact-root",
                    "/nonexistent_root_for_cli",
                    "--out",
                    str(gym_bs.DEFAULT_TURNAROUND_MODEL_PATH),
                    "--json",
                ]
            )
            self.assertEqual(rc4, 0)
            self.assertEqual(json.loads(out4)["concurrency_cap"], 2)

            rc5, out5 = self._run_cli(
                ["--execute-live", "--dry-run", "--platform", "ios", "--wave-size", "4", "--batch-size", "99"]
            )
            self.assertEqual(rc5, 0)
            dry_res = json.loads(out5)
            self.assertEqual(dry_res["mode"], "dry_run")
            self.assertEqual(dry_res["effective_batch_size"], 2)

    def test_execute_live_mocked_zero_secret_leak(self) -> None:
        fake_user = "SECRET_TEST_USER_999"
        fake_key = "SECRET_TEST_KEY_888"
        fake_b64 = base64.b64encode(f"{fake_user}:{fake_key}".encode("utf-8")).decode("ascii")

        with tempfile.TemporaryDirectory() as tmp:
            tdir = pathlib.Path(tmp)
            app_f = tdir / "app.ipa"
            test_f = tdir / "tests.zip"
            out_dir = tdir / "out"
            app_f.write_bytes(b"dummy-ipa")
            test_f.write_bytes(b"dummy-zip")

            # 1. Missing credentials fail-closed
            with mock.patch.dict(os.environ, {}, clear=True):
                with self.assertRaises(RuntimeError):
                    gym_bs.execute_adaptive_wave_live(
                        wave_plan={"batches": [{"batch_index": 1, "platform": "ios", "sessions": []}]},
                        platform="ios",
                        app_artifact=app_f,
                        test_artifact=test_f,
                        output_dir=out_dir,
                        mcp_config_paths=(),
                        allow_mcp_fallback=False,
                        batch_size=99,
                        dry_run=False,
                    )

            # 2. Mocked _curl_call with fake credentials; verify sanitization & batch_size <= 2
            def fake_curl(method, url, user, key, **kwargs):
                if url.endswith("/app"):
                    return 200, json.dumps({"app_url": "bs://app123"})
                if url.endswith("/test-suite"):
                    return 200, json.dumps({"test_suite_url": "bs://suite123"})
                # Echo secrets in response body to prove sanitize_text strips them
                return 200, json.dumps(
                    {
                        "build_id": "b_mock_1",
                        "echo": f"https://{fake_user}:{fake_key}@api.browserstack.com?auth={fake_b64}",
                    }
                )

            plan = gym_bs.plan_adaptive_wave(summaries_dir=None, wave_size=4, batch_size=99)
            with mock.patch.dict(
                os.environ,
                {"BROWSERSTACK_USERNAME": fake_user, "BROWSERSTACK_ACCESS_KEY": fake_key},
                clear=True,
            ), mock.patch.object(gym_bs.bsw9, "_curl_call", side_effect=fake_curl):
                res = gym_bs.execute_adaptive_wave_live(
                    wave_plan=plan,
                    platform="ios",
                    app_artifact=app_f,
                    test_artifact=test_f,
                    output_dir=out_dir,
                    batch_size=99,
                    dry_run=False,
                )

            self.assertEqual(res["effective_batch_size"], 2)
            serialized = json.dumps(res)
            summary_disk = (out_dir / "adaptive_wave_ios_summary.json").read_text(encoding="utf-8")
            for blob in (serialized, summary_disk):
                self.assertNotIn(fake_user, blob)
                self.assertNotIn(fake_key, blob)
                self.assertNotIn(fake_b64, blob)

    def test_sanitize_url_encoded_variants_and_live_batch_preserves_device2_and_strips_previews(self) -> None:
        adv_user = "user+1@corp.com"
        adv_key = "ADV_KEY+SECRET/123="
        q_default = urllib.parse.quote(adv_key)  # safe='/'
        q_strict = urllib.parse.quote(adv_key, safe="")
        q_plus = urllib.parse.quote_plus(adv_key)
        u_default = urllib.parse.quote(adv_user)
        u_strict = urllib.parse.quote(adv_user, safe="")
        u_plus = urllib.parse.quote_plus(adv_user)

        raw_msg = (
            f"HTTP 500 user_def={u_default} user_strict={u_strict} user_plus={u_plus} "
            f"key_def={q_default} key_strict={q_strict} key_plus={q_plus} "
            f"raw={adv_user}:{adv_key}"
        )
        scrubbed = gym_bs.sanitize_text(raw_msg, user=adv_user, key=adv_key)
        for leak in (adv_user, u_default, u_strict, u_plus, adv_key, q_default, q_strict, q_plus):
            self.assertNotIn(leak, scrubbed, msg=f"Leak survived sanitize_text: {leak}")

        # Verify execute_adaptive_wave_live:
        # 1) scrubs quote(safe='/') in raised RuntimeError
        # 2) strips synthetic preview keys
        # 3) never drops Device 2's capabilities or targets
        # 4) skips non-catalog spec placeholders
        with tempfile.TemporaryDirectory() as tmp:
            tdir = pathlib.Path(tmp)
            app_f = tdir / "app.ipa"
            test_f = tdir / "tests.zip"
            out_dir = tdir / "out"
            app_f.write_bytes(b"ipa")
            test_f.write_bytes(b"zip")

            def failing_curl(method, url, user, key, **kwargs):
                if url.endswith("/app"):
                    return 200, json.dumps({"app_url": "bs://app"})
                if url.endswith("/test-suite"):
                    return 200, json.dumps({"test_suite_url": "bs://suite"})
                raise RuntimeError(f"Error calling {urllib.parse.quote(user)}:{urllib.parse.quote(key)}")

            custom_plan = {
                "batches": [
                    {
                        "batch_index": 1,
                        "platform": "ios",
                        "sessions": [
                            {
                                "device_key": "iPad Air 13 2025-18",
                                "platform": "ios",
                                "capability_profile": "camera_media_injection",
                                "executable_on_browserstack": True,
                                "capability_payload_preview": gym_bs._capability_payload_preview(
                                    platform="ios",
                                    device_key="iPad Air 13 2025-18",
                                    capability_profile="camera_media_injection",
                                    test_targets=("SelfwareTests/CameraTests",),
                                ),
                            },
                            {
                                "device_key": "iPhone 16e-18",
                                "platform": "ios",
                                "capability_profile": "biometric_vault_gate",
                                "executable_on_browserstack": True,
                                "capability_payload_preview": gym_bs._capability_payload_preview(
                                    platform="ios",
                                    device_key="iPhone 16e-18",
                                    capability_profile="biometric_vault_gate",
                                    test_targets=("SelfwareTests/BiometricTests",),
                                ),
                            },
                        ],
                    },
                    {
                        "batch_index": 2,
                        "platform": "ios",
                        "sessions": [
                            {
                                "device_key": "iPad 9th Gen (A13 Floor Spec)",
                                "platform": "ios",
                                "capability_profile": "airplane_mode_sovereign_proof",
                                "executable_on_browserstack": False,
                                "capability_payload_preview": gym_bs._capability_payload_preview(
                                    platform="ios",
                                    device_key="iPad 9th Gen (A13 Floor Spec)",
                                    capability_profile="airplane_mode_sovereign_proof",
                                    test_targets=("SelfwareTests/SpecOnlyTests",),
                                ),
                            }
                        ],
                    },
                ]
            }

            with mock.patch.dict(
                os.environ,
                {"BROWSERSTACK_USERNAME": adv_user, "BROWSERSTACK_ACCESS_KEY": adv_key},
                clear=True,
            ), mock.patch.object(gym_bs.bsw9, "_curl_call", side_effect=failing_curl):
                with self.assertRaises(RuntimeError) as ctx:
                    gym_bs.execute_adaptive_wave_live(
                        wave_plan=custom_plan,
                        platform="ios",
                        app_artifact=app_f,
                        test_artifact=test_f,
                        output_dir=out_dir,
                        dry_run=False,
                    )
                err_s = str(ctx.exception)
                for leak in (adv_user, u_default, adv_key, q_default):
                    self.assertNotIn(leak, err_s)

            posted_payloads: list[dict] = []

            def recording_curl(method, url, user, key, **kwargs):
                if url.endswith("/app"):
                    return 200, json.dumps({"app_url": "bs://app"})
                if url.endswith("/test-suite"):
                    return 200, json.dumps({"test_suite_url": "bs://suite"})
                posted_payloads.append(dict(kwargs.get("json_body") or {}))
                return 200, json.dumps({"build_id": f"b_{len(posted_payloads)}"})

            with mock.patch.dict(
                os.environ,
                {"BROWSERSTACK_USERNAME": adv_user, "BROWSERSTACK_ACCESS_KEY": adv_key},
                clear=True,
            ), mock.patch.object(gym_bs.bsw9, "_curl_call", side_effect=recording_curl):
                res = gym_bs.execute_adaptive_wave_live(
                    wave_plan=custom_plan,
                    platform="ios",
                    app_artifact=app_f,
                    test_artifact=test_f,
                    output_dir=out_dir,
                    dry_run=False,
                )

            # Batch 1 had distinct capabilities/targets -> 2 separate /build payloads preserving both devices
            # Batch 2 was a non-catalog spec placeholder -> skipped cleanly
            self.assertEqual(len(posted_payloads), 2)
            self.assertEqual(posted_payloads[0]["devices"], ["iPad Air 13 2025-18"])
            self.assertTrue(posted_payloads[0].get("enableCameraImageInjection"))
            self.assertEqual(posted_payloads[0]["only-testing"], ["SelfwareTests/CameraTests"])

            self.assertEqual(posted_payloads[1]["devices"], ["iPhone 16e-18"])
            self.assertTrue(posted_payloads[1].get("enableBiometric"))
            self.assertEqual(posted_payloads[1]["only-testing"], ["SelfwareTests/BiometricTests"])

            for pld in posted_payloads:
                for forbidden_key in (
                    "instrumentation_filter_preview",
                    "xcuitest_filter_preview",
                    "biometric_test_matrix",
                ):
                    self.assertNotIn(forbidden_key, pld)

            self.assertEqual(len(res["skipped_non_catalog_devices"]), 1)
            self.assertEqual(res["skipped_non_catalog_devices"][0]["device_key"], "iPad 9th Gen (A13 Floor Spec)")

            # Also verify uniform 2-device batch submits 1 /build, while same-profile differing targets submit 2 /builds
            uniform_and_split_plan = {
                "batches": [
                    {
                        "batch_index": 1,
                        "platform": "ios",
                        "sessions": [
                            {
                                "device_key": "iPhone 15-17",
                                "platform": "ios",
                                "capability_profile": "airplane_mode_sovereign_proof",
                                "executable_on_browserstack": True,
                                "capability_payload_preview": gym_bs._capability_payload_preview(
                                    platform="ios",
                                    device_key="iPhone 15-17",
                                    capability_profile="airplane_mode_sovereign_proof",
                                    test_targets=("SelfwareTests/SharedSuite",),
                                ),
                            },
                            {
                                "device_key": "iPhone 16e-18",
                                "platform": "ios",
                                "capability_profile": "airplane_mode_sovereign_proof",
                                "executable_on_browserstack": True,
                                "capability_payload_preview": gym_bs._capability_payload_preview(
                                    platform="ios",
                                    device_key="iPhone 16e-18",
                                    capability_profile="airplane_mode_sovereign_proof",
                                    test_targets=("SelfwareTests/SharedSuite",),
                                ),
                            },
                        ],
                    },
                    {
                        "batch_index": 2,
                        "platform": "ios",
                        "sessions": [
                            {
                                "device_key": "iPhone 16 Pro Max-18",
                                "platform": "ios",
                                "capability_profile": "airplane_mode_sovereign_proof",
                                "executable_on_browserstack": True,
                                "capability_payload_preview": gym_bs._capability_payload_preview(
                                    platform="ios",
                                    device_key="iPhone 16 Pro Max-18",
                                    capability_profile="airplane_mode_sovereign_proof",
                                    test_targets=("SelfwareTests/TargetA",),
                                ),
                            },
                            {
                                "device_key": "iPad Air 13 2025-18",
                                "platform": "ios",
                                "capability_profile": "airplane_mode_sovereign_proof",
                                "executable_on_browserstack": True,
                                "capability_payload_preview": gym_bs._capability_payload_preview(
                                    platform="ios",
                                    device_key="iPad Air 13 2025-18",
                                    capability_profile="airplane_mode_sovereign_proof",
                                    test_targets=("SelfwareTests/TargetB",),
                                ),
                            },
                        ],
                    },
                ]
            }
            posted_payloads.clear()
            with mock.patch.dict(
                os.environ,
                {"BROWSERSTACK_USERNAME": adv_user, "BROWSERSTACK_ACCESS_KEY": adv_key},
                clear=True,
            ), mock.patch.object(gym_bs.bsw9, "_curl_call", side_effect=recording_curl):
                gym_bs.execute_adaptive_wave_live(
                    wave_plan=uniform_and_split_plan,
                    platform="ios",
                    app_artifact=app_f,
                    test_artifact=test_f,
                    output_dir=out_dir,
                    dry_run=False,
                )
            self.assertEqual(len(posted_payloads), 3)
            self.assertEqual(posted_payloads[0]["devices"], ["iPhone 15-17", "iPhone 16e-18"])
            self.assertEqual(posted_payloads[0]["only-testing"], ["SelfwareTests/SharedSuite"])
            self.assertEqual(posted_payloads[1]["devices"], ["iPhone 16 Pro Max-18"])
            self.assertEqual(posted_payloads[1]["only-testing"], ["SelfwareTests/TargetA"])
            self.assertEqual(posted_payloads[2]["devices"], ["iPad Air 13 2025-18"])
            self.assertEqual(posted_payloads[2]["only-testing"], ["SelfwareTests/TargetB"])

    def test_sanitize_text_json_safety_malformed_body_and_batch_size_one_chunking(self) -> None:
        # 1. JSON validity, colon/JSON key-value redaction, escaped quotes, and idempotency
        raw_json = json.dumps({"msg": "BS_KEY=raw_secret"})
        sanitized_json = gym_bs.sanitize_text(raw_json)
        self.assertEqual(json.loads(sanitized_json), {"msg": "BS_KEY=[REDACTED]"})

        quoted_json = json.dumps({"msg": 'BS_KEY="quoted_secret"'})
        sanitized_quoted = gym_bs.sanitize_text(quoted_json)
        self.assertEqual(json.loads(sanitized_quoted), {"msg": 'BS_KEY="[REDACTED]"'})

        self.assertEqual(gym_bs.sanitize_text("BS_KEY: secret123"), "BS_KEY: [REDACTED]")
        kv_json = json.dumps({"BS_KEY": "secret123", "other": "ok"})
        self.assertEqual(json.loads(gym_bs.sanitize_text(kv_json)), {"BS_KEY": "[REDACTED]", "other": "ok"})

        self.assertEqual(gym_bs.sanitize_text("BS_KEY=[REDACTED]"), "BS_KEY=[REDACTED]")
        self.assertEqual(
            json.loads(gym_bs.sanitize_text(json.dumps({"BS_KEY": "[REDACTED]"}))),
            {"BS_KEY": "[REDACTED]"},
        )
        # _scrub_and_check_pii must not false-positive on already-redacted JSON
        _, pii_hits = gym_bs._scrub_and_check_pii(json.dumps({"BS_KEY": "[REDACTED]"}))
        self.assertEqual(pii_hits, [])

        # 2. execute_adaptive_wave_live: batch_size=1 dispatches both sessions + spec scan + malformed JSON & leaked BS_KEY
        with tempfile.TemporaryDirectory() as tmp:
            tdir = pathlib.Path(tmp)
            app_f = tdir / "app.ipa"
            test_f = tdir / "tests.zip"
            out_dir = tdir / "out"
            app_f.write_bytes(b"ipa")
            test_f.write_bytes(b"zip")

            plan = {
                "batches": [
                    {
                        "batch_index": 1,
                        "platform": "ios",
                        "sessions": [
                            {
                                "device_key": "iPhone 15-17",
                                "platform": "ios",
                                "capability_profile": "airplane_mode_sovereign_proof",
                                "executable_on_browserstack": True,
                            },
                            {
                                "device_key": "iPhone 16e-18",
                                "platform": "ios",
                                "capability_profile": "airplane_mode_sovereign_proof",
                                "executable_on_browserstack": True,
                            },
                            {
                                "device_key": "iPad 9th Gen (A13 Floor Spec)",
                                "platform": "ios",
                                "capability_profile": "airplane_mode_sovereign_proof",
                                "executable_on_browserstack": False,
                            },
                        ],
                    }
                ]
            }

            posted_payloads: list[dict] = []
            bodies = [
                json.dumps({"build_id": "b_ok_1", "msg": "BS_KEY=leaked_inline_secret"}),
                "{bad json truncated",
            ]

            def chunk_curl(method, url, user, key, **kwargs):
                if url.endswith("/app"):
                    return 200, json.dumps({"app_url": "bs://app"})
                if url.endswith("/test-suite"):
                    return 200, json.dumps({"test_suite_url": "bs://suite"})
                idx = len(posted_payloads)
                posted_payloads.append(dict(kwargs.get("json_body") or {}))
                return 200, bodies[idx]

            with mock.patch.dict(
                os.environ,
                {"BROWSERSTACK_USERNAME": "u_test", "BROWSERSTACK_ACCESS_KEY": "k_test"},
                clear=True,
            ), mock.patch.object(gym_bs.bsw9, "_curl_call", side_effect=chunk_curl):
                res = gym_bs.execute_adaptive_wave_live(
                    wave_plan=plan,
                    platform="ios",
                    app_artifact=app_f,
                    test_artifact=test_f,
                    output_dir=out_dir,
                    batch_size=1,
                    dry_run=False,
                )

            self.assertEqual(res["effective_batch_size"], 1)
            self.assertEqual(len(posted_payloads), 2)
            self.assertEqual(posted_payloads[0]["devices"], ["iPhone 15-17"])
            self.assertEqual(posted_payloads[1]["devices"], ["iPhone 16e-18"])
            self.assertEqual(res["launched_batches"][0]["build_id"], "b_ok_1")
            self.assertNotIn("leaked_inline_secret", res["launched_batches"][0]["response_excerpt"])
            self.assertEqual(
                json.loads(res["launched_batches"][0]["response_excerpt"]),
                {"build_id": "b_ok_1", "msg": "BS_KEY=[REDACTED]"},
            )
            self.assertIsNone(res["launched_batches"][1]["build_id"])
            self.assertEqual(len(res["skipped_non_catalog_devices"]), 1)
            self.assertEqual(
                res["skipped_non_catalog_devices"][0]["device_key"],
                "iPad 9th Gen (A13 Floor Spec)",
            )

            # [spec_placeholder, real_1, real_2] with batch_size=2 skips spec and pairs [real_1, real_2]
            spec_first_plan = {
                "batches": [
                    {
                        "batch_index": 1,
                        "platform": "ios",
                        "sessions": [
                            {
                                "device_key": "iPad 9th Gen (A13 Floor Spec)",
                                "platform": "ios",
                                "capability_profile": "airplane_mode_sovereign_proof",
                                "executable_on_browserstack": False,
                            },
                            {
                                "device_key": "iPhone 15-17",
                                "platform": "ios",
                                "capability_profile": "airplane_mode_sovereign_proof",
                                "executable_on_browserstack": True,
                            },
                            {
                                "device_key": "iPhone 16e-18",
                                "platform": "ios",
                                "capability_profile": "airplane_mode_sovereign_proof",
                                "executable_on_browserstack": True,
                            },
                        ],
                    }
                ]
            }
            posted_payloads.clear()
            with mock.patch.dict(
                os.environ,
                {"BROWSERSTACK_USERNAME": "u_test", "BROWSERSTACK_ACCESS_KEY": "k_test"},
                clear=True,
            ), mock.patch.object(gym_bs.bsw9, "_curl_call", side_effect=chunk_curl):
                res2 = gym_bs.execute_adaptive_wave_live(
                    wave_plan=spec_first_plan,
                    platform="ios",
                    app_artifact=app_f,
                    test_artifact=test_f,
                    output_dir=out_dir,
                    batch_size=2,
                    dry_run=False,
                )
            self.assertEqual(len(posted_payloads), 1)
            self.assertEqual(posted_payloads[0]["devices"], ["iPhone 15-17", "iPhone 16e-18"])
            self.assertEqual(len(res2["skipped_non_catalog_devices"]), 1)


if __name__ == "__main__":
    unittest.main()
