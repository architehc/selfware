"""Tier 1 Happy-Path Tests — Area A8: Benchmark, Fine-Tuning & Before/After Eval (F9, F10)."""

from __future__ import annotations

import ast
import json
import re
import unittest
from pathlib import Path
from typing import Any, Dict

from tests.e2e_suite.harness import (
    REPO_ROOT,
    IsolatedEnv,
    assert_frozen_boot_fg_intact,
    assert_rss_and_tps_contract,
    check_python_stdlib_only_ast,
    e2e_meta,
    make_minimal_gguf_v3,
    resolve_selfware_bin,
    run_python_script,
    run_shell_script,
)


class TestTier1A8BenchR5(unittest.TestCase):
    @e2e_meta(tier=1, feature=("F9", "F10"), area="A8", milestone="M0_BASELINE", test_id="T1-A8-01")
    def test_bare_python_bench_and_train_imports_and_help(self) -> None:
        for script_rel in (
            "scripts/bench_functiongemma_boot.py",
            "scripts/train_functiongemma_boot.py",
            "scripts/eval_local_models.py",
        ):
            violations = check_python_stdlib_only_ast(REPO_ROOT / script_rel)
            self.assertEqual(violations, [], f"Stdlib-only AST violation in {script_rel}: {violations}")

        with IsolatedEnv("t1_a8_01") as env:
            b_help = run_python_script("scripts/bench_functiongemma_boot.py", ["--help"], env=env).assert_ok()
            self.assertIn("--dry-run", b_help.stdout)
            t_help = run_python_script("scripts/train_functiongemma_boot.py", ["--help"], env=env).assert_ok()
            self.assertIn("--reverse-data-dir", t_help.stdout)
            e_help = run_python_script("scripts/eval_local_models.py", ["--help"], env=env).assert_ok()
            self.assertIn("--hardware-matrix-check", e_help.stdout)

    @e2e_meta(tier=1, feature=("F9", "F10"), area="A8", milestone="M0_BASELINE", test_id="T1-A8-02")
    def test_disk_guard_status_and_check_json(self) -> None:
        with IsolatedEnv("t1_a8_02") as env:
            st = run_shell_script("scripts/disk_guard.sh", ["status", "--json"], env=env).assert_ok().json()
            self.assertIn("free_disk_mb", st)
            self.assertGreater(int(st["free_disk_mb"]), 0)

            chk = run_shell_script(
                "scripts/disk_guard.sh",
                ["check", "--min-free-mb", "1024", "--proactive-sweep-mb", "0", "--json"],
                env=env,
            ).assert_ok().json()
            self.assertTrue(chk.get("ok"))
            self.assertGreaterEqual(int(chk["free_disk_mb"]), 1024)

    @e2e_meta(tier=1, feature=("F9", "F10"), area="A8", milestone="M0_BASELINE", test_id="T1-A8-03")
    def test_eval_local_models_hardware_matrix_check(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t1_a8_03") as env:
            res = run_python_script(
                "scripts/eval_local_models.py",
                ["--hardware-matrix-check", str(bin_path)],
                env=env,
                timeout_s=60.0,
            ).assert_ok()
            self.assertIn("8 canonical hardware profiles", res.stdout)

    @e2e_meta(tier=1, feature=("F9", "F10"), area="A8", milestone="M0_BASELINE", test_id="T1-A8-04")
    def test_bench_dry_run_validates_inputs(self) -> None:
        assert_frozen_boot_fg_intact()
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t1_a8_04") as env:
            base_gguf = make_minimal_gguf_v3(env.workdir / "baseline.gguf", name="fg-baseline")
            ft_gguf = make_minimal_gguf_v3(env.workdir / "rlvr_q8_0.gguf", name="fg-ft")
            res = run_python_script(
                "scripts/bench_functiongemma_boot.py",
                [
                    "--dry-run",
                    "--models",
                    f"baseline={base_gguf},rlvr_q8_0={ft_gguf}",
                    "--data-dir",
                    str(REPO_ROOT / "data" / "boot_fg"),
                    "--selfware-bin",
                    str(bin_path),
                    "--llama-server-bin",
                    str(bin_path),
                    "--output",
                    str(env.workdir / "bench_out.json"),
                ],
                env=env,
            ).assert_ok()
            data = res.json()
            self.assertTrue(data.get("dry_run"))
            self.assertTrue(data.get("ok"))
            self.assertEqual(data.get("missing_models"), [])
            self.assertEqual(data.get("symlinked_models"), [])
            self.assertTrue(data.get("heldout_exists"))
            self.assertTrue(data.get("hammer_ood_exists"))

    @e2e_meta(tier=1, feature=("F9", "F10"), area="A8", milestone="M6", test_id="T1-A8-05")
    def test_train_sft_accepts_reverse_data_dir_and_mixes(self) -> None:
        train_script = REPO_ROOT / "scripts" / "train_functiongemma_boot.py"
        tree = ast.parse(train_script.read_text(encoding="utf-8"), filename=str(train_script))

        run_sft_node = next(
            (n for n in tree.body if isinstance(n, ast.FunctionDef) and n.name == "run_sft"),
            None,
        )
        self.assertIsNotNone(run_sft_node, "run_sft function missing")
        assert run_sft_node is not None
        sft_arg_names = (
            [a.arg for a in run_sft_node.args.args]
            + [a.arg for a in run_sft_node.args.kwonlyargs]
        )
        self.assertIn("reverse_data_dir", sft_arg_names, "run_sft must accept reverse_data_dir parameter")

        main_node = next(
            (n for n in tree.body if isinstance(n, ast.FunctionDef) and n.name == "main"),
            None,
        )
        self.assertIsNotNone(main_node, "main function missing")
        assert main_node is not None
        sft_calls = [
            node
            for node in ast.walk(main_node)
            if isinstance(node, ast.Call)
            and isinstance(node.func, ast.Name)
            and node.func.id == "run_sft"
        ]
        self.assertGreater(len(sft_calls), 0, "main() must call run_sft")
        self.assertTrue(
            any(any(kw.arg == "reverse_data_dir" for kw in c.keywords) for c in sft_calls),
            "main() must forward --reverse-data-dir to run_sft",
        )

    @e2e_meta(tier=1, feature=("F9", "F10"), area="A8", milestone="M6", test_id="T1-A8-06")
    def test_bench_results_report_r1_r4_and_non_regression_before_after(self) -> None:
        bench_path = REPO_ROOT / "benchmarks" / "functiongemma_boot_bench_results.json"
        self.assertTrue(bench_path.is_file(), f"Missing {bench_path}")
        raw_bytes = bench_path.read_bytes()
        self.assertLess(len(raw_bytes), 512000, "Benchmark JSON exceeds 500 KB pre-commit limit")
        data: Dict[str, Any] = json.loads(raw_bytes.decode("utf-8"))
        with IsolatedEnv("t1_a8_06") as env:
            if "promotion_gate" not in data:
                eval_out = env.workdir / "evaluated_bench_results.json"
                eval_res = run_python_script(
                    "scripts/bench_functiongemma_boot.py",
                    [
                        "--evaluate-report",
                        str(bench_path),
                        "--min-kv-probe-pass-rate",
                        "0.75",
                        "--output",
                        str(eval_out),
                    ],
                    env=env,
                )
                # Historical on-disk v5 report predates native <=4-bit GSQ-RCO kv_contract_verified=True,
                # so --evaluate-report enriches R1-R4 slices + non_regression and fails promotion closed (rc=1).
                self.assertIn(
                    eval_res.returncode,
                    (0, 1),
                    f"Unexpected --evaluate-report failure:\nstdout={eval_res.stdout}\nstderr={eval_res.stderr}",
                )
                self.assertTrue(eval_out.is_file(), "Expected evaluated_bench_results.json output")
                eval_bytes = eval_out.read_bytes()
                self.assertLess(len(eval_bytes), 512000, "Benchmark JSON exceeds 500 KB pre-commit limit")
                data = json.loads(eval_bytes.decode("utf-8"))

            assert_rss_and_tps_contract(data)
            self.assertIn("baseline", data)
            self.assertIn("finetuned", data)
            nr = data.get("non_regression", {})
            self.assertGreater(float(nr.get("valid_tool_call_delta", 0.0)), 0.0)
            self.assertGreater(float(nr.get("onboarding_delta", 0.0)), 0.0)
            self.assertGreaterEqual(float(nr.get("boot_chat_delta", 0.0)), 0.0)
            self.assertTrue(nr.get("memory_gate_passed"), nr)

            promo = data.get("promotion_gate")
            self.assertIsInstance(promo, dict, "M6 benchmark report must include promotion_gate")
            assert isinstance(promo, dict)
            self.assertGreater(float(promo.get("heldout_pass_rate", 0.0)), 0.80, promo)
            self.assertTrue(promo.get("hammer_ood_non_regression_passed"), promo)
            ft_obj = data.get("finetuned", {})
            if ft_obj.get("kv_contract_verified") is True:
                self.assertTrue(nr.get("passed"), f"non_regression failed: {nr}")
                self.assertTrue(promo.get("heldout_non_regression_passed"), promo)
                self.assertTrue(promo.get("promoted"), f"GSQ-verified report must promote: {promo}")
            else:
                self.assertFalse(nr.get("passed"), nr)
                self.assertFalse(nr.get("compressed_kv_gate_passed", True), nr)
                self.assertFalse(
                    promo.get("promoted"),
                    f"Pre-GSQ report without kv_contract_verified=True must fail promotion closed: {promo}",
                )
                self.assertIn(
                    "kv_contract_verified",
                    " ".join(str(r) for r in promo.get("reasons", [])),
                    promo,
                )

            blob = json.dumps(data).lower()
            for tok in ("r1", "r2", "r3", "r4"):
                self.assertIsNotNone(
                    re.search(rf"\b{tok}(?:_|\b)", blob),
                    f"M6 benchmark report missing {tok} held-out evaluation slice",
                )

            # Verify positive GSQ-RCO-certified promotion contract end-to-end via --evaluate-report.
            gsq_src_data: Dict[str, Any] = json.loads(json.dumps(data))
            gsq_src_data.pop("promotion_gate", None)
            primary_ft = str(gsq_src_data.get("primary_finetuned") or "rlvr_q8_0")
            targets = [gsq_src_data.get("finetuned")]
            if isinstance(gsq_src_data.get("variants"), dict) and primary_ft in gsq_src_data["variants"]:
                targets.append(gsq_src_data["variants"][primary_ft])
            for target in targets:
                if isinstance(target, dict):
                    target["kv_contract_verified"] = True
                    target["kv_backend_contract"] = "gsq_q4_0"
                    target["backend"] = "selfware-rust-native"
                    nkm = target.setdefault("native_kv_matrix", {})
                    probes = nkm.setdefault("kv_tool_accuracy_probes", {})
                    if isinstance(probes, dict):
                        probes["GsqQ4_0"] = {
                            "requested_kv": "gsq_q4_0",
                            "actual_kv_precision": "gsq_q4_0",
                            "probe_passed": 4,
                            "probe_total": 4,
                            "accuracy": 1.0,
                            "decode_tps": 135.0,
                            "peak_rss_mib": 100.0,
                        }
            gsq_src_path = env.workdir / "gsq_verified_bench_input.json"
            gsq_out_path = env.workdir / "gsq_verified_bench_evaluated.json"
            gsq_src_path.write_text(json.dumps(gsq_src_data, indent=2), encoding="utf-8")
            run_python_script(
                "scripts/bench_functiongemma_boot.py",
                [
                    "--evaluate-report",
                    str(gsq_src_path),
                    "--min-kv-probe-pass-rate",
                    "0.75",
                    "--output",
                    str(gsq_out_path),
                ],
                env=env,
            ).assert_ok("GSQ-RCO kv_contract_verified=True report must pass --evaluate-report")
            gsq_eval = json.loads(gsq_out_path.read_text(encoding="utf-8"))
            assert_rss_and_tps_contract(gsq_eval)
            self.assertTrue(gsq_eval["non_regression"]["passed"], gsq_eval["non_regression"])
            self.assertTrue(gsq_eval["promotion_gate"]["promoted"], gsq_eval["promotion_gate"])
            self.assertTrue(gsq_eval["promotion_gate"]["kv_gate_passed"], gsq_eval["promotion_gate"])
