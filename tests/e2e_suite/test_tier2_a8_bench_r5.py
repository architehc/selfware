"""Tier 2 Boundary, Negative & Guardrail Tests — Area A8: Benchmark, Fine-Tuning & Hygiene (F9, F10)."""

from __future__ import annotations

import json
import os
import unittest
from typing import Any, Dict

from tests.e2e_suite.harness import (
    REPO_ROOT,
    IsolatedEnv,
    assert_rss_and_tps_contract,
    e2e_meta,
    make_minimal_gguf_v3,
    resolve_selfware_bin,
    run_python_script,
    run_shell_script,
)


class TestTier2A8BenchR5(unittest.TestCase):
    @e2e_meta(tier=2, feature=("F9", "F10"), area="A8", milestone="M0_BASELINE", test_id="T2-A8-01")
    def test_bench_rejects_symlinked_gguf_and_missing_baseline(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t2_a8_01") as env:
            real_gguf = make_minimal_gguf_v3(env.workdir / "real.gguf")
            sym_gguf = env.workdir / "sym_base.gguf"
            os.symlink(str(real_gguf), str(sym_gguf))

            sym_res = run_python_script(
                "scripts/bench_functiongemma_boot.py",
                [
                    "--dry-run",
                    "--models",
                    f"baseline={sym_gguf}",
                    "--data-dir",
                    str(REPO_ROOT / "data" / "boot_fg"),
                    "--selfware-bin",
                    str(bin_path),
                    "--llama-server-bin",
                    str(bin_path),
                ],
                env=env,
            ).assert_exit(1)
            sym_json = sym_res.json()
            self.assertFalse(sym_json.get("ok"))
            self.assertEqual(sym_json.get("symlinked_models"), [str(sym_gguf)])

            no_base = run_python_script(
                "scripts/bench_functiongemma_boot.py",
                [
                    "--dry-run",
                    "--models",
                    f"sft_q8_0={real_gguf}",
                    "--data-dir",
                    str(REPO_ROOT / "data" / "boot_fg"),
                    "--selfware-bin",
                    str(bin_path),
                    "--llama-server-bin",
                    str(bin_path),
                ],
                env=env,
            ).assert_exit(1)
            no_base_json = no_base.json()
            self.assertFalse(no_base_json.get("ok"))
            self.assertIn("baseline", str(no_base_json.get("error", "")))

    @e2e_meta(tier=2, feature=("F9", "F10"), area="A8", milestone="M0_BASELINE", test_id="T2-A8-02")
    def test_bench_non_regression_rejects_accuracy_or_rss_regression(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t2_a8_02") as env:
            real_gguf = make_minimal_gguf_v3(env.workdir / "base.gguf")
            empty_data = env.workdir / "empty_data"
            empty_data.mkdir(parents=True, exist_ok=True)
            res = run_python_script(
                "scripts/bench_functiongemma_boot.py",
                [
                    "--dry-run",
                    "--models",
                    f"baseline={real_gguf}",
                    "--data-dir",
                    str(empty_data),
                    "--selfware-bin",
                    str(bin_path),
                    "--llama-server-bin",
                    str(bin_path),
                ],
                env=env,
            ).assert_exit(1)
            d = res.json()
            self.assertFalse(d.get("ok"))
            self.assertFalse(d.get("heldout_exists"))
            self.assertFalse(d.get("hammer_ood_exists"))

        bench_path = REPO_ROOT / "benchmarks" / "functiongemma_boot_bench_results.json"
        data: Dict[str, Any] = json.loads(bench_path.read_text(encoding="utf-8"))
        nr = data["non_regression"]
        self.assertTrue(nr["passed"])
        self.assertTrue(nr["memory_gate_passed"])
        self.assertGreater(float(nr["valid_tool_call_delta"]), 0.0)
        self.assertGreaterEqual(float(nr["onboarding_delta"]), 0.0)
        self.assertGreaterEqual(float(nr["boot_chat_delta"]), 0.0)
        self.assertGreaterEqual(float(nr["bfcl_delta_pct"]), 0.0)

    @e2e_meta(tier=2, feature=("F9", "F10"), area="A8", milestone="M0_BASELINE", test_id="T2-A8-03")
    def test_bench_rss_and_tps_invariant_rejects_bad_deltas_and_nans(self) -> None:
        bench_path = REPO_ROOT / "benchmarks" / "functiongemma_boot_bench_results.json"
        data: Dict[str, Any] = json.loads(bench_path.read_text(encoding="utf-8"))
        assert_rss_and_tps_contract(data, max_rss_mib=550.0)
        three_way = data.get("three_way_comparison") or {}
        if isinstance(three_way, dict):
            for forbidden in ("peak_rss_mib", "rss_mib", "max_rss_mib", "avg_decode_tps", "decode_tps", "tok_s"):
                for v in three_way.values():
                    if isinstance(v, dict) and "delta" in json.dumps(v):
                        self.assertNotIn(forbidden, v.get("deltas", {}))

        with IsolatedEnv("t2_a8_03") as env:
            bad_spec = run_python_script(
                "scripts/bench_functiongemma_boot.py",
                ["--dry-run", "--models", "baseline=/nonexistent/missing_model.gguf"],
                env=env,
            ).assert_exit(1)
            self.assertFalse(bad_spec.json().get("ok"))

    @e2e_meta(tier=2, feature=("F9", "F10"), area="A8", milestone="M0_BASELINE", test_id="T2-A8-04")
    def test_train_enforce_promotion_gate_fails_closed_without_kv_or_pass(self) -> None:
        with IsolatedEnv("t2_a8_04") as env:
            help_res = run_python_script("scripts/train_functiongemma_boot.py", ["--help"], env=env).assert_ok()
            self.assertIn("--enforce-promotion-gate", help_res.stdout)
            self.assertIn("--min-kv-probe-pass-rate", help_res.stdout)

            missing_gguf = env.workdir / "does_not_exist.gguf"
            fail_res = run_python_script(
                "scripts/train_functiongemma_boot.py",
                ["--eval-gguf", str(missing_gguf), "--enforce-promotion-gate", "--skip-disk-guard"],
                env=env,
            )
            self.assertNotEqual(fail_res.returncode, 0)

    @e2e_meta(tier=2, feature=("F9", "F10"), area="A8", milestone="M0_BASELINE", test_id="T2-A8-05")
    def test_disk_guard_fails_stop_the_line_on_insufficient_free_disk(self) -> None:
        with IsolatedEnv("t2_a8_05") as env:
            res = run_shell_script(
                "scripts/disk_guard.sh",
                ["check", "--min-free-mb", "999999999", "--proactive-sweep-mb", "0", "--json"],
                env=env,
            ).assert_exit(1)
            data = res.json()
            self.assertFalse(data.get("ok"))

            real_dir = env.workdir / "real_target"
            real_dir.mkdir(parents=True, exist_ok=True)
            sym_dir = env.workdir / "sym_target"
            os.symlink(str(real_dir), str(sym_dir))
            sym_res = run_shell_script(
                "scripts/disk_guard.sh",
                ["sweep", str(sym_dir), "--dry-run"],
                env=env,
            )
            self.assertNotEqual(sym_res.returncode, 0)

    @e2e_meta(tier=2, feature=("F9", "F10"), area="A8", milestone="M0_BASELINE", test_id="T2-A8-06")
    def test_bench_summary_size_under_500kb_and_no_symlink_output(self) -> None:
        bench_path = REPO_ROOT / "benchmarks" / "functiongemma_boot_bench_results.json"
        self.assertTrue(bench_path.is_file())
        self.assertFalse(bench_path.is_symlink())
        self.assertLess(bench_path.stat().st_size, 512000)

        with IsolatedEnv("t2_a8_06") as env:
            real_dir = env.workdir / "real_out"
            real_dir.mkdir(parents=True, exist_ok=True)
            sym_dir = env.workdir / "sym_out"
            os.symlink(str(real_dir), str(sym_dir))
            res = run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(sym_dir), "--selfware-bin", "offline", "--no-verify"],
                env=env,
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertEqual(list(real_dir.iterdir()), [])
