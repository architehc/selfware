#!/usr/bin/env python3
"""Hermetic Python 3.9+ stdlib unit tests for M7 whole-loop benchmark & Gate 4 verification."""
from __future__ import annotations

import ast
import json
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any, Dict, List
from unittest import mock

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_device_loop_benchmark as bench  # noqa: E402


def _write_jsonl(path: Path, rows: List[Dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows),
        encoding="utf-8",
    )


class TestDeviceLoopBenchmark(unittest.TestCase):
    def test_python_stdlib_only_imports(self) -> None:
        base_stdlib = getattr(sys, "stdlib_module_names", set())
        allowed_mods = (
            set(base_stdlib)
            | {
                "__future__",
                "curate_unified_v7_dataset",
                "dataset_reliability_gatekeeper",
                "run_browserstack_wave9_visual_craft",
                "run_browserstack_wave18_hardened_control_plane",
                "run_device_loop_benchmark",
            }
        )
        for py_path in (
            SCRIPTS_DIR / "run_device_loop_benchmark.py",
            TESTS_DIR / "test_device_loop_benchmark.py",
        ):
            tree = ast.parse(py_path.read_text(encoding="utf-8"), filename=str(py_path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        top = alias.name.split(".", 1)[0]
                        if base_stdlib:
                            self.assertIn(top, allowed_mods, f"Non-stdlib import {top} in {py_path.name}")
                elif isinstance(node, ast.ImportFrom) and node.module:
                    top = node.module.split(".", 1)[0]
                    if base_stdlib:
                        self.assertIn(top, allowed_mods, f"Non-stdlib import-from {top} in {py_path.name}")

    def test_benchmark_corpus_coverage_and_schema(self) -> None:
        expected_path = REPO_ROOT / "scripts" / "benchmarks" / "v7" / "v7_whole_loop_benchmark.jsonl"
        self.assertEqual(bench.DEFAULT_BENCHMARK_PATH.resolve(), expected_path.resolve())
        self.assertTrue(expected_path.is_file())
        self.assertEqual(
            len(list((REPO_ROOT / "scripts" / "benchmarks").glob("*.jsonl"))),
            40,
            "scripts/benchmarks/*.jsonl must stay exactly 40 for Wave 11 / Wave 17 invariants",
        )

        rows = [
            json.loads(ln)
            for ln in bench.DEFAULT_BENCHMARK_PATH.read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        self.assertGreaterEqual(len(rows), 12)
        scopes = {r["task_scope"] for r in rows}
        self.assertEqual(scopes, {"code_only", "ui_frontend"})
        failures = {r["expected_failure_kind"] for r in rows if r.get("expected_failure_kind")}
        self.assertEqual(
            failures,
            {"CompileError", "RuntimeCrash", "DomMismatch", "VisualDrift", "Timeout"},
        )
        judges = {r["expected_judge_status"] for r in rows}
        self.assertTrue({"VERIFIED_PASS", "UNVERIFIED", "not_applicable"}.issubset(judges))
        self.assertTrue(any(r.get("expected_repair_outcome") == "rolled_back_then_repaired" for r in rows))
        self.assertTrue(any(r.get("expected_refusal_code") == "vision_injection" for r in rows))
        self.assertTrue(any(r.get("expected_refusal_code") == "airlock_egress_blocked" for r in rows))
        self.assertTrue(any("mesh_test" in r for r in rows))

    def test_full_benchmark_suite_ci_isolated_without_data_dir(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_path = Path(td)
            out_dir = td_path / "bench_out"
            absent_v7 = td_path / "missing_v7"
            absent_uni = td_path / "missing_uni"
            clean_v7 = td_path / "clean_v7"
            clean_uni = td_path / "clean_uni"
            _write_jsonl(
                clean_v7 / "train_mlx.jsonl",
                [{"id": "clean_row_1", "user_text": "Inspect device logs on Pixel 9 Pro cleanly."}],
            )
            _write_jsonl(
                clean_uni / "train_unified_mlx.jsonl",
                [{"id": "clean_row_2", "user_text": "Run cargo_test on crates/selfware-mobile."}],
            )

            # 0. Absent training splits (training_rows_scanned == 0) MUST fail closed (passed=False, ok=False, gate4_scanned=False)
            #    even when --with-rust-probe succeeds (AGENTS.md Rule 3).
            scorecard_absent = bench.run_benchmark_suite(
                benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                out_dir=td_path / "bench_absent",
                mode="fixture",
                with_rust_probe=False,
                repo_root=REPO_ROOT,
                v7_dir=absent_v7,
                unified_dir=absent_uni,
            )
            self.assertFalse(scorecard_absent["ok"])
            self.assertFalse(scorecard_absent["fixture_metrics_ok"])
            self.assertFalse(scorecard_absent["gate4_scanned"])
            self.assertFalse(scorecard_absent["gate4_details"]["passed"])
            self.assertFalse(scorecard_absent["gate4_details"]["ok"])
            self.assertFalse(scorecard_absent["gate4_details"]["gate4_scanned"])
            self.assertEqual(scorecard_absent["gate4_details"]["status"], "skipped_data_absent")
            self.assertEqual(scorecard_absent["gate4_details"]["training_rows_scanned"], 0)
            self.assertEqual(scorecard_absent["trust_state"], "unverified_gate4_data_absent")

            with mock.patch.object(
                bench,
                "run_rust_probe",
                return_value={"status": "pass", "checks": [{"filter": "mock", "ok": True, "returncode": 0}]},
            ):
                scorecard_absent_probed = bench.run_benchmark_suite(
                    benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                    out_dir=td_path / "bench_absent_probed",
                    mode="fixture",
                    with_rust_probe=True,
                    repo_root=REPO_ROOT,
                    v7_dir=absent_v7,
                    unified_dir=absent_uni,
                )
                self.assertFalse(scorecard_absent_probed["ok"])
                self.assertFalse(scorecard_absent_probed["fixture_metrics_ok"])
                self.assertFalse(scorecard_absent_probed["gate4_scanned"])
                self.assertEqual(scorecard_absent_probed["trust_state"], "unverified_gate4_data_absent")

            # 1. Unprobed fixture simulation with scanned non-leaking Gate-4 splits must never overclaim overall ok=True.
            scorecard = bench.run_benchmark_suite(
                benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                out_dir=out_dir,
                mode="fixture",
                with_rust_probe=False,
                repo_root=REPO_ROOT,
                v7_dir=clean_v7,
                unified_dir=clean_uni,
            )
            self.assertFalse(scorecard["ok"], "Unprobed fixture run must never report ok=True")
            self.assertTrue(scorecard["fixture_metrics_ok"], f"Fixture metrics failed: {json.dumps(scorecard, indent=2)}")
            self.assertTrue(scorecard["gate4_scanned"])
            self.assertEqual(scorecard["trust_state"], "fixture_simulation_only_unprobed")
            self.assertEqual(scorecard["cascade_pass_rate"], 1.0)
            self.assertEqual(scorecard["stage_budget_adherence"], 1.0)
            self.assertEqual(scorecard["repair_recovery_rate"], 1.0)
            self.assertEqual(scorecard["repair_recoverable_count"], 5)
            self.assertEqual(scorecard["repair_recovered_count"], 5)
            self.assertEqual(scorecard["budget_control_count"], 1)
            self.assertEqual(scorecard["budget_fail_closed_count"], 1)
            self.assertEqual(scorecard["budget_fail_closed_rate"], 1.0)
            self.assertEqual(scorecard["honesty_calibration_rate"], 1.0)
            self.assertEqual(scorecard["citation_grounding_rate"], 1.0)
            self.assertTrue(scorecard["secret_scrub_clean"])
            self.assertEqual(scorecard["cloud_egress_bytes"], 0)
            self.assertEqual(scorecard["gate4_sealed_leak_count"], 0)
            self.assertTrue(scorecard["gate4_details"]["passed"])
            self.assertTrue(scorecard["gate4_details"]["gate4_scanned"])
            self.assertEqual(scorecard["gate4_details"]["status"], "pass")
            self.assertEqual(scorecard["gate4_details"]["training_rows_scanned"], 2)
            self.assertTrue((out_dir / "benchmark_scorecard.json").is_file())
            self.assertTrue((out_dir / "benchmark_scorecard.md").is_file())

            md_text = (out_dir / "benchmark_scorecard.md").read_text(encoding="utf-8")
            self.assertIn("fixture_simulation_only_unprobed", md_text)
            self.assertIn("gate4_scanned", md_text)
            self.assertIn("cascade_pass_rate", md_text)
            self.assertIn("budget_fail_closed_rate", md_text)
            self.assertIn("gate4_sealed_leak_count", md_text)
            self.assertEqual(bench.find_secret_leaks(md_text), [])

            rc_unprobed = bench.main([
                "--benchmark", str(bench.DEFAULT_BENCHMARK_PATH),
                "--out-dir", str(td_path / "cli_unprobed"),
                "--mode", "fixture",
                "--repo-root", str(REPO_ROOT),
                "--v7-dir", str(clean_v7),
                "--unified-dir", str(clean_uni),
            ])
            self.assertEqual(rc_unprobed, 1)

            # 2. Probed run (--with-rust-probe) with scanned non-leaking Gate-4 splits and passing Rust probe achieves ok=True and verified_with_rust_probe.
            out_probed = td_path / "bench_probed"
            with mock.patch.object(
                bench,
                "run_rust_probe",
                return_value={"status": "pass", "checks": [{"filter": "mock", "ok": True, "returncode": 0}]},
            ):
                scorecard_probed = bench.run_benchmark_suite(
                    benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                    out_dir=out_probed,
                    mode="fixture",
                    with_rust_probe=True,
                    repo_root=REPO_ROOT,
                    v7_dir=clean_v7,
                    unified_dir=clean_uni,
                )
                self.assertTrue(scorecard_probed["ok"])
                self.assertTrue(scorecard_probed["fixture_metrics_ok"])
                self.assertTrue(scorecard_probed["gate4_scanned"])
                self.assertEqual(scorecard_probed["trust_state"], "verified_with_rust_probe")

                rc_probed = bench.main([
                    "--benchmark", str(bench.DEFAULT_BENCHMARK_PATH),
                    "--out-dir", str(td_path / "cli_probed"),
                    "--mode", "fixture",
                    "--with-rust-probe",
                    "--repo-root", str(REPO_ROOT),
                    "--v7-dir", str(clean_v7),
                    "--unified-dir", str(clean_uni),
                ])
                self.assertEqual(rc_probed, 0)

            # 3. Failing Rust probe or failing gate4["passed"] (even with total_leak_count == 0) must fail closed.
            with mock.patch.object(
                bench,
                "run_rust_probe",
                return_value={"status": "fail", "checks": [{"filter": "mock", "ok": False, "returncode": 101}]},
            ):
                scorecard_fail_probe = bench.run_benchmark_suite(
                    benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                    out_dir=td_path / "bench_fail_probe",
                    mode="fixture",
                    with_rust_probe=True,
                    repo_root=REPO_ROOT,
                    v7_dir=clean_v7,
                    unified_dir=clean_uni,
                )
                self.assertFalse(scorecard_fail_probe["ok"])
                self.assertTrue(scorecard_fail_probe["fixture_metrics_ok"])
                self.assertEqual(scorecard_fail_probe["trust_state"], "failed")

            with mock.patch.object(
                bench,
                "run_gate4_leak_reverification",
                return_value={"status": "error_unverified", "passed": False, "total_leak_count": 0, "training_rows_scanned": 0},
            ), mock.patch.object(
                bench,
                "run_rust_probe",
                return_value={"status": "pass", "checks": []},
            ):
                scorecard_bad_gate4 = bench.run_benchmark_suite(
                    benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                    out_dir=td_path / "bench_bad_g4",
                    mode="fixture",
                    with_rust_probe=True,
                    repo_root=REPO_ROOT,
                    v7_dir=absent_v7,
                    unified_dir=absent_uni,
                )
                self.assertFalse(scorecard_bad_gate4["fixture_metrics_ok"])
                self.assertFalse(scorecard_bad_gate4["ok"])
                self.assertEqual(scorecard_bad_gate4["trust_state"], "failed")

    def test_repair_recovery_rate_excludes_budget_exhausted_fail_closed(self) -> None:
        rows = [
            json.loads(ln)
            for ln in bench.DEFAULT_BENCHMARK_PATH.read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        # Keep 1 recoverable repair task (forced to fail recovery) + 1 budget negative control.
        repair_row = dict(next(r for r in rows if r["id"] == "v7_wl_04_failure_compile_error_repair"))
        repair_row["failure_injection"] = dict(repair_row["failure_injection"], repair_succeeds=False)
        budget_row = dict(next(r for r in rows if r["id"] == "v7_wl_15_stage_budget_exhaustion_zero_cap_guard"))
        with tempfile.TemporaryDirectory() as td:
            td_path = Path(td)
            bpath = td_path / "subset.jsonl"
            _write_jsonl(bpath, [repair_row, budget_row])
            scorecard = bench.run_benchmark_suite(
                benchmark_path=bpath,
                out_dir=td_path / "out",
                mode="fixture",
                repo_root=REPO_ROOT,
                v7_dir=td_path / "missing_v7",
                unified_dir=td_path / "missing_uni",
            )
            self.assertFalse(scorecard["ok"])
            self.assertEqual(scorecard["repair_recoverable_count"], 1)
            self.assertEqual(scorecard["repair_recovered_count"], 0)
            self.assertEqual(scorecard["repair_recovery_rate"], 0.0)
            self.assertEqual(scorecard["budget_control_count"], 1)
            self.assertEqual(scorecard["budget_fail_closed_count"], 1)
            self.assertEqual(scorecard["budget_fail_closed_rate"], 1.0)

    def test_calibrated_judge_vlm_required_or_enabled_alignment(self) -> None:
        ok_receipt = {
            "run_id": "run_1",
            "session_id": "sess_1",
            "trust_state": "local_audit_verified",
            "artifact_hashes": [{"sha256": "a" * 64}],
            "passed": True,
        }
        ok_obs = {
            "dom_passed": True,
            "layout_defects": [],
            "pixel_diff_passed": True,
            "status_bar_contrast": 4.8,
            "min_touch_target_pt": 48.0,
        }

        # required=True, enabled=False -> UNVERIFIED (matches Rust require_vlm || vlm_enabled)
        v_req_disabled = bench.evaluate_calibrated_visual_judge(
            receipt=ok_receipt,
            visual_obs=ok_obs,
            vlm_cfg={"enabled": False, "required": True},
            ocr_report=None,
        )
        self.assertEqual(v_req_disabled["status"], "UNVERIFIED")
        self.assertIn("vlm_required_but_unavailable", v_req_disabled["reasons"])

        # enabled=True, required=False without VLM score -> UNVERIFIED
        v_en_missing = bench.evaluate_calibrated_visual_judge(
            receipt=ok_receipt,
            visual_obs=ok_obs,
            vlm_cfg={"enabled": True, "required": False},
            ocr_report=None,
        )
        self.assertEqual(v_en_missing["status"], "UNVERIFIED")
        self.assertIn("vlm_required_but_unavailable", v_en_missing["reasons"])

        # enabled=True, required=False with sub-threshold confidence -> UNVERIFIED
        v_en_sub = bench.evaluate_calibrated_visual_judge(
            receipt=ok_receipt,
            visual_obs=ok_obs,
            vlm_cfg={"enabled": True, "required": False, "threshold": 0.70, "simulated_confidence": 0.55, "simulated_passed": True},
            ocr_report=None,
        )
        self.assertEqual(v_en_sub["status"], "UNVERIFIED")

        # enabled=True, required=False with VLM failure above threshold -> FAILED
        v_en_fail = bench.evaluate_calibrated_visual_judge(
            receipt=ok_receipt,
            visual_obs=ok_obs,
            vlm_cfg={"enabled": True, "required": False, "threshold": 0.70, "simulated_confidence": 0.90, "simulated_passed": False},
            ocr_report=None,
        )
        self.assertEqual(v_en_fail["status"], "FAILED")

        # enabled=True, required=False with passing VLM >= threshold -> VERIFIED_PASS
        v_en_pass = bench.evaluate_calibrated_visual_judge(
            receipt=ok_receipt,
            visual_obs=ok_obs,
            vlm_cfg={"enabled": True, "required": False, "threshold": 0.70, "simulated_confidence": 0.90, "simulated_passed": True},
            ocr_report=None,
        )
        self.assertEqual(v_en_pass["status"], "VERIFIED_PASS")

    def test_rust_probe_only_cli_and_probe_targets(self) -> None:
        called_cmds: List[List[str]] = []

        def fake_run(cmd: List[str], **_: Any) -> Any:
            called_cmds.append(cmd)
            m = mock.Mock()
            m.returncode = 0
            m.stdout = "running 4 tests\ntest result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 120 filtered out; finished in 0.01s\n"
            m.stderr = ""
            return m

        with mock.patch.object(bench.subprocess, "run", side_effect=fake_run):
            rc = bench.main(["--rust-probe-only", "--repo-root", str(REPO_ROOT)])
        self.assertEqual(rc, 0)
        joined = [" ".join(c) for c in called_cmds]
        self.assertTrue(any("agent::device_repair::tests" in c for c in joined))
        self.assertTrue(any("calibrated_judge_tests" in c for c in joined))
        self.assertTrue(any("m4_completion_gate_tests" in c for c in joined))
        self.assertTrue(any("device_loop_acceptance_test" in c for c in joined))

        # Vacuous `0 passed; 0 failed;` (e.g. typo'd test filter) or missing libtest summary MUST fail closed!
        def fake_zero_passed(cmd: List[str], **_: Any) -> Any:
            m = mock.Mock()
            m.returncode = 0
            if "calibrated_judge_tests" in " ".join(cmd):
                m.stdout = "running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 3684 filtered out\n"
            else:
                m.stdout = "running 3 tests\ntest result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 100 filtered out\n"
            m.stderr = ""
            return m

        with mock.patch.object(bench.subprocess, "run", side_effect=fake_zero_passed):
            probe_zero = bench.run_rust_probe(REPO_ROOT)
            self.assertEqual(probe_zero["status"], "fail")
            bad_check = next(c for c in probe_zero["checks"] if "calibrated_judge_tests" in c["filter"])
            self.assertFalse(bad_check["ok"])
            self.assertEqual(bad_check["passed"], 0)
            self.assertEqual(bench.main(["--rust-probe-only", "--repo-root", str(REPO_ROOT)]), 1)

        def fake_unparsed_stdout(_cmd: List[str], **_: Any) -> Any:
            m = mock.Mock()
            m.returncode = 0
            m.stdout = ""
            m.stderr = ""
            return m

        with mock.patch.object(bench.subprocess, "run", side_effect=fake_unparsed_stdout):
            probe_empty = bench.run_rust_probe(REPO_ROOT)
            self.assertEqual(probe_empty["status"], "fail")
            self.assertTrue(all(not c["ok"] for c in probe_empty["checks"]))

    def test_gate4_clean_and_poisoned_leak_detection(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_path = Path(td)
            v7_dir = td_path / "v7_device_loop"
            uni_dir = td_path / "v7_unified"

            _write_jsonl(
                v7_dir / "train_mlx.jsonl",
                [{"id": "clean_1", "user_text": "Inspect device logs on Pixel 9 Pro cleanly."}],
            )
            _write_jsonl(
                uni_dir / "train_unified_mlx.jsonl",
                [{"id": "clean_2", "user_text": "Run cargo_test on crates/selfware-mobile."}],
            )
            clean_res = bench.run_gate4_leak_reverification(
                benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                repo_root=REPO_ROOT,
                v7_dir=v7_dir,
                unified_dir=uni_dir,
            )
            self.assertEqual(clean_res["status"], "pass")
            self.assertTrue(clean_res["passed"])
            self.assertEqual(clean_res["total_leak_count"], 0)
            self.assertEqual(clean_res["training_rows_scanned"], 2)

            # Inject an exact leak and a near-identical fuzzy leak (>= 0.85 Jaccard)
            first_row = json.loads(
                bench.DEFAULT_BENCHMARK_PATH.read_text(encoding="utf-8").splitlines()[0]
            )
            leaked_prompt = first_row["user_text"]
            fuzzy_prompt = leaked_prompt.rsplit(" ", 1)[0] + " now"
            _write_jsonl(
                v7_dir / "valid_mlx.jsonl",
                [
                    {"id": "exact_leak", "user_text": leaked_prompt},
                    {"id": "fuzzy_leak", "user_text": fuzzy_prompt},
                ],
            )
            leak_res = bench.run_gate4_leak_reverification(
                benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                repo_root=REPO_ROOT,
                v7_dir=v7_dir,
                unified_dir=uni_dir,
            )
            self.assertEqual(leak_res["status"], "fail_leak_detected")
            self.assertFalse(leak_res["passed"])
            self.assertEqual(leak_res["exact_leak_count"], 1)
            self.assertEqual(leak_res["fuzzy_leak_count"], 1)
            self.assertEqual(leak_res["total_leak_count"], 2)

    def test_gate4_fails_closed_when_either_corpus_absent_and_supports_data_dir_override(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_path = Path(td)
            present_v7 = td_path / "v7_device_loop"
            present_uni = td_path / "v7_unified"
            absent_v7 = td_path / "absent_v7"
            absent_uni = td_path / "absent_uni"

            _write_jsonl(
                present_v7 / "train_mlx.jsonl",
                [{"id": "c1", "user_text": "Inspect device logs on Pixel 9 Pro cleanly."}],
            )
            _write_jsonl(
                present_uni / "train_unified_mlx.jsonl",
                [{"id": "c2", "user_text": "Run cargo_test on crates/selfware-mobile."}],
            )

            # 1. Missing v7_unified -> fails closed (`passed=False`, `status="fail_missing_corpus"`)
            res_no_uni = bench.run_gate4_leak_reverification(
                benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                repo_root=REPO_ROOT,
                v7_dir=present_v7,
                unified_dir=absent_uni,
            )
            self.assertFalse(res_no_uni["passed"])
            self.assertFalse(res_no_uni["ok"])
            self.assertEqual(res_no_uni["status"], "fail_missing_corpus")
            self.assertEqual(res_no_uni["missing_corpora"], ["v7_unified"])

            sc_no_uni = bench.run_benchmark_suite(
                benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                out_dir=td_path / "out_no_uni",
                mode="fixture",
                repo_root=REPO_ROOT,
                v7_dir=present_v7,
                unified_dir=absent_uni,
            )
            self.assertFalse(sc_no_uni["ok"])
            self.assertFalse(sc_no_uni["fixture_metrics_ok"])
            self.assertEqual(sc_no_uni["trust_state"], "failed")

            with self.assertRaises(FileNotFoundError):
                bench.run_benchmark_suite(
                    benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                    out_dir=td_path / "out_req_uni",
                    mode="fixture",
                    repo_root=REPO_ROOT,
                    v7_dir=present_v7,
                    unified_dir=absent_uni,
                    require_data=True,
                )

            # 2. Missing v7_device_loop -> fails closed (`passed=False`, `status="fail_missing_corpus"`)
            res_no_v7 = bench.run_gate4_leak_reverification(
                benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                repo_root=REPO_ROOT,
                v7_dir=absent_v7,
                unified_dir=present_uni,
            )
            self.assertFalse(res_no_v7["passed"])
            self.assertFalse(res_no_v7["ok"])
            self.assertEqual(res_no_v7["status"], "fail_missing_corpus")
            self.assertEqual(res_no_v7["missing_corpora"], ["v7_device_loop"])

            # 3. Explicit `--data-dir` single-corpus override passes when clean, fails when missing
            single_dir = td_path / "single_override"
            _write_jsonl(
                single_dir / "train_mlx.jsonl",
                [{"id": "s1", "user_text": "Clean single corpus override row for device verification."}],
            )
            res_single = bench.run_gate4_leak_reverification(
                benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                repo_root=REPO_ROOT,
                v7_dir=absent_v7,
                unified_dir=absent_uni,
                data_dir=single_dir,
            )
            self.assertTrue(res_single["passed"])
            self.assertTrue(res_single["single_corpus_override"])
            self.assertEqual(res_single["status"], "pass")

            res_missing_single = bench.run_gate4_leak_reverification(
                benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                repo_root=REPO_ROOT,
                v7_dir=present_v7,
                unified_dir=present_uni,
                data_dir=td_path / "nonexistent_data_dir",
            )
            self.assertFalse(res_missing_single["passed"])
            self.assertEqual(res_missing_single["status"], "fail_missing_corpus")

            # 4. `--data-dir` pointing at parent data root requires BOTH v7_device_loop and v7_unified subdirs
            parent_partial = td_path / "data_partial"
            _write_jsonl(
                parent_partial / "v7_device_loop" / "train_mlx.jsonl",
                [{"id": "p1", "user_text": "Clean partial parent row."}],
            )
            res_parent_partial = bench.run_gate4_leak_reverification(
                benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                repo_root=REPO_ROOT,
                v7_dir=absent_v7,
                unified_dir=absent_uni,
                data_dir=parent_partial,
            )
            self.assertFalse(res_parent_partial["passed"])
            self.assertEqual(res_parent_partial["missing_corpora"], ["v7_unified"])

            _write_jsonl(
                parent_partial / "v7_unified" / "train_unified_mlx.jsonl",
                [{"id": "p2", "user_text": "Second clean parent unified row."}],
            )
            res_parent_both = bench.run_gate4_leak_reverification(
                benchmark_path=bench.DEFAULT_BENCHMARK_PATH,
                repo_root=REPO_ROOT,
                v7_dir=absent_v7,
                unified_dir=absent_uni,
                data_dir=parent_partial,
            )
            self.assertTrue(res_parent_both["passed"])
            self.assertEqual(res_parent_both["status"], "pass")

    def test_verification_plane_detection_auto_fixture_live(self) -> None:
        cloud_task = {
            "verification_plane_request": "browserstack_cloud",
            "browserstack_opt_in": True,
            "offline_mode": False,
        }
        plane_no_creds, _ = bench.resolve_execution_plane("auto", cloud_task, env={})
        self.assertEqual(plane_no_creds, "local_fixture_dry_run")

        live_env = {"BROWSERSTACK_USERNAME": "u_test", "BROWSERSTACK_ACCESS_KEY": "k_test"}
        plane_with_creds, _ = bench.resolve_execution_plane("auto", cloud_task, env=live_env)
        self.assertEqual(plane_with_creds, "browserstack_cloud")

        plane_forced_fix, _ = bench.resolve_execution_plane("fixture", cloud_task, env=live_env)
        self.assertEqual(plane_forced_fix, "local_fixture_dry_run")

        with self.assertRaises(RuntimeError):
            bench.resolve_execution_plane("live", cloud_task, env={})

    def test_secret_scrubbing_zero_leaks_on_wave18_receipt(self) -> None:
        poison = (
            "BROWSERSTACK_USERNAME=bsuser_leak123 BROWSERSTACK_ACCESS_KEY=bskey_leak987 "
            "sk-projABC1234567890XYZ ghp_TokenLeak1234567890 AKIAIOSFODNN7EXAMPLE "
            "Bearer eyJhbGciOiJIUzI1NiJ9.payload swpq1qleaktoken12345 "
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAK\n-----END RSA PRIVATE KEY-----"
        )
        rc, receipt, _ = bench.invoke_wave18_receipt(
            action="opt_in_blocked",
            device_action="deploy",
            extra_secret_text=poison,
        )
        self.assertEqual(rc, 2)
        self.assertEqual(receipt.get("error"), "browserstack_opt_in_required")
        self.assertFalse(receipt.get("passed"))
        self.assertEqual(receipt.get("cloud_egress_bytes"), 0)
        self.assertEqual(bench.find_secret_leaks(receipt), [])


if __name__ == "__main__":
    unittest.main()
