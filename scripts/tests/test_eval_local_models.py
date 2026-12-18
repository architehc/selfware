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

        # Repeated FunctionGemma calls in a single turn must parse left-to-right without swallowing later calls!
        fg_multi = {
            "content": (
                "<start_function_call>call:file_read{path:<escape>Cargo.toml<escape>}<end_function_call>"
                "<start_function_call>call:file_read{path:<escape>src/lib.rs<escape>}<end_function_call>"
            )
        }
        all_fg = self.mod.parse_all_functiongemma_calls(fg_multi["content"])
        self.assertEqual(
            all_fg,
            [("file_read", {"path": "Cargo.toml"}), ("file_read", {"path": "src/lib.rs"})],
        )
        r_name, r_args = self.mod.parse_tool_call_from_response(fg_multi)
        self.assertEqual(r_name, "file_read")
        self.assertEqual(r_args, {"path": "Cargo.toml"})

        # Bare `call:...<end_function_call>` (optional start tag), `<escape>` containing `}<end_function_call>`,
        # and unescaped path / URL / colon values (`left-06#5`).
        fg_edge = (
            "call:file_write{path:src/boot/model.rs,content:<escape>fn x() { }<end_function_call><escape>}<end_function_call>\n"
            "<start_function_call>call:check_endpoint{endpoint:http://127.0.0.1:8787/v1,timeout:5}<end_function_call>"
        )
        parsed_edges = self.mod.parse_all_functiongemma_calls(fg_edge)
        self.assertEqual(
            parsed_edges,
            [
                (
                    "file_write",
                    {"path": "src/boot/model.rs", "content": "fn x() { }<end_function_call>"},
                ),
                (
                    "check_endpoint",
                    {"endpoint": "http://127.0.0.1:8787/v1", "timeout": 5},
                ),
            ],
        )

        # Malformed `tool_calls` entry must continue to valid sibling entries and fall through to `content` (`left-06#6`).
        msg_second_tc_valid = {
            "tool_calls": [
                {"function": {"name": "broken_call", "arguments": "{not-valid-json"}},
                {"function": {"name": "file_read", "arguments": '{"path":"src/main.rs"}'}},
            ],
            "content": "",
        }
        self.assertEqual(
            self.mod.parse_tool_call_from_response(msg_second_tc_valid),
            ("file_read", {"path": "src/main.rs"}),
        )

        msg_fallthrough_inkling = {
            "tool_calls": [{"function": {"name": "file_read", "arguments": '["not_an_object"]'}}],
            "content": '<|content_invoke_tool_json|>{"name":"git_status","args":{"repo_path":"/Users/dev/selfware"}}<|end_message|>',
        }
        self.assertEqual(
            self.mod.parse_tool_call_from_response(msg_fallthrough_inkling),
            ("git_status", {"repo_path": "/Users/dev/selfware"}),
        )

        msg_fallthrough_fg = {
            "tool_calls": [{"function": {"name": "check_endpoint", "arguments": "{truncated"}}],
            "content": "call:check_endpoint{endpoint:http://127.0.0.1:8787/v1}<end_function_call>",
        }
        self.assertEqual(
            self.mod.parse_tool_call_from_response(msg_fallthrough_fg),
            ("check_endpoint", {"endpoint": "http://127.0.0.1:8787/v1"}),
        )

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
        self.assertFalse(
            self.mod.grade_bfcl_call(
                grep_item,
                "grep_search",
                {"pattern": "ensure_model", "path": "src/boot", "unexpected": "smuggled"},
            ),
            "unexpected extra keys in fn_args must fail BFCL grading",
        )
        self.assertFalse(
            self.mod.grade_bfcl_call({"expected_name": "git_status"}, "git_status", {}),
            "omitted expected_args without explicit opt-in must fail closed",
        )
        self.assertTrue(
            self.mod.grade_bfcl_call(
                {"expected_name": "git_status", "allow_empty_args": True},
                "git_status",
                {},
            )
        )
        self.assertFalse(
            self.mod.grade_bfcl_call(
                {"expected_name": "git_status", "allow_empty_args": True},
                "git_status",
                {"extra": 1},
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
            mock.patch.object(self.mod, "is_unified_memory_host", return_value=False),
            mock.patch.object(self.mod, "rss_mib", return_value=420.0),
            mock.patch.object(self.mod, "vram_used_mib", return_value=(620.0, True)),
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
            self.assertTrue(res["vram_measured"])
            self.assertEqual(res["peak_vram_mib"], 620.0)
            self.assertEqual(res["peak_total_memory_mib"], 1040.0)
            self.assertFalse(res["memory_gate_passed"], "420 MiB RSS + 620 MiB VRAM = 1040 MiB > 550 MiB Tier 1 gate must fail")
            self.assertEqual(res["degenerate_loops_detected"], len(self.mod.BFCL_PROBLEMS))
            self.assertEqual(res["bfcl_function_calling"]["passed"], 0)

        # Both-sides-under-gate sum check (400 MiB RSS + 400 MiB discrete VRAM = 800 MiB > 550 MiB gate)
        both_under_but_sum_over = self.mod._build_memory_gate_status(
            idle_rss=300.0,
            peak_rss=400.0,
            peak_vram=400.0,
            vram_measured=True,
            unified_mem=False,
            gpu_layers=99,
            gate_mib=550.0,
        )
        self.assertEqual(both_under_but_sum_over["peak_total_memory_mib"], 800.0)
        self.assertFalse(both_under_but_sum_over["memory_gate_passed"])

        # Non-unified host with unmeasured RSS (`peak_rss <= 0.0`, `gpu_layers=0`) MUST fail closed!
        cpu_unmeasured_rss = self.mod._build_memory_gate_status(
            idle_rss=0.0,
            peak_rss=0.0,
            peak_vram=0.0,
            vram_measured=True,
            unified_mem=False,
            gpu_layers=0,
            gate_mib=550.0,
        )
        self.assertFalse(cpu_unmeasured_rss["memory_gate_passed"])
        self.assertEqual(cpu_unmeasured_rss["gate_failure_reason"], "rss_unmeasured")

        # 3. `left-06#7`: Non-unified host with `gpu_layers > 0` and unmeasured VRAM `(0.0, False)` MUST fail closed!
        def clean_http(url: str, payload: dict[str, Any] | None = None, timeout: float = 90.0) -> dict[str, Any]:
            if url.endswith("/health"):
                return {"status": "ok"}
            return {
                "choices": [
                    {
                        "message": {
                            "content": "<start_function_call>call:file_read{path:src/boot/model.rs}<end_function_call>",
                        }
                    }
                ],
                "timings": {"predicted_per_second": 150.0},
            }

        with (
            mock.patch.object(self.mod.subprocess, "Popen", return_value=fake_proc),
            mock.patch.object(self.mod, "http_json", side_effect=clean_http),
            mock.patch.object(self.mod, "is_unified_memory_host", return_value=False),
            mock.patch.object(self.mod, "rss_mib", return_value=310.0),
            mock.patch.object(self.mod, "vram_used_mib", return_value=(0.0, False)),
        ):
            unmeasured_res = self.mod.evaluate_model(
                server_bin=Path("/bin/echo"),
                model_path=Path("/tmp/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf"),
                alias="ternary-bonsai-2.5-27b-ptq1",
                ctx_size=32768,
                port=18903,
                is_functiongemma=True,
                tier="tier3_bonsai_27b",
                gpu_layers=99,
            )
            self.assertFalse(unmeasured_res["vram_measured"])
            self.assertIsNone(unmeasured_res["peak_vram_mib"])
            self.assertFalse(unmeasured_res["memory_gate_passed"])
            self.assertEqual(unmeasured_res["gate_failure_reason"], "vram_unmeasured_with_gpu_offload")

        # 4. Direct `vram_used_mib` unit checks: missing `nvidia-smi`, per-PID compute-apps isolation, and Apple unified.
        with (
            mock.patch.object(self.mod, "is_unified_memory_host", return_value=False),
            mock.patch.object(self.mod.shutil, "which", return_value=None),
        ):
            self.assertEqual(self.mod.vram_used_mib(gpu_layers=99, pid=4242), (0.0, False))
            self.assertEqual(self.mod.vram_used_mib(gpu_layers=0, pid=4242), (0.0, True))

        with (
            mock.patch.object(self.mod, "is_unified_memory_host", return_value=False),
            mock.patch.object(self.mod.shutil, "which", return_value="/usr/bin/nvidia-smi"),
            mock.patch.object(
                self.mod.subprocess,
                "check_output",
                return_value="9999, 4096\n4242, 7120\n",
            ),
        ):
            self.assertEqual(self.mod.vram_used_mib(gpu_layers=99, pid=4242), (7120.0, True))

        with mock.patch.object(self.mod, "is_unified_memory_host", return_value=True):
            self.assertEqual(self.mod.vram_used_mib(gpu_layers=99, pid=4242), (0.0, True))

    def test_report_gates_and_hardware_matrix_verification(self) -> None:
        # 1. Missing artifacts -> `not_run`; failed memory gate or 0% accuracy -> `check_eval_report_gates` fails!
        bad_report = {
            "tier1_support_functiongemma_270m": {
                "status": "evaluated",
                "peak_rss_mib": 480.0,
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

        # Forged zero/unmeasured RSS on a non-unified CPU host MUST fail `check_eval_report_gates` with `rss_unmeasured`!
        forged_zero_rss = {
            "tier1_support_functiongemma_270m": {
                "status": "evaluated",
                "gpu_layers": 0,
                "vram_unified_with_rss": False,
                "vram_measured": True,
                "peak_vram_mib": 0.0,
                "peak_rss_mib": 0.0,
                "peak_total_memory_mib": 0.0,
                "memory_gate_mib": 550.0,
                "memory_gate_passed": True,
                "gate_failure_reason": None,
                "bfcl_function_calling": {"accuracy_pct": 100.0},
            },
            "tier2_coding_lfm3_1_7b_gsq": {"status": "not_run"},
            "tier3_bonsai_2_5_27b_ptq1": {"status": "not_run"},
            "tier4_inkling_2_mini_q2k_xl": {"status": "not_run"},
        }
        ok_rss, rss_failures = self.mod.check_eval_report_gates(forged_zero_rss)
        self.assertFalse(ok_rss)
        self.assertTrue(any("rss_unmeasured" in f for f in rss_failures), rss_failures)

        # Unmeasured GPU VRAM (`gpu_layers=99`, `vram_measured=False` or `peak_vram_mib=0.0` on non-unified host)
        # MUST fail `check_eval_report_gates` with `vram_unmeasured_with_gpu_offload`!
        unmeasured_gpu_report = {
            "tier1_support_functiongemma_270m": {"status": "not_run"},
            "tier2_coding_lfm3_1_7b_gsq": {"status": "not_run"},
            "tier3_bonsai_2_5_27b_ptq1": {
                "status": "evaluated",
                "gpu_layers": 99,
                "vram_unified_with_rss": False,
                "vram_measured": False,
                "peak_vram_mib": None,
                "peak_rss_mib": 512.0,
                "peak_total_memory_mib": 512.0,
                "memory_gate_mib": 8192.0,
                "memory_gate_passed": False,
                "gate_failure_reason": "vram_unmeasured_with_gpu_offload",
                "bfcl_function_calling": {"accuracy_pct": 100.0},
            },
            "tier4_inkling_2_mini_q2k_xl": {"status": "not_run"},
        }
        ok_vram, vram_failures = self.mod.check_eval_report_gates(unmeasured_gpu_report)
        self.assertFalse(ok_vram)
        self.assertTrue(any("vram_unmeasured_with_gpu_offload" in f for f in vram_failures), vram_failures)

        # Even if a report forged `memory_gate_passed=True` with `gpu_layers=99` and `peak_vram_mib=0.0`, it MUST fail!
        forged_zero_vram = {
            **unmeasured_gpu_report,
            "tier3_bonsai_2_5_27b_ptq1": {
                **unmeasured_gpu_report["tier3_bonsai_2_5_27b_ptq1"],
                "vram_measured": True,
                "peak_vram_mib": 0.0,
                "memory_gate_passed": True,
                "gate_failure_reason": None,
            },
        }
        ok_forged, forged_failures = self.mod.check_eval_report_gates(forged_zero_vram)
        self.assertFalse(ok_forged)
        self.assertTrue(any("vram_unmeasured_with_gpu_offload" in f for f in forged_failures), forged_failures)

        # 2. Verify all 8 canonical hardware profiles in `CANONICAL_HARDWARE_PROFILES` explicitly carry
        #    `disk_available_mb` and `vram_free_measured`, and verify contradiction detection.
        self.assertEqual(len(self.mod.CANONICAL_HARDWARE_PROFILES), 8)
        for entry in self.mod.CANONICAL_HARDWARE_PROFILES:
            prof = entry["profile"]
            self.assertIn("disk_available_mb", prof, f"{entry['id']} missing disk_available_mb")
            self.assertGreater(prof["disk_available_mb"], 0)
            for gpu in prof.get("gpus", []):
                self.assertIs(gpu.get("vram_free_measured"), True, f"{entry['id']} GPU missing vram_free_measured=True")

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
                    "projected_fit": False
                    if rec == "openrouter-free"
                    else (cid == rec or cid == "boot-assistant"),
                    "authorized_fit": False,
                    "ready": False,
                    "ram_ok": False
                    if rec == "openrouter-free"
                    else (cid == rec or cid == "boot-assistant"),
                    "disk_ok": True,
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

        # Simulated hardware claiming `ready=True` or `authorized_fit=True` MUST fail closed (P1 #6a)!
        def overclaiming_ready_runner(cmd: list[str], sim_json: str) -> dict[str, Any]:
            res = consistent_runner(cmd, sim_json)
            if "fit" in cmd and res["recommended_model_id"] == "inkling-2-mini-gsq-rco-q2k-xl":
                for row in res["cohort"]:
                    if row["id"] == "inkling-2-mini-gsq-rco-q2k-xl":
                        row["ready"] = True
                        row["authorized_fit"] = True
            return res

        over_ok, over_failures = self.mod.run_hardware_matrix_check(
            Path("/usr/local/bin/selfware"), cli_runner=overclaiming_ready_runner
        )
        self.assertFalse(over_ok)
        self.assertTrue(any("authorized_fit/ready=True" in f for f in over_failures))

        # Now simulate the old discrete-GPU host-RAM contradiction on 12GB RTX 3060 + 7GB RAM -> MUST fail!
        def contradictory_runner(cmd: list[str], sim_json: str) -> dict[str, Any]:
            res = consistent_runner(cmd, sim_json)
            if "fit" in cmd and res["recommended_model_id"] == "inkling-2-mini-gsq-rco-q2k-xl":
                for row in res["cohort"]:
                    if row["id"] == "inkling-2-mini-gsq-rco-q2k-xl":
                        row["projected_fit"] = False
                        row["ram_ok"] = False
            return res

        bad_ok, bad_failures = self.mod.run_hardware_matrix_check(
            Path("/usr/local/bin/selfware"), cli_runner=contradictory_runner
        )
        self.assertFalse(bad_ok)
        self.assertTrue(any("CONTRADICTION" in f for f in bad_failures))

        # Simulate unmeasured disk (`disk_ok=False` -> `projected_fit=False`) -> MUST fail matrix check!
        def unmeasured_disk_runner(cmd: list[str], sim_json: str) -> dict[str, Any]:
            res = consistent_runner(cmd, sim_json)
            if "fit" in cmd and res["recommended_model_id"] != "openrouter-free":
                for row in res["cohort"]:
                    row["disk_ok"] = False
                    row["projected_fit"] = False
            return res

        disk_ok, disk_failures = self.mod.run_hardware_matrix_check(
            Path("/usr/local/bin/selfware"), cli_runner=unmeasured_disk_runner
        )
        self.assertFalse(disk_ok)
        self.assertTrue(any("CONTRADICTION" in f for f in disk_failures))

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

    def test_functiongemma_parser_parity_whitespace_keys_escapes_and_multiline(self) -> None:
        # 1. Whitespace before `{` (both space and newline+indent)
        ws_calls = self.mod.parse_all_functiongemma_calls(
            "<start_function_call>call:file_read {path:<escape>src/lib.rs<escape>}<end_function_call>\n"
            "call:file_read\n  {path:<escape>Cargo.toml<escape>}\n<end_function_call>"
        )
        self.assertEqual(
            ws_calls,
            [("file_read", {"path": "src/lib.rs"}), ("file_read", {"path": "Cargo.toml"})],
        )

        # 2. Empty args, nested objects/arrays, booleans, None/null, numbers
        rich_calls = self.mod.parse_all_functiongemma_calls(
            "<start_function_call>call:git_status {}<end_function_call>"
            "<start_function_call>call:complex{flag:True,off:False,empty:None,n:null,arr:[1,2,{k:<escape>v<escape>}]}<end_function_call>"
        )
        self.assertEqual(
            rich_calls,
            [
                ("git_status", {}),
                ("complex", {"flag": True, "off": False, "empty": None, "n": None, "arr": [1, 2, {"k": "v"}]}),
            ],
        )

        # 3. Quoted non-identifier keys, `\u003cescape\u003e` round-trip, and raw control chars in "..."
        escaped_calls = self.mod.parse_all_functiongemma_calls(
            '<start_function_call>call:custom_tool{"k with space":"v1",<escape>a:b<escape>:true,'
            'payload:"before \\u003cescape\\u003e after",multiline:"line1\nline2\tok"}<end_function_call>'
        )
        self.assertEqual(
            escaped_calls,
            [
                (
                    "custom_tool",
                    {
                        "k with space": "v1",
                        "a:b": True,
                        "payload": "before <escape> after",
                        "multiline": "line1\nline2\tok",
                    },
                )
            ],
        )

        # 4. Truncated first call before valid second call + escaped quotes/backslashes
        recovery_calls = self.mod.parse_all_functiongemma_calls(
            '<start_function_call>call:broken {a:1\n'
            '<start_function_call>call:file_write{path:"C:\\\\tmp\\\\a.txt",note:"say \\"hi\\""}<end_function_call>'
        )
        self.assertEqual(
            recovery_calls,
            [("file_write", {"path": "C:\\tmp\\a.txt", "note": 'say "hi"'})],
        )

        # 5. Backslash before raw control characters (< 0x20, e.g. shell line continuation)
        for raw_ws in ("\n", "\r", "\t", "\x00", "\x0b", "\x1f"):
            cont_call = f'<start_function_call>call:shell_exec{{command:"echo \\{raw_ws}hello"}}<end_function_call>'
            self.assertEqual(
                self.mod.parse_all_functiongemma_calls(cont_call),
                [("shell_exec", {"command": f"echo \\{raw_ws}hello"})],
            )

        # 6. Raw ASCII control character (< 0x20) inside "..." and invalid escape rejection
        ctrl_call = '<start_function_call>call:shell_exec{command:"a\x0bb"}<end_function_call>'
        self.assertEqual(
            self.mod.parse_all_functiongemma_calls(ctrl_call),
            [("shell_exec", {"command": "a\x0bb"})],
        )
        invalid_esc = '<start_function_call>call:shell_exec{command:"echo \\h"}<end_function_call>'
        self.assertEqual(self.mod.parse_all_functiongemma_calls(invalid_esc), [])

    def test_symlink_output_path_and_parent_are_rejected_before_mkdir_or_banner(self) -> None:
        import contextlib
        import io

        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            empty_boot = base / "empty_boot"
            empty_boot.mkdir()
            outside_dir = base / "outside_dir"
            outside_dir.mkdir()
            outside_target = base / "outside_report.json"
            outside_target.write_text("SENTINEL_REPORT", encoding="utf-8")

            # Even if gates pass (`check_eval_report_gates -> (True, [])`), symlinked output path,
            # symlinked parent, and symlinked ancestor must return non-zero without printing banner
            # or touching outside targets (G10-5).
            real_out_dir = base / "real_reports"
            real_out_dir.mkdir()
            sym_file = real_out_dir / "eval.json"
            sym_file.symlink_to(outside_target)

            sym_parent = base / "sym_parent"
            sym_parent.symlink_to(outside_dir, target_is_directory=True)

            for bad_out in (
                sym_file,
                sym_parent / "eval.json",
                sym_parent / "nested" / "eval.json",
            ):
                stdout_buf = io.StringIO()
                stderr_buf = io.StringIO()
                with (
                    mock.patch.object(self.mod, "default_boot_dir", return_value=empty_boot),
                    mock.patch.object(
                        self.mod, "check_eval_report_gates", return_value=(True, [])
                    ),
                    contextlib.redirect_stdout(stdout_buf),
                    contextlib.redirect_stderr(stderr_buf),
                ):
                    rc = self.mod.main(["--output", str(bad_out)])
                self.assertNotEqual(rc, 0, f"Expected non-zero exit for {bad_out}")
                self.assertNotIn("Saved evaluation report", stdout_buf.getvalue())
                self.assertEqual(
                    outside_target.read_text(encoding="utf-8"), "SENTINEL_REPORT"
                )
                self.assertEqual(list(outside_dir.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
