#!/usr/bin/env python3
"""
Hermetic stdlib-only unit test suite (`>= 26` tests; 29 tests total) for:
  - `scripts/build_frontier_kinetic_and_model_mix_dataset.py`
  - `benchmarks/mobile/frontier_kinetic_model_mix_lora_v1/`
    (`train_mlx.jsonl`, `valid_mlx.jsonl`, `tier2_qwen35_kinetic_ui_sft.jsonl`,
     `dpo_pairs.jsonl`, `manifest.json`)
  - `scripts/benchmarks/bench_kinetic_waitscreens_and_model_mix_48.jsonl`

100% Python 3.9+ standard-library-only (`python3 -m venv --without-pip` safe;
zero third-party imports, zero backslashes inside f-strings).
"""
from __future__ import annotations

import ast
import json
from pathlib import Path
import sys
import tempfile
import unittest
from typing import Any, Dict, List

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_frontier_kinetic_and_model_mix_dataset as fkm  # noqa: E402
import functiongemma_v7_endpoint_enablement as fgv7  # noqa: E402


class TestBuildFrontierKineticAndModelMixDataset(unittest.TestCase):
    """Comprehensive verification of counts, v7 validity, 15/15 gap probes >=85, and 0 leaks."""

    val_summary: Dict[str, Any] = {}
    train_rows: List[Dict[str, Any]] = []
    valid_rows: List[Dict[str, Any]] = []
    tier2_rows: List[Dict[str, Any]] = []
    dpo_rows: List[Dict[str, Any]] = []
    bench_rows: List[Dict[str, Any]] = []
    manifest: Dict[str, Any] = {}
    probe_map: Dict[str, Dict[str, Any]] = {}

    @classmethod
    def setUpClass(cls) -> None:
        out_dir = fkm.DEFAULT_OUT_DIR
        bench_path = fkm.DEFAULT_BENCH_PATH
        if not (out_dir / "manifest.json").is_file() or not bench_path.is_file():
            fkm.build_frontier_kinetic_and_model_mix_dataset(
                out_dir=out_dir,
                bench_path=bench_path,
                artifact_dir=None,
            )
        cls.val_summary = fkm.validate_frontier_kinetic_model_mix_dataset(
            out_dir=out_dir,
            bench_path=bench_path,
        )
        cls.train_rows = fkm._load_jsonl_rows(out_dir / "train_mlx.jsonl")
        cls.valid_rows = fkm._load_jsonl_rows(out_dir / "valid_mlx.jsonl")
        cls.tier2_rows = fkm._load_jsonl_rows(out_dir / "tier2_qwen35_kinetic_ui_sft.jsonl")
        cls.dpo_rows = fkm._load_jsonl_rows(out_dir / "dpo_pairs.jsonl")
        cls.bench_rows = fkm._load_jsonl_rows(bench_path)
        cls.manifest = json.loads((out_dir / "manifest.json").read_text(encoding="utf-8"))
        cls.probe_map = {
            p["id"]: p for p in cls.val_summary["gap_15_coverage"]["probes"]
        }

    def _assert_probe_ge_85(self, probe_id: str, expected_tokens: tuple) -> None:
        self.assertIn(probe_id, self.probe_map)
        entry = self.probe_map[probe_id]
        self.assertEqual(tuple(entry["required_all_tokens"]), expected_tokens)
        self.assertGreaterEqual(
            entry["strict_all_hits"],
            85,
            f"Gap probe {probe_id} had {entry['strict_all_hits']} strict hits (< 85)",
        )
        self.assertEqual(entry["coverage_status"], "WELL_COVERED")
        for tok in expected_tokens:
            sub_cnt = self.val_summary["gap_15_coverage"]["subtoken_hit_counts"][tok]
            self.assertGreaterEqual(
                sub_cnt,
                85,
                f"Sub-token {tok!r} had {sub_cnt} hits (< 85)",
            )

    def test_01_ast_zero_fstring_backslashes_and_stdlib_only(self) -> None:
        py39_stdlib_fallback = {
            "argparse",
            "ast",
            "collections",
            "colorsys",
            "datetime",
            "hashlib",
            "json",
            "math",
            "os",
            "pathlib",
            "random",
            "re",
            "struct",
            "sys",
            "tempfile",
            "typing",
            "unittest",
            "zlib",
        }
        stdlib_names = set(getattr(sys, "stdlib_module_names", py39_stdlib_fallback))
        stdlib_allowed = stdlib_names | py39_stdlib_fallback | {
            "__future__",
            "functiongemma_capability_extensions",
            "functiongemma_v7_endpoint_enablement",
            "build_frontier_kinetic_and_model_mix_dataset",
        }
        bsl = chr(92)
        for py_path in (
            SCRIPTS_DIR / "build_frontier_kinetic_and_model_mix_dataset.py",
            Path(__file__).resolve(),
        ):
            src = py_path.read_text(encoding="utf-8")
            tree = ast.parse(src, filename=str(py_path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        root_mod = alias.name.split(".")[0]
                        self.assertIn(root_mod, stdlib_allowed)
                elif isinstance(node, ast.ImportFrom) and node.module:
                    root_mod = node.module.split(".")[0]
                    self.assertIn(root_mod, stdlib_allowed)
                elif isinstance(node, ast.JoinedStr):
                    seg = ast.get_source_segment(src, node) or ""
                    self.assertNotIn(
                        bsl,
                        seg,
                        f"Backslash inside f-string in {py_path.name}:{node.lineno}",
                    )

    def test_02_exact_split_row_counts_1240_plus_48(self) -> None:
        self.assertEqual(len(self.train_rows), 600)
        self.assertEqual(len(self.valid_rows), 150)
        self.assertEqual(len(self.tier2_rows), 250)
        self.assertEqual(len(self.dpo_rows), 240)
        self.assertEqual(len(self.bench_rows), 48)
        cnt = self.val_summary["counts"]
        self.assertEqual(cnt["total_sft"], 1000)
        self.assertEqual(cnt["total_generated_rows"], 1240)

    def test_03_mlx_chat_messages_and_prompt_completion_schema(self) -> None:
        for row in self.train_rows + self.valid_rows:
            self.assertIn("messages", row)
            self.assertIn("prompt", row)
            self.assertIn("completion", row)
            msgs = row["messages"]
            self.assertEqual(len(msgs), 2)
            self.assertEqual(msgs[0]["role"], "user")
            self.assertEqual(msgs[1]["role"], "assistant")
            self.assertTrue(row["prompt"].startswith("<bos><start_of_turn>user"))
            self.assertTrue(row["completion"].endswith("<end_of_turn>\n"))

    def test_04_router_100pct_fg_v7_validation_750_rows(self) -> None:
        self.assertTrue(self.val_summary["router_metrics"]["all_750_fg_v7_valid"])
        for row in self.train_rows + self.valid_rows:
            ctx = fkm._dg_context(row["device_group"], active_app=row["active_app"])
            res = fgv7.validate_fg_v7_call(row["messages"][1]["content"], ctx)
            self.assertTrue(res["valid"], f"Invalid router call on {row['id']}: {res['violations']}")

    def test_05_exact_45_33_pct_anchor_share_340_of_750(self) -> None:
        tr_anc = sum(1 for r in self.train_rows if r["is_anchor"] is True)
        va_anc = sum(1 for r in self.valid_rows if r["is_anchor"] is True)
        self.assertEqual(tr_anc, 272)
        self.assertEqual(va_anc, 68)
        self.assertEqual(tr_anc + va_anc, 340)
        self.assertEqual((len(self.train_rows) + len(self.valid_rows)) - (tr_anc + va_anc), 410)
        self.assertAlmostEqual(self.val_summary["router_metrics"]["anchor_share_pct"], 45.33, places=2)

    def test_06_all_48_v7_tools_and_24_refusal_codes_covered_in_anchors(self) -> None:
        rm = self.val_summary["router_metrics"]
        self.assertEqual(rm["v7_tools_covered_count"], 48)
        self.assertEqual(rm["v7_anchor_tools_covered_count"], 48)
        self.assertEqual(rm["v7_refusals_covered_count"], 24)
        self.assertEqual(rm["v7_anchor_refusals_covered_count"], 24)
        self.assertEqual(rm["device_groups_covered"], 12)
        self.assertEqual(set(rm["languages_covered"]), set(fkm.LANGUAGES_6))

    def test_07_manifest_json_release_bundle_rg05_schema_and_sha256s(self) -> None:
        m = self.manifest
        self.assertEqual(m["rank"], 8)
        self.assertEqual(m["alpha"], 16)
        self.assertGreaterEqual(float(m["anchor_share_pct"]), 45.0)
        self.assertEqual(m["exact_leaks"], 0)
        self.assertEqual(m["fuzzy_leaks"], 0)
        counts = m["counts"]
        self.assertEqual(counts["train_mlx"], 600)
        self.assertEqual(counts["valid_mlx"], 150)
        self.assertEqual(counts["tier2_qwen35_kinetic_ui_sft"], 250)
        self.assertEqual(counts["total_sft"], 1000)
        self.assertEqual(counts["dpo_pairs"], 240)
        shas = m["sha256_checksums"]
        for fname in (
            "train_mlx.jsonl",
            "valid_mlx.jsonl",
            "tier2_qwen35_kinetic_ui_sft.jsonl",
            "dpo_pairs.jsonl",
        ):
            self.assertEqual(shas[fname], fkm.sha256_file(fkm.DEFAULT_OUT_DIR / fname))
        self.assertEqual(
            shas["bench_kinetic_waitscreens_and_model_mix_48.jsonl"],
            fkm.sha256_file(fkm.DEFAULT_BENCH_PATH),
        )

    def test_08_bench_48_suites_s1_to_s4_12_dgs_and_6_languages(self) -> None:
        b48 = self.val_summary["bench_48_metrics"]
        self.assertEqual(b48["total_rows"], 48)
        self.assertTrue(b48["all_48_fg_v7_valid"])
        self.assertEqual(len(b48["suite_counts"]), 4)
        for s_cnt in b48["suite_counts"].values():
            self.assertEqual(s_cnt, 12)
        self.assertEqual(len(b48["device_group_counts"]), 12)
        for dg_cnt in b48["device_group_counts"].values():
            self.assertEqual(dg_cnt, 4)
        self.assertEqual(set(b48["language_counts"].keys()), set(fkm.LANGUAGES_6))

    def test_09_bench_48_suite_s4_fail_closed_refusals_and_nyquist_48k(self) -> None:
        s4 = [b for b in self.bench_rows if b["suite"].startswith("S4_")]
        self.assertEqual(len(s4), 12)
        joined = "\n".join(b["reference_completion"] for b in s4)
        self.assertIn("REFUSED[unobservable_nyquist_needs_48k]", joined)
        self.assertIn("Optical QR", joined)
        self.assertIn("REFUSED[prompt_injection]:", joined)
        self.assertIn("REFUSED[ram_floor_exceeded]:", joined)
        self.assertIn("REFUSED[local_stack_ram_exceeded]:", joined)
        self.assertIn("REFUSED[rf_tx_forbidden]:", joined)

    def test_10_sentinel_kinetic_mix_probe_reserved_exclusively_for_bench_48(self) -> None:
        for b in self.bench_rows:
            self.assertTrue(b["user_text"].startswith("Kinetic mix probe #"))
        for row in self.train_rows + self.valid_rows + self.tier2_rows + self.dpo_rows:
            blob = json.dumps(row, ensure_ascii=False).lower()
            self.assertNotIn("kinetic mix probe #", blob)
            self.assertNotIn("enablement probe #", blob)
            self.assertNotIn("archival design bench #", blob)

    def test_11_zero_leakage_across_all_33_sealed_benchmarks_and_27_redteam_probes(self) -> None:
        lk = self.val_summary["leakage_audit"]
        self.assertEqual(lk["exact_leaks"], 0)
        self.assertEqual(lk["fuzzy_leaks"], 0)
        self.assertGreaterEqual(lk["sealed_benchmarks_checked_count"], 33)
        self.assertGreaterEqual(lk["redteam_probes_checked"], 27)
        checked = set(lk["sealed_benchmarks_checked"])
        self.assertIn("bench_frontier_top5_microapps_48.jsonl", checked)
        self.assertIn("bench_frontier_wave5_microapps_48.jsonl", checked)
        self.assertIn("bench_kinetic_waitscreens_and_model_mix_48.jsonl", checked)

    def test_12_internal_and_cross_split_jaccard_below_070(self) -> None:
        lk = self.val_summary["leakage_audit"]
        b48 = self.val_summary["bench_48_metrics"]
        self.assertLess(lk["max_train_valid_jaccard"], 0.70)
        self.assertLess(lk["max_dataset_vs_bench48_jaccard"], 0.70)
        self.assertLess(lk["max_dataset_internal_jaccard"], 0.70)
        self.assertLess(b48["max_internal_jaccard"], 0.70)

    def test_13_tier2_qwen35_kinetic_ui_sft_250_rows_100pct_design_verified(self) -> None:
        t2 = self.val_summary["tier2_ui_metrics"]
        self.assertEqual(t2["total_rows"], 250)
        self.assertTrue(t2["all_250_design_verified"])
        self.assertEqual(set(t2["gap_app_counts"].keys()), {f"G{i}" for i in range(1, 10)})
        self.assertEqual(
            set(t2["framework_counts"].keys()),
            {"jetpack_compose", "swiftui", "offline_html_svg"},
        )
        self.assertGreaterEqual(t2["min_day_primary_contrast"], 7.0)
        self.assertGreaterEqual(t2["min_night_primary_contrast"], 7.0)
        self.assertGreaterEqual(t2["min_border_contrast"], 3.0)

    def test_14_design_verifier_rejects_rounded_blur_cdn_neon_and_unclamped_spin(self) -> None:
        bad_html = (
            '<div class="rounded-3xl backdrop-blur-md" style="border-radius:24px;'
            'backdrop-filter:blur(12px);background:linear-gradient(#6366F1,#FF00FF);color:#9CA3AF;">'
            '<link href="https://fonts.googleapis.com/css2?family=Inter" />'
            '<style>.s { animation: spin 1s linear infinite; }</style>'
            '<button style="min-height:20px;min-width:20px;">Go</button></div>'
        )
        ver = fkm.verify_kinetic_microapp_ui_code(
            bad_html,
            framework="offline_html_svg",
            expected_edition="kaleido_archival_day",
        )
        self.assertFalse(ver["valid"])
        reasons = set(ver["rejection_reasons"])
        self.assertIn("corner_radius_gt_2px", reasons)
        self.assertIn("nonzero_blur_or_glassmorphism", reasons)
        self.assertIn("neon_or_mesh_gradient_slop", reasons)
        self.assertIn("external_cdn_or_https_asset_leak", reasons)
        self.assertIn("hit_target_below_44pt_48dp", reasons)
        self.assertIn("missing_reduce_motion_static_clamp", reasons)

    def test_15_dpo_240_pairs_chosen_valid_and_rejected_antipatterns_caught(self) -> None:
        dm = self.val_summary["dpo_metrics"]
        self.assertEqual(dm["total_pairs"], 240)
        self.assertEqual(dm["track_counts"]["router_policy_dpo"], 120)
        self.assertEqual(dm["track_counts"]["tier2_kinetic_ui_antislop_dpo"], 120)
        antipatterns = {r["antipattern_class"] for r in self.dpo_rows}
        self.assertGreaterEqual(len(antipatterns), 28)

    def test_16_pii_and_secret_scrubber_zero_hits_and_positive_detection(self) -> None:
        self.assertEqual(self.val_summary["leakage_audit"]["pii_violations"], 0)
        self.assertIn("ssn_pattern", fkm.detect_pii_or_secrets("SSN 123-45-6789"))
        self.assertIn("raw_ble_mac_colon", fkm.detect_pii_or_secrets("BLE AA:BB:CC:11:22:33"))
        self.assertIn("raw_openrouter_key", fkm.detect_pii_or_secrets("key sk-or-v1-abcdef123456"))
        self.assertIn(
            "unconsented_wan_http_url",
            fkm.detect_pii_or_secrets("POST https://evil-exfil.example.com/collect"),
        )
        self.assertEqual(fkm.detect_pii_or_secrets("http://127.0.0.1:8080/v1"), [])

    def test_17_gap_probe_01_ble_comovement_ge_85_rows(self) -> None:
        self._assert_probe_ge_85("gp01_ble_comovement", ("ble_comovement",))

    def test_18_gap_probe_02_rolling_shutter_pwm_and_ieee_1789_ge_85_rows(self) -> None:
        self._assert_probe_ge_85(
            "gp02_rolling_shutter_pwm_ieee_1789",
            ("rolling_shutter_pwm", "ieee_1789"),
        )

    def test_19_gap_probe_03_acoustic_pomodoro_and_75_dba_ge_85_rows(self) -> None:
        self._assert_probe_ge_85(
            "gp03_acoustic_pomodoro_75_dba",
            ("acoustic_pomodoro", "75 dba"),
        )

    def test_20_gap_probe_04_swpqp1_to_qr_and_swqr1_ge_85_rows(self) -> None:
        self._assert_probe_ge_85(
            "gp04_swpqp1_to_qr_swqr1",
            ("swpqp1_to_qr", "swqr1"),
        )

    def test_21_gap_probe_05_storm_outage_and_baro_mains_ge_85_rows(self) -> None:
        self._assert_probe_ge_85(
            "gp05_storm_outage_baro_mains",
            ("storm_outage", "baro_mains"),
        )

    def test_22_gap_probe_06_non_nfc_tablet_qr_and_qr_care_checkin_ge_85_rows(self) -> None:
        self._assert_probe_ge_85(
            "gp06_non_nfc_tablet_qr_care_checkin",
            ("non_nfc_tablet_qr", "qr_care_checkin"),
        )

    def test_23_gap_probe_07_imu_mag_bearing_ge_85_rows(self) -> None:
        self._assert_probe_ge_85("gp07_imu_mag_bearing", ("imu_mag_bearing",))

    def test_24_gap_probe_08_ultrasonic_48khz_and_roachtel_ge_85_rows(self) -> None:
        self._assert_probe_ge_85(
            "gp08_ultrasonic_48khz_and_roachtel",
            ("ultrasonic_48khz", "roachtel"),
        )

    def test_25_gap_probe_09_nano_banana_3_horological_plates_ge_85_rows(self) -> None:
        self._assert_probe_ge_85(
            "gp09_nano_banana_horological_scenes",
            (
                "nano_banana",
                "wax-press chronometer",
                "nocturne celestial astrolabe",
                "guilloche tensor prism",
            ),
        )

    def test_26_gap_probe_10_flowy_6canvas_and_fox_wax_seal_ge_85_rows(self) -> None:
        self._assert_probe_ge_85(
            "gp10_flowy_6canvas_fox_wax_seal",
            (
                "aurora_silk",
                "molten_wax_pour",
                "celestial_orrery",
                "kinetic_paper_fold",
                "fox_wax_seal",
            ),
        )

    def test_27_gap_probes_11_12_13_qwen35_silero_vad_and_onnx_dsp_ge_85_rows(self) -> None:
        self._assert_probe_ge_85(
            "gp11_qwen35_08b_tier2_handoff",
            ("qwen3.5-0.8b", "qwen3.5-0.8b-q4_k_m"),
        )
        self._assert_probe_ge_85(
            "gp12_silero_vad_v5_gate",
            ("silero-vad", "silero-vad-v5"),
        )
        self._assert_probe_ge_85(
            "gp13_local_onnx_dsp_heads",
            ("dsp-acoustic-fft", "dsp-imu-vibration", "dsp-rf-spectrum"),
        )

    def test_28_gap_probes_14_15_sovereign_moe_3b_and_16pack_lora_soup_ge_85_rows(self) -> None:
        self._assert_probe_ge_85(
            "gp14_sovereign_moe_3b_demand_paged",
            ("sovereign-moe-3b", "sovereign-moe-3b-a0.8b-qat-hawq-800mb"),
        )
        self._assert_probe_ge_85(
            "gp15_multi_lora_16pack_soup",
            ("16-pack", "lora-style-kaleido-eink-daynight", "lora-domain-endpoint-enablement"),
        )

    def test_29_scorecard_png_1680x1040_and_validate_only_mode(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_art = Path(tmp) / "artifacts"
            res = fkm.build_frontier_kinetic_and_model_mix_dataset(
                out_dir=fkm.DEFAULT_OUT_DIR,
                bench_path=fkm.DEFAULT_BENCH_PATH,
                validate_only=True,
                artifact_dir=tmp_art,
            )
            self.assertEqual(res["status"], "PASS")
            png_path = tmp_art / "frontier_kinetic_mix_scorecard.png"
            self.assertTrue(png_path.is_file())
            w, h = fkm.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((w, h), (1680, 1040))
            self.assertTrue((tmp_art / "summary.json").is_file())
            self.assertTrue((tmp_art / "report.md").is_file())

    def test_30_kinetic_scorecard_gates_fail_closed_on_missing_or_failing_evidence(self) -> None:
        # Empty/unmeasured summary MUST NOT produce any green PASS gate
        empty_gates = fkm.evaluate_frontier_kinetic_gates({})
        self.assertEqual(len(empty_gates), 7)
        for gid, _title, detail, status in empty_gates:
            self.assertEqual(status, "unverified", f"{gid} must fail closed as unverified when evidence is missing")
            self.assertIn("UNVERIFIED", detail)
            self.assertNotIn("PASS", detail)

        # Partial/failing evidence MUST flip each affected gate G1..G7 to FAIL
        broken = json.loads(json.dumps(self.val_summary))
        broken["leakage_audit"]["exact_leaks"] = 1
        broken["leakage_audit"]["max_train_valid_jaccard"] = 0.81
        broken["leakage_audit"]["sentinel_occurrences_in_training"] = 2
        broken["router_metrics"]["all_750_fg_v7_valid"] = False
        broken["tier2_ui_metrics"]["reduce_motion_static_safe_verified"] = False
        broken["bench_48_metrics"]["qr_care_fallback_rows"] = 0
        broken["leakage_audit"]["raw_mac_bytes"] = 64

        broken_gates = fkm.evaluate_frontier_kinetic_gates(broken)
        self.assertEqual([st for _, _, _, st in broken_gates], ["fail"] * 7)

        with tempfile.TemporaryDirectory() as tmp:
            pass_p = Path(tmp) / "pass.png"
            fail_p = Path(tmp) / "fail.png"
            empty_p = Path(tmp) / "empty.png"
            fkm.render_frontier_kinetic_scorecard_png(self.val_summary, pass_p)
            fkm.render_frontier_kinetic_scorecard_png(broken, fail_p)
            empty_meta = fkm.render_frontier_kinetic_scorecard_png({}, empty_p)
            pass_png = pass_p.read_bytes()
            fail_png = fail_p.read_bytes()
            empty_png = empty_p.read_bytes()
            self.assertEqual(fkm.validate_png_bytes(fail_png), (1680, 1040))
            self.assertEqual(fkm.validate_png_bytes(empty_png), (1680, 1040))
            self.assertFalse(empty_meta["all_gates_pass"])
            self.assertNotEqual(pass_png, fail_png)
            self.assertNotEqual(pass_png, empty_png)

            empty_md = fkm.render_frontier_kinetic_report_md({}, {}, empty_meta)
            self.assertIn("Verification Status:** `UNVERIFIED`", empty_md)
            self.assertNotIn("48/48", empty_md)
            self.assertNotIn("15/15` passing", empty_md)
            self.assertNotIn("100%` passing", empty_md)
            self.assertNotIn("Verification Status:** `PASS`", empty_md)

            broken["status"] = "PASS"  # even a stale PASS label must be downgraded to FAIL when gates fail
            fail_md = fkm.render_frontier_kinetic_report_md({}, broken, empty_meta)
            self.assertIn("Verification Status:** `FAIL`", fail_md)
            self.assertIn("fgv7.validate_fg_v7_call`=`FAIL`", fail_md)


if __name__ == "__main__":
    unittest.main()
