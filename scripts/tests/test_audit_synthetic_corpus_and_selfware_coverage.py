#!/usr/bin/env python3
"""Hermetic stdlib-only unit test suite for `audit_synthetic_corpus_and_selfware_coverage.py`.

Passes in clean CI checkouts without `/Users/ivo/.cache` and inside bare
`python3 -m venv --without-pip` virtual environments.
"""

from __future__ import annotations

import copy
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_synthetic_corpus_and_selfware_coverage as auditor  # noqa: E402


class TestSyntheticCorpusAndSelfwareCoverageAudit(unittest.TestCase):
    """18 hermetic unit tests covering corpus census, BPE math, AST scan, PNG, and CI fallback."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.hermetic_cache = Path("/nonexistent_hermetic_ci_cache_root/datasets")
        cls.hermetic_summary = auditor.run_full_audit(
            repo_root=REPO_ROOT,
            cache_dir=cls.hermetic_cache,
            out_dir=None,
        )

    def test_01_code_shape_detection_matches_token_count_rs(self) -> None:
        self.assertTrue(auditor.is_code_shaped("pub fn estimate_content_tokens(s: &str) -> usize { 1 }"))
        self.assertTrue(auditor.is_code_shaped("def compute_metrics(items):\n    return len(items)"))
        self.assertTrue(auditor.is_code_shaped("{a;b;c;d;e;f;g;h;i;j;k;l;m;n;o;p;}"))
        self.assertFalse(auditor.is_code_shaped("Summarize my calm weekly reading notes offline."))

    def test_02_code_calibration_1_10x_margin_and_min_64_floor(self) -> None:
        code_snippet = "pub fn run_check() {\n" + ("    let value = compute_step(1);\n" * 12) + "}\n"
        prose_block = "Offline sovereign calm note summary for weekly review. " * 12
        self.assertEqual(auditor.apply_code_calibration(40, code_snippet), 40)
        self.assertEqual(auditor.apply_code_calibration(100, prose_block), 100)
        self.assertEqual(auditor.apply_code_calibration(100, code_snippet), 110)

    def test_03_estimate_crate_bpe_tokens_monotonic_and_unicode_safe(self) -> None:
        self.assertEqual(auditor.estimate_crate_bpe_tokens(""), 0)
        t_short = auditor.estimate_crate_bpe_tokens("selfware doctor --all")
        t_long = auditor.estimate_crate_bpe_tokens("selfware doctor --all " * 25)
        t_utf8 = auditor.estimate_crate_bpe_tokens("オフラインでモデルの安全パスポートを検証してください")
        self.assertGreaterEqual(t_short, 3)
        self.assertGreater(t_long, t_short * 15)
        self.assertGreater(t_utf8, 5)

    def test_04_gini_coefficient_bounds_and_extremes(self) -> None:
        self.assertEqual(auditor.compute_gini_coefficient([100, 100, 100, 100]), 0.0)
        self.assertEqual(auditor.compute_gini_coefficient([42]), 0.0)
        self.assertEqual(auditor.compute_gini_coefficient([]), 0.0)
        skewed = auditor.compute_gini_coefficient([1, 1, 1, 1, 1000])
        self.assertGreater(skewed, 0.70)
        self.assertLessEqual(skewed, 1.0)

    def test_05_embedded_45_cached_census_integrity(self) -> None:
        self.assertEqual(len(auditor.EMBEDDED_45_CACHED_CENSUS), 45)
        ids = {row["id"] for row in auditor.EMBEDDED_45_CACHED_CENSUS}
        self.assertEqual(len(ids), 45)
        for prefix in ("fg_v4_", "fg_v5_", "fg_v6_", "lfm3_trackb_"):
            self.assertTrue(any(ds_id.startswith(prefix) for ds_id in ids), prefix)
        self.assertIn("looped_sovereign_v1", ids)
        self.assertIn("mirage_ui_segmentation_v1", ids)
        self.assertEqual(
            set(auditor.EMBEDDED_FG42_CORPUS_COUNTS.keys()),
            set(auditor.CANONICAL_FG_V6_42_TOOLS),
        )

    def test_06_hermetic_ci_fallback_without_cache_dir(self) -> None:
        cen = self.hermetic_summary["corpus_census"]
        self.assertEqual(cen["cache_mode"], "hermetic_embedded_fallback")
        self.assertEqual(cen["cached_datasets_count"], 45)
        self.assertGreaterEqual(cen["repo_baseline_loras_count"], 2)
        self.assertTrue(self.hermetic_summary["all_gates_passed"], self.hermetic_summary["gates"])
        self.assertTrue(all(g["passed"] for g in self.hermetic_summary["gates"]))

    def test_07_no_cache_cli_flag_end_to_end_in_temp_out_dir(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "artifacts"
            buf = io.StringIO()
            with mock.patch("sys.stdout", buf):
                rc = auditor.main(
                    [
                        "--repo-root",
                        str(REPO_ROOT),
                        "--no-cache",
                        "--out-dir",
                        str(out_dir),
                        "--json-stdout",
                    ]
                )
            self.assertEqual(rc, 0)
            payload = json.loads(buf.getvalue())
            self.assertTrue(payload["all_gates_passed"])
            self.assertEqual(payload["cache_mode"], "hermetic_embedded_fallback")
            self.assertTrue((out_dir / "corpus_and_selfware_coverage_map.png").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "summary.json").is_file())

    def test_08_canonical_split_resolver_prevents_mlx_mirror_double_counting(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ds_dir = Path(tmp) / "synthetic_pack_v1"
            ds_dir.mkdir()
            sample_row = '{"messages":[{"role":"user","content":"probe"},{"role":"assistant","content":"call:probe_device_and_models{}"}]}\n'
            (ds_dir / "train.jsonl").write_text(sample_row * 5, encoding="utf-8")
            (ds_dir / "train_mlx.jsonl").write_text(sample_row * 5, encoding="utf-8")
            (ds_dir / "valid.jsonl").write_text(sample_row * 2, encoding="utf-8")
            (ds_dir / "valid_mlx.jsonl").write_text(sample_row * 2, encoding="utf-8")
            measured = auditor.measure_dataset_directory(ds_dir)
            self.assertEqual(measured["train"], 5)
            self.assertEqual(measured["valid"], 2)

    def test_09_measure_dataset_directory_sft_dpo_grpo_and_manifest_anchor(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ds_dir = Path(tmp) / "rl_dpo_pack_v1"
            ds_dir.mkdir()
            (ds_dir / "train.jsonl").write_text('{"text":"call:verify_model_passport{}"}\n' * 6, encoding="utf-8")
            (ds_dir / "valid.jsonl").write_text('{"text":"call:run_model_doctor{}"}\n' * 2, encoding="utf-8")
            (ds_dir / "dpo_pairs.jsonl").write_text('{"chosen":"ok","rejected":"bad"}\n' * 3, encoding="utf-8")
            (ds_dir / "grpo_groups.jsonl").write_text('{"candidates":[1,2,3,4]}\n' * 4, encoding="utf-8")
            (ds_dir / "manifest.json").write_text('{"anchor_share_pct": 44.5}', encoding="utf-8")
            measured = auditor.measure_dataset_directory(ds_dir)
            self.assertEqual(measured["train"], 6)
            self.assertEqual(measured["valid"], 2)
            self.assertEqual(measured["dpo"], 3)
            self.assertEqual(measured["grpo"], 16)
            self.assertEqual(measured["anchor_pct"], 44.5)
            self.assertGreater(measured["tokens"], 20)

    def test_10_safety_anchor_gate_fails_closed_below_33_3_pct(self) -> None:
        mutated_census = copy.deepcopy(self.hermetic_summary["corpus_census"])
        mutated_census["safety_anchor_audit"]["all_certified_above_floor"] = False
        mutated_census["safety_anchor_audit"]["min_certified_anchor_pct"] = 27.5
        gates = auditor.evaluate_audit_gates(mutated_census, self.hermetic_summary["selfware_coverage"])
        g3 = next(g for g in gates if g["gate_id"] == "G3_safety_anchor_floor_33_3")
        self.assertFalse(g3["passed"])

    def test_11_five_plane_canonical_80_units_completeness(self) -> None:
        self.assertEqual(len(auditor.CANONICAL_80_UNIT_SPECS), 80)
        by_plane = {p: 0 for p in (1, 2, 3, 4, 5)}
        for spec in auditor.CANONICAL_80_UNIT_SPECS:
            by_plane[spec[0]] += 1
        self.assertEqual(by_plane, {1: 13, 2: 26, 3: 8, 4: 8, 5: 25})

    def test_12_real_worktree_rust_and_cabi_ast_introspection(self) -> None:
        cb = auditor.introspect_selfware_codebase(REPO_ROOT)
        self.assertGreaterEqual(cb["plane1_cli_commands_count"], 30)
        self.assertGreaterEqual(cb["plane2_registered_tools_count"], 95)
        self.assertIn("tool_search", cb["plane2_registered_tools"])
        self.assertIn("patch_apply", cb["plane2_registered_tools"])
        self.assertIn("lsp_goto_definition", cb["plane2_registered_tools"])
        self.assertGreaterEqual(cb["plane5_cabi_header_functions_count"], 115)
        self.assertTrue(cb["plane5_cabi_exact_parity"])
        self.assertIn("sw_mobile_init", cb["plane5_cabi_functions"])
        self.assertIn("sw_mobile_free_string", cb["plane5_cabi_functions"])
        self.assertEqual(
            self.hermetic_summary["selfware_coverage"]["ast_verified_units_count"],
            80,
        )

    def test_13_coverage_status_classifier_thresholds(self) -> None:
        self.assertEqual(auditor.classify_coverage_status(0), "UNCOVERED_GAP")
        self.assertEqual(auditor.classify_coverage_status(1), "UNDER_SAMPLED")
        self.assertEqual(auditor.classify_coverage_status(79), "UNDER_SAMPLED")
        self.assertEqual(auditor.classify_coverage_status(80), "WELL_COVERED")
        self.assertEqual(auditor.classify_coverage_status(5000), "WELL_COVERED")

    def test_14_wave4_sd2_sd3_sd4_gap_closure_quantification(self) -> None:
        cov = self.hermetic_summary["selfware_coverage"]
        before = cov["overall_before_wave4"]
        after = cov["overall_after_wave4"]
        self.assertGreaterEqual(before["uncovered_gap"], 40)
        self.assertEqual(after["uncovered_gap"], 0)
        self.assertEqual(after["well_covered"], 80)
        attr = cov["wave4_extension_attribution"]
        for agent_id in ("SD2", "SD3", "SD4"):
            self.assertIn(agent_id, attr)
            self.assertGreater(attr[agent_id]["uncovered_gaps_closed"], 0)

    def test_15_sealed_benchmarks_inventory_counts(self) -> None:
        sb = auditor.inventory_sealed_benchmarks(REPO_ROOT)
        self.assertGreaterEqual(sb["bench_prefixed_suites_on_disk"], 22)
        self.assertGreaterEqual(sb["total_rows_on_disk"], 972)
        self.assertGreater(sb["total_tokens_on_disk"], 50000)

    def test_16_png_renderer_dimensions_signature_and_crc_validation(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            png_path = Path(tmp) / "coverage_map.png"
            meta = auditor.render_coverage_map_png(self.hermetic_summary, png_path)
            self.assertEqual((meta["width"], meta["height"]), (1720, 1060))
            raw = png_path.read_bytes()
            self.assertEqual(auditor.validate_png_bytes(raw), (1720, 1060))
            corrupted = bytearray(raw)
            corrupted[-6] ^= 0xFF
            with self.assertRaises(ValueError):
                auditor.validate_png_bytes(bytes(corrupted))

    def test_17_synthetic_mini_repo_and_cache_hermetic_fixture(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "mini_repo"
            cache = Path(tmp) / "mini_cache"
            (root / "benchmarks" / "mobile" / "mini_lora_v1").mkdir(parents=True)
            (root / "scripts" / "benchmarks").mkdir(parents=True)
            (cache / "fg_mini_cached_v1").mkdir(parents=True)
            row = '{"text":"REFUSED[airlock_egress_blocked] call:probe_device_and_models{}"}\n'
            (root / "benchmarks" / "mobile" / "mini_lora_v1" / "train_mlx.jsonl").write_text(row * 4, encoding="utf-8")
            (root / "benchmarks" / "mobile" / "mini_lora_v1" / "valid_mlx.jsonl").write_text(row * 1, encoding="utf-8")
            (cache / "fg_mini_cached_v1" / "train.jsonl").write_text(row * 6, encoding="utf-8")
            (cache / "fg_mini_cached_v1" / "valid.jsonl").write_text(row * 2, encoding="utf-8")
            (root / "scripts" / "benchmarks" / "bench_mini_8.jsonl").write_text(row * 8, encoding="utf-8")
            census = auditor.run_synthetic_corpus_census(root, cache, force_stream=True)
            self.assertEqual(census["cache_mode"], "live_cache")
            self.assertEqual(census["cached_datasets_count"], 1)
            self.assertEqual(census["repo_baseline_loras_count"], 1)
            self.assertEqual(census["pre_wave4_totals"]["sft_train_rows"], 10)
            self.assertEqual(census["sealed_benchmarks"]["total_rows_on_disk"], 8)

    def test_18_markdown_report_and_summary_json_schema_completeness(self) -> None:
        md = auditor.render_markdown_report(self.hermetic_summary)
        for section in (
            "## 1. Executive Scale & Supervision Census",
            "## 2. AST / Source Introspection & 5-Plane Real `selfware` Coverage Gap Audit",
            "## 3. Wave 4 Selfware-Function Extensions (`SD2`, `SD3`, `SD4`)",
            "## 4. Complete 80-Unit AST-Introspected Function Coverage Matrix",
            "## 5. Structured Verification Gates",
        ):
            self.assertIn(section, md)
        encoded = json.dumps(self.hermetic_summary)
        decoded = json.loads(encoded)
        self.assertEqual(decoded["schema_version"], auditor.SCHEMA_VERSION)


if __name__ == "__main__":
    unittest.main()
