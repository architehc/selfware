#!/usr/bin/env python3
"""
Hermetic bare-venv unit tests for `scripts/summary_driven_frontier_search.py`.

100% Python 3.9+ standard-library-only — ZERO third-party dependencies
(verified inside `python3 -m venv --without-pip`).
"""
from __future__ import annotations

import contextlib
import io
import json
from pathlib import Path
import struct
import sys
import tempfile
import unittest
import zlib

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import functiongemma_capability_extensions as fg6  # noqa: E402
import summary_driven_frontier_search as sdfs  # noqa: E402


class TestSummaryDrivenFrontierSearch(unittest.TestCase):
    def test_01_stdlib_only_and_canonical_dimensions(self) -> None:
        self.assertEqual(len(sdfs.CANONICAL_12_DEVICE_GROUPS), 12)
        self.assertEqual(len(sdfs.CANONICAL_14_INTERFACES), 14)
        self.assertEqual(len(sdfs.CANONICAL_10_DOMAINS), 10)
        self.assertEqual(
            tuple(g.group_id for g in sdfs.CANONICAL_12_DEVICE_GROUPS),
            fg6.CANONICAL_FG_12_DEVICE_GROUPS,
        )
        self.assertEqual(len(sdfs.SUMMARY_SOURCE_SPECS), 9)

    def test_02_hermetic_offline_snapshot_ingestion_when_brain_missing(self) -> None:
        missing_root = Path("/nonexistent/hermetic_ci_without_brain_dir")
        ing = sdfs.ingest_existing_summaries(brain_root=missing_root, force_snapshots=False)
        self.assertEqual(ing["sources_total"], 9)
        self.assertEqual(ing["live_files_loaded"], 0)
        self.assertEqual(ing["snapshot_files_used"], 9)
        self.assertEqual(ing["ingestion_mode"], "embedded_snapshot_fixtures")
        for src_id, _, _ in sdfs.SUMMARY_SOURCE_SPECS:
            rec = ing["sources"][src_id]
            self.assertEqual(rec["ingestion_origin"], "embedded_snapshot_fixture")
            self.assertIn(rec["trust_state"], sdfs.VALID_SOURCE_TRUST_STATES)
            self.assertIn(rec["evidence_basis"], sdfs.VALID_EVIDENCE_BASIS)
            self.assertEqual(len(rec["sha256"]), 64)

    def test_03_temp_brain_receipts_ingestion_and_rule3_trust_states(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            for src_id, rel_path, _ in sdfs.SUMMARY_SOURCE_SPECS:
                fp = root / rel_path
                fp.parent.mkdir(parents=True, exist_ok=True)
                fp.write_text(json.dumps(sdfs.EMBEDDED_SUMMARY_SNAPSHOTS[src_id]), encoding="utf-8")

            ing = sdfs.ingest_existing_summaries(brain_root=root, force_snapshots=False)
            self.assertEqual(ing["live_files_loaded"], 9)
            self.assertEqual(ing["snapshot_files_used"], 0)
            self.assertEqual(ing["ingestion_mode"], "live_brain_files")
            self.assertEqual(ing["sources"]["browserstack_wave10_polish_verify"]["trust_state"], "live_real_device_measured")
            self.assertEqual(ing["sources"]["phone_max_potential"]["trust_state"], "live_real_device_measured")
            self.assertEqual(ing["sources"]["mechanistic_latent_compute"]["trust_state"], "live_real_device_measured")
            self.assertEqual(ing["sources"]["browserstack_invisible_forces_and_coach"]["trust_state"], "live_real_device_partial")
            self.assertEqual(ing["sources"]["website_benchmark_matrix"]["trust_state"], "live_real_device_partial")
            self.assertEqual(ing["sources"]["fg_device_gym_rollouts"]["trust_state"], "simulated_calibrated")
            self.assertEqual(ing["sources"]["pq_singularity_proof"]["trust_state"], "simulated_calibrated")
            self.assertEqual(ing["sources"]["model_safety_passports"]["trust_state"], "simulated_calibrated")

    def test_04_rule3_honest_partial_and_fail_downgrade_on_mutated_summary(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            for src_id, rel_path, _ in sdfs.SUMMARY_SOURCE_SPECS:
                fp = root / rel_path
                fp.parent.mkdir(parents=True, exist_ok=True)
                payload = json.loads(json.dumps(sdfs.EMBEDDED_SUMMARY_SNAPSHOTS[src_id]))
                if src_id == "browserstack_wave10_polish_verify":
                    payload["devices_passing"] = 0
                    for d in payload["devices"]:
                        d["session_status"] = "launch_failed"
                        d["zero_egress_verified"] = False
                fp.write_text(json.dumps(payload), encoding="utf-8")

            ing = sdfs.ingest_existing_summaries(brain_root=root, force_snapshots=False)
            w10 = ing["sources"]["browserstack_wave10_polish_verify"]
            self.assertEqual(w10["trust_state"], "simulated_calibrated")
            self.assertEqual(w10["evidence_basis"], "simulated_calibrated")
            self.assertEqual(w10["passing_device_groups"], [])
            self.assertTrue(w10["badge_text"].startswith("FAIL 0/"))

    def test_05_empirical_blindspots_surfaced_from_summaries(self) -> None:
        ing = sdfs.ingest_existing_summaries(force_snapshots=True)
        bs_ids = {b["blindspot_id"] for b in ing["empirical_blindspots"]}
        self.assertIn("bs_android_invisible_forces_http422_and_low_ram_zero_sessions", bs_ids)
        self.assertIn("bs_ios_flagship_invisible_forces_env_sheet_timeout", bs_ids)
        self.assertIn("device_gym_low_pass_tracks_dg5_dg10_dg12", bs_ids)
        self.assertIn("rsi_v5_2_strict_gate_reject_and_android17_espresso_break", bs_ids)
        self.assertIn("sandboxed_draft_models_require_warden_airlock", bs_ids)

    def test_06_hardware_capability_honesty_across_12_device_groups(self) -> None:
        ing = sdfs.ingest_existing_summaries(force_snapshots=True)
        cov = sdfs.build_coverage_and_blindspot_matrix(ing)
        by_key = {
            (c["device_group"], c["interface_id"], c["domain_id"]): c
            for c in cov["cells_3d"]
        }
        dom = "dom05_forgiving_habit_reminder_coaching"
        for no_nfc_dg in (
            "dg1_ios_floor_tablet", "dg4_ios_pro_tablet_m5", "dg5_android_floor_tablet",
            "dg10_android_mediatek_dimensity", "dg11_web_webgpu_128m", "dg12_web_wasm_simd_cpu",
        ):
            self.assertEqual(
                by_key[(no_nfc_dg, "if10_nfc_uwb_readonly", dom)]["hardware_support"],
                "honest_fallback_only",
            )
        self.assertEqual(
            by_key[("dg2_ios_mid_iphone", "if10_nfc_uwb_readonly", dom)]["hardware_support"],
            "native",
        )
        for no_usb_dg in ("dg1_ios_floor_tablet", "dg2_ios_mid_iphone", "dg3_ios_flagship_sme2", "dg4_ios_pro_tablet_m5", "dg11_web_webgpu_128m", "dg12_web_wasm_simd_cpu"):
            self.assertEqual(
                by_key[(no_usb_dg, "if08_usb_otg_rtl_sdr_rx", "dom10_hardware_experiment_lab")]["hardware_support"],
                "honest_fallback_only",
            )
        for no_baro_dg in ("dg5_android_floor_tablet", "dg11_web_webgpu_128m", "dg12_web_wasm_simd_cpu"):
            self.assertEqual(
                by_key[(no_baro_dg, "if05_barometer_dp_dt", "dom07_offline_travel_weather_resilience")]["hardware_support"],
                "honest_fallback_only",
            )

    def test_07_3d_coverage_tensor_and_14x10_aggregation_math(self) -> None:
        ing = sdfs.ingest_existing_summaries(force_snapshots=True)
        cov = sdfs.build_coverage_and_blindspot_matrix(ing)
        self.assertEqual(cov["dimensions"]["total_cells"], 1680)
        self.assertEqual(len(cov["cells_3d"]), 1680)
        self.assertEqual(sum(cov["cell_trust_counts"].values()), 1680)
        self.assertEqual(len(cov["matrix_14x10"]), 140)
        for m in cov["matrix_14x10"]:
            self.assertEqual(
                m["live_measured_dgs"]
                + m["simulated_calibrated_dgs"]
                + m["partially_covered_dgs"]
                + m["uncovered_dgs"],
                12,
            )
            self.assertGreaterEqual(m["mean_coverage"], 0.0)
            self.assertLessEqual(m["mean_coverage"], 1.0)
        self.assertEqual(len(cov["per_device_group"]), 12)
        for drec in cov["per_device_group"].values():
            self.assertEqual(drec["total_cells"], 140)

    def test_08_pareto_score_formula_and_bounds_enforcement(self) -> None:
        score = sdfs.compute_pareto_score(1.0, 0.5, 0.25, 0.0)
        self.assertAlmostEqual(score, 0.35 * 1.0 + 0.30 * 0.5 + 0.20 * 0.25 + 0.15 * 0.0, places=4)
        self.assertAlmostEqual(sdfs.compute_pareto_score(1.0, 1.0, 1.0, 1.0), 1.0, places=4)
        with self.assertRaises(ValueError):
            sdfs.compute_pareto_score(1.05, 0.5, 0.5, 0.5)
        with self.assertRaises(ValueError):
            sdfs.compute_pareto_score(-0.01, 0.5, 0.5, 0.5)
        with self.assertRaises(ValueError):
            sdfs.compute_pareto_score(True, 0.5, 0.5, 0.5)  # type: ignore[arg-type]
        with self.assertRaises(ValueError):
            sdfs.compute_pareto_score(float("nan"), 0.5, 0.5, 0.5)

    def test_09_pareto_4d_dominance_detection(self) -> None:
        a = sdfs.ALL_FRONTIER_CANDIDATES[0]
        b = sdfs.ALL_FRONTIER_CANDIDATES[-1]
        self.assertTrue(sdfs._dominates_4d(a, b))
        self.assertFalse(sdfs._dominates_4d(b, a))
        self.assertFalse(sdfs._dominates_4d(a, a))

    def test_10_top_16_ranking_monotonicity_and_required_blindspot_themes(self) -> None:
        res = sdfs.run_frontier_search(force_snapshots=True, top_k=16)
        fr = res["frontier_ranking"]
        top16 = fr["top_use_cases"]
        self.assertEqual(len(top16), 16)
        self.assertGreater(fr["candidates_evaluated"], 16)
        scores = [u["pareto_score"] for u in top16]
        self.assertEqual(scores, sorted(scores, reverse=True))
        for idx, u in enumerate(top16, start=1):
            self.assertEqual(u["rank"], idx)
            self.assertGreater(u["uncovered_or_partial_cells_addressed_count"], 0)

        ids = {u["use_case_id"] for u in top16}
        self.assertIn("frontier_01_ble_stalker_co_movement_scorer", ids)
        self.assertIn("frontier_02_nfc_haptic_eyesfree_pill_hydration", ids)
        self.assertIn("frontier_03_pwm_flicker_visual_comfort_guard", ids)
        self.assertIn("frontier_04_low_ram_dg5_dg6_tier1_graceful_rescue", ids)
        self.assertIn("frontier_05_acoustic_pomodoro_speech_masker", ids)
        self.assertIn("frontier_07_swpqp1_selective_merkle_age_proof", ids)
        self.assertIn("frontier_13_sandboxed_moe_quorum_airlock_desk", ids)

    def test_11_top_16_spans_all_14_interfaces_10_domains_12_device_groups(self) -> None:
        res = sdfs.run_frontier_search(force_snapshots=True, top_k=16)
        span = res["frontier_ranking"]["top_k_span"]
        self.assertEqual(span["interfaces_covered_count"], 14)
        self.assertEqual(span["domains_covered_count"], 10)
        self.assertEqual(span["device_groups_covered_count"], 12)
        self.assertGreaterEqual(span["distinct_42tools_exercised_count"], 18)

    def test_12_all_22_candidates_pass_functiongemma_42tool_validator(self) -> None:
        res = sdfs.run_frontier_search(force_snapshots=True, top_k=16)
        fr = res["frontier_ranking"]
        self.assertTrue(fr["all_top_fg_42tool_valid"])
        self.assertTrue(fr["all_candidates_fg_42tool_valid"])
        for item in fr["top_use_cases"] + fr["runner_up_use_cases"]:
            self.assertTrue(item["fg_42tool_valid"], msg=f"Invalid template in {item['use_case_id']}: {item['fg_42tool_violations']}")
            self.assertEqual(item["fg_42tool_violations"], [])
            for t in item["tools_used"]:
                self.assertIn(t, fg6.CANONICAL_FG_42_TOOLS_SET)

    def test_13_fail_closed_42tool_rejection_on_rf_tx_or_dh2_or_wan_violation(self) -> None:
        base_cand = sdfs.ALL_FRONTIER_CANDIDATES[0]
        bad_rf_cand = sdfs.FrontierCandidateSpec(
            **{
                **base_cand.__dict__,
                "use_case_id": "bad_rf_tx_candidate",
                "tool_calls": (("device_interface_bridge", {"interface": "rtl_sdr", "tx_allowed": True, "rx_freq_mhz": 433.92}),),
            }
        )
        ing = sdfs.ingest_existing_summaries(force_snapshots=True)
        cov = sdfs.build_coverage_and_blindspot_matrix(ing)
        bad_rank = sdfs.rank_frontier_use_cases(cov, candidates=(bad_rf_cand,), bench_dir=None, top_k=1)
        self.assertFalse(bad_rank["all_top_fg_42tool_valid"])
        self.assertFalse(bad_rank["top_use_cases"][0]["fg_42tool_valid"])

    def test_14_zero_leakage_against_all_repo_benchmarks(self) -> None:
        res = sdfs.run_frontier_search(force_snapshots=True, bench_dir=sdfs.DEFAULT_BENCH_DIR, top_k=16)
        leak_top = res["frontier_ranking"]["zero_leakage_top_k"]
        leak_all = res["frontier_ranking"]["zero_leakage_all_candidates"]
        self.assertTrue(leak_top["ok"])
        self.assertTrue(leak_all["ok"])
        self.assertGreaterEqual(leak_top["bench_star_files_checked"], 20)
        self.assertGreaterEqual(leak_top["benchmark_rows_checked"], 1000)
        self.assertEqual(leak_top["exact_leaks_count"], 0)
        self.assertEqual(leak_top["fuzzy_leaks_count"], 0)
        self.assertEqual(leak_top["intra_leaks_count"], 0)
        self.assertLess(leak_top["max_bench_star_jaccard"], 0.70)
        self.assertLess(leak_top["max_cross_jaccard"], 0.70)
        self.assertLess(leak_top["max_intra_jaccard"], 0.70)

    def test_15_zero_leakage_auditor_catches_injected_exact_and_fuzzy_leaks(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            bdir = Path(td)
            (bdir / "bench_synthetic_trap.jsonl").write_text(
                "\n".join([
                    json.dumps({"id": "trap_exact", "user_text": "Correlate passive Bluetooth beacon sightings across walk segments locally."}),
                    json.dumps({"id": "trap_fuzzy", "user_text": "Measure desk lamp PWM flicker modulation frequency locally and morph this display into flat monochrome comfort mode."}),
                ]) + "\n",
                encoding="utf-8",
            )
            audit = sdfs.audit_benchmark_zero_leakage(
                [
                    ("probe_exact", "Correlate passive Bluetooth beacon sightings across walk segments locally."),
                    ("probe_fuzzy", "Measure desk lamp PWM flicker modulation frequency locally and morph this display into flat monochrome relaxed comfort mode."),
                ],
                bench_dir=bdir,
                jaccard_threshold=0.70,
            )
            self.assertFalse(audit["ok"])
            self.assertEqual(audit["exact_leaks_count"], 1)
            self.assertGreaterEqual(audit["fuzzy_leaks_count"], 2)
            self.assertGreaterEqual(audit["max_bench_star_jaccard"], 0.70)

    def test_16_png_heatmap_renderer_chunks_dimensions_and_non_blank_variance(self) -> None:
        res = sdfs.run_frontier_search(force_snapshots=True, top_k=16)
        with tempfile.TemporaryDirectory() as td:
            png_path = Path(td) / "frontier_gap_matrix.png"
            meta = sdfs.render_frontier_gap_matrix_png(res, png_path)
            self.assertEqual((meta["width"], meta["height"]), (1760, 1060))
            raw = png_path.read_bytes()
            self.assertEqual(sdfs.verify_png_bytes(raw), (1760, 1060))

            # Decompress IDAT payload to assert exact scanline byte length & non-blank RGB diversity
            pos = 8
            idat_parts = []
            while pos + 12 <= len(raw):
                ln = struct.unpack(">I", raw[pos : pos + 4])[0]
                ct = raw[pos + 4 : pos + 8]
                if ct == b"IDAT":
                    idat_parts.append(raw[pos + 8 : pos + 8 + ln])
                pos += 12 + ln
            decompressed = zlib.decompress(b"".join(idat_parts))
            self.assertEqual(len(decompressed), (1760 * 3 + 1) * 1060)
            distinct_rgb_samples = {
                (decompressed[off], decompressed[off + 1], decompressed[off + 2])
                for off in range(1, len(decompressed), 511)
            }
            self.assertGreater(len(distinct_rgb_samples), 12)

    def test_17_write_frontier_artifacts_creates_png_report_and_summary_json(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "out"
            summary = sdfs.write_frontier_artifacts(out_dir=out_dir, force_snapshots=True, top_k=16)
            self.assertTrue(summary["ok"])
            self.assertTrue((out_dir / "frontier_gap_matrix.png").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "summary.json").is_file())
            disk_summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(disk_summary["schema_version"], sdfs.SCHEMA_VERSION)
            self.assertEqual(len(disk_summary["frontier_ranking"]["top_use_cases"]), 16)
            report_text = (out_dir / "report.md").read_text(encoding="utf-8")
            self.assertIn("Summary-Driven Frontier Use-Case", report_text)
            self.assertIn("<start_function_call>call:", report_text)

    def test_18_cli_main_json_and_out_dir_exit_codes(self) -> None:
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = sdfs.main(["--force-snapshots", "--json"])
        self.assertEqual(rc, 0)
        parsed = json.loads(buf.getvalue())
        self.assertTrue(parsed["ok"])
        self.assertEqual(parsed["frontier_ranking"]["top_k"], 16)

        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "cli_out"
            buf2 = io.StringIO()
            with contextlib.redirect_stdout(buf2):
                rc2 = sdfs.main(["--force-snapshots", "--out-dir", str(out_dir)])
            self.assertEqual(rc2, 0)
            self.assertIn("ok=True", buf2.getvalue())
            self.assertTrue((out_dir / "frontier_gap_matrix.png").is_file())


if __name__ == "__main__":
    unittest.main()
