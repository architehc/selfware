import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = REPO_ROOT / "scripts" / "long_horizon_bench.py"

spec = importlib.util.spec_from_file_location("long_horizon_bench", SCRIPT_PATH)
assert spec is not None and spec.loader is not None
lhb = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lhb)


class LongHorizonBenchHarnessTests(unittest.TestCase):
    def test_output_contract_separates_exact_bytes_and_normalized_display(self) -> None:
        exact = lhb.evaluate_output_contract("SELFWARE_BENCH_OK\n", "SELFWARE_BENCH_OK")
        self.assertTrue(exact["exact_bytes_match"])
        self.assertTrue(exact["normalized_display_match"])
        self.assertIsNone(exact["prohibited_framing"])

        # Whitespace-padded answer matches normalized display but NOT exact bytes.
        padded = lhb.evaluate_output_contract("  SELFWARE_BENCH_OK  ", "SELFWARE_BENCH_OK")
        self.assertFalse(padded["exact_bytes_match"])
        self.assertTrue(padded["normalized_display_match"])

        # Markdown fences and `<file> exact contents:` headers fail both.
        for framed in (
            "```\nSELFWARE_BENCH_OK\n```",
            "deep-read-only-fixture.txt exact contents:\n\nSELFWARE_BENCH_OK",
            "Here is the exact output: SELFWARE_BENCH_OK",
        ):
            res = lhb.evaluate_output_contract(framed, "SELFWARE_BENCH_OK")
            self.assertFalse(res["exact_bytes_match"], framed)
            self.assertFalse(res["normalized_display_match"], framed)
            self.assertIsNotNone(res["prohibited_framing"], framed)

    def test_varied_cycles_and_stratified_long_context_are_non_identical(self) -> None:
        c0 = lhb.generate_varied_direct_cases(0)
        c1 = lhb.generate_varied_direct_cases(1)
        self.assertNotEqual(c0[1]["expected_exact"], c1[1]["expected_exact"])
        self.assertNotEqual(c0[2]["expected_exact"], c1[2]["expected_exact"])

        lc = lhb.generate_stratified_long_context_cases()
        self.assertEqual(len(lc), 9)  # {100, 300, 600} x {10%, 50%, 90%}
        strata = {(c["stratum"]["rows"], c["stratum"]["depth"]) for c in lc}
        self.assertEqual(len(strata), 9)

    def test_agent_receipt_rejects_silent_model_substitution_and_zero_turn_abort(self) -> None:
        # 1. Silent fallback from Bonsai to FunctionGemma -> `failed_model_substitution`
        sub_stdout = json.dumps(
            {
                "exit_status": 0,
                "model": "functiongemma-270m-it",
                "requested_model": "Ternary-Bonsai-2.5-27B",
                "actual_model": "functiongemma-270m-it",
                "num_turns": 2,
                "requested_model_turns_completed": 0,
                "backend_changes": [{"reason": "mid_run_planning_connectivity_loss"}],
                "answer": "SELFWARE_BENCH_OK",
            }
        )
        r_sub = lhb.classify_agent_receipt(
            requested_model="Ternary-Bonsai-2.5-27B",
            expected_gguf_sha256="deadbeef",
            compute_backend="nvidia-cuda",
            cuda_device_ordinal=0,
            process_exit_code=0,
            timed_out=False,
            raw_stdout=sub_stdout,
            expected_exact="SELFWARE_BENCH_OK",
        )
        self.assertEqual(r_sub["harness_status"], "ok")
        self.assertEqual(r_sub["task_outcome"], "failed_model_substitution")

        # 2. Zero completed turns on original model -> `integration_aborted_not_model_eval`
        zero_turn_stdout = json.dumps(
            {
                "exit_status": 1,
                "model": "Ternary-Bonsai-2.5-27B",
                "requested_model": "Ternary-Bonsai-2.5-27B",
                "actual_model": "Ternary-Bonsai-2.5-27B",
                "num_turns": 0,
                "requested_model_turns_completed": 0,
                "eval_validity": "integration_aborted_not_model_eval",
                "execution_failure_category": "slow_prefill",
            }
        )
        r_zero = lhb.classify_agent_receipt(
            requested_model="Ternary-Bonsai-2.5-27B",
            expected_gguf_sha256="deadbeef",
            compute_backend="nvidia-cuda",
            cuda_device_ordinal=0,
            process_exit_code=1,
            timed_out=False,
            raw_stdout=zero_turn_stdout,
        )
        self.assertEqual(r_zero["task_outcome"], "integration_aborted_not_model_eval")
        self.assertEqual(r_zero["execution_failure_category"], "slow_prefill")

        # 3. Partial timeout with reconciled mutation receipts -> `partial_reconciled_timeout`
        partial_stdout = json.dumps(
            {
                "exit_status": 1,
                "model": "LFM3 Omni 2B Looped Latent v2.1",
                "requested_model": "LFM3 Omni 2B Looped Latent v2.1",
                "actual_model": "LFM3 Omni 2B Looped Latent v2.1",
                "num_turns": 3,
                "requested_model_turns_completed": 2,
                "eval_validity": "valid_model_eval",
                "execution_failure_category": "generation_timeout",
                "checkpoint_filesystem_reconciled": True,
                "mutation_receipts": [{"path": "calculator.py", "readback_verified": True}],
            }
        )
        r_part = lhb.classify_agent_receipt(
            requested_model="LFM3 Omni 2B Looped Latent v2.1",
            expected_gguf_sha256="cafebabe",
            compute_backend="cpu-simd",
            cuda_device_ordinal=None,
            process_exit_code=1,
            timed_out=False,
            raw_stdout=partial_stdout,
        )
        self.assertEqual(r_part["task_outcome"], "partial_reconciled_timeout")

    def test_multifile_fixture_and_holdout_oracle(self) -> None:
        with tempfile.TemporaryDirectory() as ws_tmp, tempfile.TemporaryDirectory() as ho_tmp:
            ws = Path(ws_tmp)
            ho = Path(ho_tmp)
            spec_info = lhb.build_multifile_edit_fixture(ws, ho)
            # Before edit, holdout oracle MUST fail.
            pre = subprocess.run(
                [sys.executable, spec_info["oracle_script"]],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(pre.returncode, 0)

            # Apply the two surgical fixes and verify holdout oracle passes.
            (ws / "billing" / "discount.py").write_text(
                "def discount_basis_points() -> int:\n    return 500\n",
                encoding="utf-8",
            )
            (ws / "billing" / "checkout.py").write_text(
                "from .discount import discount_basis_points\n\n"
                "def final_total_cents(subtotal_cents: int, tax_cents: int) -> int:\n"
                "    bps = discount_basis_points()\n"
                "    discounted = subtotal_cents - (subtotal_cents * bps) // 10_000\n"
                "    return discounted + tax_cents\n",
                encoding="utf-8",
            )
            post = subprocess.run(
                [sys.executable, spec_info["oracle_script"]],
                capture_output=True,
                text=True,
            )
            self.assertEqual(post.returncode, 0, post.stderr)

    def test_github_workflow_inline_python_snippets_parse_without_indentation_errors(self) -> None:
        import ast
        import re

        wf_dir = REPO_ROOT / ".github" / "workflows"
        checked = 0
        for yml in sorted(wf_dir.glob("*.yml")):
            lines = yml.read_text(encoding="utf-8").splitlines()
            i = 0
            while i < len(lines):
                m_run = re.match(r"^(\s*)run:\s*\|[-+]?\s*$", lines[i])
                if not m_run:
                    i += 1
                    continue
                key_indent = len(m_run.group(1))
                i += 1
                block_lines: list[str] = []
                base_indent = None
                while i < len(lines):
                    raw = lines[i]
                    if raw.strip() == "":
                        block_lines.append("")
                        i += 1
                        continue
                    cur_indent = len(raw) - len(raw.lstrip(" "))
                    if cur_indent <= key_indent:
                        break
                    if base_indent is None:
                        base_indent = cur_indent
                    block_lines.append(raw[base_indent:] if len(raw) >= base_indent else "")
                    i += 1
                script = "\n".join(block_lines)
                # 1. Check multi-line `python3 -c '...'` snippets
                for m_c in re.finditer(r"python3?\s+-c\s+'([^']+)'", script, re.DOTALL):
                    code = re.sub(r"\$\{\{[^}]+\}\}", "0", m_c.group(1))
                    ast.parse(code, filename=f"{yml.name}:python-c")
                    checked += 1
                # 2. Check `python3 ... <<'PY' ... PY` heredocs
                for m_hd in re.finditer(
                    r"python3?[^\n]*<<'?(PY|PYTHON)'?\n(.*?)\n\1(?:\n|$)",
                    script,
                    re.DOTALL,
                ):
                    code = re.sub(r"\$\{\{[^}]+\}\}", "0", m_hd.group(2))
                    ast.parse(code, filename=f"{yml.name}:heredoc")
                    checked += 1
        self.assertGreaterEqual(checked, 8)

    def test_macos26_concurrency_slot_is_ref_and_sha_scoped_across_workflows(self) -> None:
        ci_text = (REPO_ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        mob_text = (REPO_ROOT / ".github" / "workflows" / "mobile-ci.yml").read_text(encoding="utf-8")
        expected_slot = "group: macos26-slot-${{ github.ref }}-${{ github.sha }}"
        unscoped_slot = "group: macos26-slot-${{ github.sha }}"
        self.assertIn(expected_slot, ci_text)
        self.assertIn(expected_slot, mob_text)
        self.assertNotIn(unscoped_slot, ci_text)
        self.assertNotIn(unscoped_slot, mob_text)


if __name__ == "__main__":
    unittest.main()
