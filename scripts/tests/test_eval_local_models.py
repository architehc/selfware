"""Hermetic unit tests for scripts/eval_local_models.py 4-tier cohort & multi-infra harness."""

from __future__ import annotations

import importlib.util
import json
import os
import tempfile
import unittest
from pathlib import Path
from typing import Any
from unittest import mock


def _load_eval_module():
    script_path = Path(__file__).resolve().parent.parent / "eval_local_models.py"
    spec = importlib.util.spec_from_file_location("eval_local_models", script_path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class TestEvalLocalModelsCohort(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.mod = _load_eval_module()

    def test_memory_gates_cover_all_four_tiers(self) -> None:
        gates = self.mod.COHORT_MEMORY_GATES_MIB
        self.assertLessEqual(gates["tier1_functiongemma"], 600.0)
        self.assertEqual(gates["tier2_lfm3"], 2048.0)
        self.assertEqual(gates["tier3_bonsai_27b"], 8192.0)
        self.assertEqual(gates["tier4_inkling_2_mini"], 12288.0)

    def test_bonsai_and_inkling_server_cmds_sampling_and_swa_env(self) -> None:
        bonsai_cmd = self.mod.build_server_cmd(
            server_bin=Path("/opt/prism/llama-server"),
            model_path=Path("/models/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf"),
            alias="ternary-bonsai-2.5-27b-ptq1",
            ctx_size=32768,
            port=18903,
            tier="tier3_bonsai_27b",
            gpu_layers=99,
        )
        self.assertIn("-np", bonsai_cmd)
        self.assertIn("--min-p", bonsai_cmd)
        self.assertIn("--cache-ram", bonsai_cmd)
        self.assertIn("-ngl", bonsai_cmd)
        self.assertNotIn("--no-swa-full", bonsai_cmd)

        inkling_cmd = self.mod.build_server_cmd(
            server_bin=Path("/opt/llama/llama-server"),
            model_path=Path("/models/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf"),
            alias="inkling-2-mini-gsq-rco-q2k-xl",
            ctx_size=32768,
            port=18904,
            tier="tier4_inkling_2_mini",
            gpu_layers=99,
        )
        self.assertNotIn("--swa-full", inkling_cmd)
        self.assertNotIn("--no-swa-full", inkling_cmd)
        self.assertIn("--cache-ram", inkling_cmd)
        self.assertIn("-ub", inkling_cmd)
        self.assertIn("96", inkling_cmd)
        self.assertIn("--jinja", inkling_cmd)

        with mock.patch.dict(os.environ, {"SELFWARE_API_KEY": "secret-token"}, clear=False):
            ink_env = self.mod.build_server_env("tier4_inkling_2_mini")
            self.assertEqual(ink_env.get("LLAMA_ARG_SWA_FULL"), "0")
            self.assertNotIn("SELFWARE_API_KEY", ink_env)

        # Thinking tiers get >= 2048 max_tokens and temperature=1.0 (never 0.0).
        s_bonsai = self.mod.tier_sampling_params("tier3_bonsai_27b", 32)
        self.assertEqual(s_bonsai["max_tokens"], 2048)
        self.assertEqual(s_bonsai["temperature"], 1.0)
        s_lfm3 = self.mod.tier_sampling_params("tier2_lfm3", 96)
        self.assertEqual(s_lfm3["max_tokens"], 96)
        self.assertEqual(s_lfm3["temperature"], 0.0)

    def test_inkling2_balanced_json_functiongemma_and_bfcl_multi_arg_grading(self) -> None:
        # `<|end_message|>` inside a string argument must NEVER truncate Inkling JSON!
        msg = {
            "content": (
                '<|message_model|><|content_invoke_tool_json|>'
                '{"name":"file_write","args":{"path":"a.txt","content":"hello <|end_message|> world"}}'
                "<|end_message|>"
            )
        }
        name, args = self.mod.parse_tool_call_from_response(msg)
        self.assertEqual(name, "file_write")
        self.assertEqual(args["content"], "hello <|end_message|> world")

        # Non-dict `args` in Inkling or OpenAI tool_calls must be rejected cleanly.
        bad_msg = {
            "content": '<|content_invoke_tool_json|>{"name":"file_read","args":["not_a_dict"]}<|end_message|>'
        }
        self.assertEqual(self.mod.parse_tool_call_from_response(bad_msg), (None, {}))

        # FunctionGemma nested args + `<escape>` strings
        fg_msg = {
            "content": (
                "<start_function_call>call:grep_search{"
                "pattern:<escape>ensure_model<escape>,path:<escape>src/boot<escape>,limit:10"
                "}<end_function_call>"
            )
        }
        fg_name, fg_args = self.mod.parse_tool_call_from_response(fg_msg)
        self.assertEqual(fg_name, "grep_search")
        self.assertEqual(fg_args["pattern"], "ensure_model")
        self.assertEqual(fg_args["path"], "src/boot")
        self.assertEqual(fg_args["limit"], 10)

        # Repeated FunctionGemma calls in a single turn must parse non-greedily (first call intact)
        fg_repeat = {
            "content": (
                "<start_function_call>call:file_read{path:<escape>Cargo.toml<escape>}<end_function_call>"
                "<start_function_call>call:file_read{path:<escape>Cargo.toml<escape>}<end_function_call>"
            )
        }
        r_name, r_args = self.mod.parse_tool_call_from_response(fg_repeat)
        self.assertEqual(r_name, "file_read")
        self.assertEqual(r_args, {"path": "Cargo.toml"})

        # BFCL item 2 (`grep_search`) requires BOTH `pattern` AND `path`!
        grep_item = self.mod.BFCL_PROBLEMS[1]
        self.assertFalse(
            self.mod.grade_bfcl_call(grep_item, "grep_search", {"pattern": "ensure_model"}),
            "missing required second argument `path` must fail BFCL grading",
        )
        self.assertTrue(
            self.mod.grade_bfcl_call(
                grep_item,
                "grep_search",
                {"pattern": "ensure_model", "path": "src/boot"},
            )
        )

    def test_mmlu_gsm8k_and_humaneval_grading_safety(self) -> None:
        # 1. MMLU: never match leading English article `"A "` or `content[:1]` (`"Because"` -> `"B"`).
        self.assertEqual(
            self.mod.extract_mmlu_choice("A reliable stream protocol is TCP, so the answer is B."),
            "B",
        )
        self.assertIsNone(
            self.mod.extract_mmlu_choice("Because UDP is connectionless, I cannot decide.")
        )
        self.assertIsNone(
            self.mod.extract_mmlu_choice("A TCP connection uses a three-way handshake.")
        )
        self.assertEqual(self.mod.extract_mmlu_choice("**C**"), "C")
        self.assertEqual(self.mod.extract_mmlu_choice("D) ARP"), "D")

        # 2. GSM8K: exact integer required (`71.6` must NOT round to `72`!).
        self.assertEqual(self.mod.extract_last_number("48 + 24 = 72\n#### 72"), 72)
        self.assertEqual(self.mod.extract_last_number("#### 1,024.00"), 1024)
        self.assertIsNone(self.mod.extract_last_number("#### 71.6"))
        self.assertIsNone(self.mod.extract_last_number("The approximate value is 71.6"))

        # 3. HumanEval: picks last fence containing `def `, catches timeouts, runs in isolated tempdir.
        multi_fence = (
            "Draft:\n```python\ndef add(x, y):\n    return x - y\n```\n"
            "Fixed:\n```python\ndef add(x, y):\n    return x + y\n```\n"
            "Example:\n```python\nprint(add(2, 3))\n```"
        )
        extracted = self.mod.extract_python_code(multi_fence)
        self.assertIn("return x + y", extracted)
        self.assertTrue(self.mod.run_humaneval_test(extracted, "assert add(2, 3) == 5"))
        # Timeout safety: infinite loop returns False cleanly instead of raising TimeoutExpired!
        self.assertFalse(
            self.mod.run_humaneval_test(
                "def spin():\n    while True:\n        pass\n",
                "spin()",
                timeout=0.25,
            )
        )

    def test_evaluate_model_health_timeout_loop_guard_and_vram_gate(self) -> None:
        # 1. `/health` timeout MUST raise RuntimeError instead of falling through!
        fake_proc = mock.MagicMock()
        fake_proc.poll.return_value = None
        fake_proc.pid = 99999
        with (
            mock.patch.object(self.mod.subprocess, "Popen", return_value=fake_proc),
            mock.patch.object(self.mod, "http_json", side_effect=OSError("connection refused")),
        ):
            with self.assertRaises(RuntimeError) as ctx:
                self.mod.evaluate_model(
                    server_bin=Path("/bin/echo"),
                    model_path=Path("/tmp/fake.gguf"),
                    alias="test-model",
                    ctx_size=8192,
                    port=19999,
                    is_functiongemma=True,
                    health_timeout_secs=0.15,
                )
            self.assertIn("did not become healthy", str(ctx.exception))

        # 2. Tier 1 evaluation enforces memory gate (RSS + VRAM) AND fails degenerate reasoning loops.
        loop_reasoning = " ".join(["Hmm... wait... maybe let me recheck."] * 8)

        def fake_http(url: str, payload: dict[str, Any] | None = None, timeout: float = 90.0) -> dict[str, Any]:
            if url.endswith("/health"):
                return {"status": "ok"}
            return {
                "choices": [
                    {
                        "message": {
                            "reasoning_content": loop_reasoning,
                            "content": "<start_function_call>call:file_read{path:<escape>src/boot/model.rs<escape>}<end_function_call>",
                        }
                    }
                ],
                "timings": {"predicted_per_second": 120.0},
            }

        with (
            mock.patch.object(self.mod.subprocess, "Popen", return_value=fake_proc),
            mock.patch.object(self.mod, "http_json", side_effect=fake_http),
            mock.patch.object(self.mod, "rss_mib", return_value=420.0),
            mock.patch.object(self.mod, "vram_used_mib", return_value=620.0),
        ):
            res = self.mod.evaluate_model(
                server_bin=Path("/bin/echo"),
                model_path=Path("/tmp/functiongemma-270m-it-UD-Q6_K_XL.gguf"),
                alias="functiongemma-270m-it",
                ctx_size=32768,
                port=18901,
                is_functiongemma=True,
                gpu_layers=99,
            )
            self.assertEqual(res["peak_vram_mib"], 620.0)
            self.assertEqual(res["peak_total_memory_mib"], 620.0)
            self.assertFalse(res["memory_gate_passed"], "620 MiB VRAM > 550 MiB Tier 1 gate must fail")
            self.assertEqual(res["degenerate_loops_detected"], len(self.mod.BFCL_PROBLEMS))
            self.assertEqual(res["bfcl_function_calling"]["passed"], 0)

    def test_report_gates_and_hardware_matrix_verification(self) -> None:
        # 1. Missing artifacts -> `not_run`; failed memory gate or 0% accuracy -> `check_eval_report_gates` fails!
        bad_report = {
            "tier1_support_functiongemma_270m": {
                "status": "evaluated",
                "peak_total_memory_mib": 480.0,
                "memory_gate_mib": 550.0,
                "memory_gate_passed": True,
                "bfcl_function_calling": {"accuracy_pct": 0.0},
            },
            "tier2_coding_lfm3_1_7b_gsq": {"status": "not_run", "reason": "missing"},
            "tier3_bonsai_2_5_27b_ptq1": {"status": "not_run", "reason": "missing"},
            "tier4_inkling_2_mini_q2k_xl": {"status": "not_run", "reason": "missing"},
        }
        ok, failures = self.mod.check_eval_report_gates(bad_report)
        self.assertFalse(ok)
        self.assertTrue(any("0%" in f for f in failures))

        # 2. Verify all 8 canonical hardware profiles in `CANONICAL_HARDWARE_PROFILES` and contradiction detector.
        self.assertEqual(len(self.mod.CANONICAL_HARDWARE_PROFILES), 8)

        def consistent_runner(cmd: list[str], sim_json: str) -> dict[str, Any]:
            prof = json.loads(sim_json)
            matching = next(
                e for e in self.mod.CANONICAL_HARDWARE_PROFILES if e["profile"]["cpu_brand"] == prof["cpu_brand"]
            )
            rec = matching["expected_recommended_model"]
            if "probe" in cmd:
                return {
                    "hardware": {**prof, "simulated": True},
                    "preferred_backend": matching["expected_backend"],
                    "recommended_cohort_model_id": rec,
                }
            cohort_ids = [
                "boot-assistant",
                "lfm3-1.7b-gsq-1gb",
                "lfm3-1.7b-gsq-slq",
                "ternary-bonsai-2.5-27b-ptq1",
                "inkling-2-mini-gsq-rco-q2k-xl",
            ]
            rows = [
                {
                    "id": cid,
                    "ready": False if rec == "openrouter-free" else (cid == rec or cid == "boot-assistant"),
                    "ram_ok": False if rec == "openrouter-free" else (cid == rec or cid == "boot-assistant"),
                }
                for cid in cohort_ids
            ]
            return {
                "hardware": {**prof, "simulated": True},
                "recommended_model_id": rec,
                "hardware_explanation": "Verified rationale",
                "next_command": "selfware boot",
                "cohort": rows,
            }

        matrix_ok, matrix_failures = self.mod.run_hardware_matrix_check(
            Path("/usr/local/bin/selfware"), cli_runner=consistent_runner
        )
        self.assertTrue(matrix_ok, f"unexpected failures: {matrix_failures}")

        # Now simulate the old discrete-GPU host-RAM contradiction on 12GB RTX 3060 + 7GB RAM -> MUST fail!
        def contradictory_runner(cmd: list[str], sim_json: str) -> dict[str, Any]:
            res = consistent_runner(cmd, sim_json)
            if "fit" in cmd and res["recommended_model_id"] == "inkling-2-mini-gsq-rco-q2k-xl":
                for row in res["cohort"]:
                    if row["id"] == "inkling-2-mini-gsq-rco-q2k-xl":
                        row["ready"] = False
                        row["ram_ok"] = False
            return res

        bad_ok, bad_failures = self.mod.run_hardware_matrix_check(
            Path("/usr/local/bin/selfware"), cli_runner=contradictory_runner
        )
        self.assertFalse(bad_ok)
        self.assertTrue(any("CONTRADICTION" in f for f in bad_failures))

    def test_main_returns_exit_code_1_when_no_tiers_run(self) -> None:
        with tempfile.TemporaryDirectory() as empty_boot:
            with (
                mock.patch.object(self.mod, "default_boot_dir", return_value=Path(empty_boot)),
                mock.patch.object(self.mod, "__file__", str(Path(empty_boot) / "scripts" / "eval_local_models.py")),
            ):
                rc = self.mod.main([])
                self.assertEqual(rc, 1)
                saved = json.loads(
                    (Path(empty_boot) / "benchmarks" / "local_models_eval_results.json").read_text(encoding="utf-8")
                )
                self.assertEqual(saved["tier3_bonsai_2_5_27b_ptq1"]["status"], "not_run")
                self.assertEqual(saved["tier4_inkling_2_mini_q2k_xl"]["status"], "not_run")


if __name__ == "__main__":
    unittest.main()
