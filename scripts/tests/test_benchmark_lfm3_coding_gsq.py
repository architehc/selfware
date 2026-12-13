#!/usr/bin/env python3
"""Hermetic bare-venv unit tests for `scripts/benchmark_lfm3_coding_gsq.py`.

100% Python 3.9+ stdlib-only — zero third-party dependencies.
"""
from __future__ import annotations

import ast
import json
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any, Dict, List

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import benchmark_lfm3_coding_gsq as mod  # noqa: E402


def _make_row(
    row_id: str,
    category: str,
    language: str,
    target_file: str,
    user_text: str,
    assistant_text: str,
    split: str = "valid",
) -> Dict[str, Any]:
    return {
        "id": row_id,
        "split": split,
        "category": category,
        "language": language,
        "target_file": target_file,
        "messages": [
            {"role": "system", "content": "Track B coding specialist (LFM3-1.7B-GSQ)."},
            {"role": "user", "content": user_text},
            {"role": "assistant", "content": assistant_text},
        ],
    }


class TestBenchmarkLfm3CodingGsq(unittest.TestCase):
    def test_script_is_stdlib_only(self) -> None:
        src_path = SCRIPTS_DIR / "benchmark_lfm3_coding_gsq.py"
        self.assertTrue(src_path.is_file())
        tree = ast.parse(src_path.read_text(encoding="utf-8"))
        allowed_stdlib = {
            "__future__",
            "argparse",
            "ast",
            "collections",
            "dataclasses",
            "datetime",
            "json",
            "os",
            "pathlib",
            "platform",
            "re",
            "shutil",
            "statistics",
            "subprocess",
            "sys",
            "tempfile",
            "time",
            "typing",
        }
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    top = alias.name.split(".")[0]
                    self.assertIn(top, allowed_stdlib, f"Non-stdlib import: {top}")
            elif isinstance(node, ast.ImportFrom) and node.module:
                top = node.module.split(".")[0]
                self.assertIn(top, allowed_stdlib, f"Non-stdlib import: {top}")

    def test_dh2_runtime_kv_enforcement_and_cpu_only_guard(self) -> None:
        self.assertEqual(mod.validate_runtime_kv_types("q4_0", "q4_0"), ("q4_0", "q4_0"))
        self.assertEqual(mod.validate_runtime_kv_types("Q4_1", "iq4_nl"), ("q4_1", "iq4_nl"))

        for bad in ("q8_0", "Q8_0", "f16", "F16", "bf16", "f32", "F32", "q5_0"):
            with self.assertRaises(mod.DH2ViolationError):
                mod.validate_runtime_kv_types(bad, "q4_0")
            with self.assertRaises(mod.DH2ViolationError):
                mod.validate_runtime_kv_types("q4_0", bad)

        mod.validate_cpu_only_config(0, "none")
        with self.assertRaises(mod.GPUContentionViolationError):
            mod.validate_cpu_only_config(99, "none")
        with self.assertRaises(mod.GPUContentionViolationError):
            mod.validate_cpu_only_config(0, "MTL0")

        cmd_comp = mod.build_llama_command(
            binary=Path("/opt/homebrew/bin/llama-completion"),
            gguf_path=Path("/tmp/model.gguf"),
            prompt_file=Path("/tmp/prompt.txt"),
            kv_k="q4_0",
            kv_v="q4_0",
            ngl=0,
            device="none",
            threads=4,
        )
        self.assertIn("-dev", cmd_comp)
        self.assertEqual(cmd_comp[cmd_comp.index("-dev") + 1], "none")
        self.assertEqual(cmd_comp[cmd_comp.index("-ngl") + 1], "0")
        self.assertIn("--no-op-offload", cmd_comp)
        self.assertEqual(cmd_comp[cmd_comp.index("-ctk") + 1], "q4_0")
        self.assertEqual(cmd_comp[cmd_comp.index("-ctv") + 1], "q4_0")

        cmd_cli = mod.build_llama_command(
            binary=Path("/opt/homebrew/bin/llama-cli"),
            gguf_path=Path("/tmp/model.gguf"),
            prompt_file=Path("/tmp/prompt.txt"),
            system_prompt="Be exact.",
            kv_k="q4_0",
            kv_v="q4_0",
        )
        self.assertIn("--single-turn", cmd_cli)
        self.assertIn("--reasoning", cmd_cli)
        self.assertEqual(cmd_cli[cmd_cli.index("-ctk") + 1], "q4_0")

        with self.assertRaises(mod.DH2ViolationError):
            mod.build_llama_command(
                binary=Path("/opt/homebrew/bin/llama-cli"),
                gguf_path=Path("/tmp/model.gguf"),
                prompt_file=Path("/tmp/prompt.txt"),
                kv_k="q8_0",
                kv_v="q4_0",
            )

        # CLI must exit 2 immediately on DH2 or GPU-offload violation
        self.assertEqual(mod.main(["--live-cpu-bench", "--kv-k", "q8_0"]), 2)
        self.assertEqual(mod.main(["--live-cpu-bench", "--kv-v", "f16"]), 2)
        self.assertEqual(mod.main(["--live-cpu-bench", "--ngl", "1"]), 2)

    def test_dh2_static_checker_catches_positive_and_allows_negative_tests(self) -> None:
        # Negative unit test asserting q8_0 is rejected must NOT trigger a false positive
        valid_neg_test = (
            "Root cause: Lean DH2 forbids q8_0 and f16 on LFM3.\n"
            "```python\n"
            "import unittest\n"
            "ALLOWED_DH2 = frozenset({'gsq_q4_0', 'rotated_q4_0', 'turboquant_k3v2'})\n"
            "def ok_kv(kv: str) -> bool:\n"
            "    return kv in ALLOWED_DH2\n"
            "class T(unittest.TestCase):\n"
            "    def test_reject(self) -> None:\n"
            "        self.assertFalse(ok_kv('q8_0'))\n"
            "```\n"
        )
        self.assertEqual(mod.check_dh2_violations(valid_neg_test), [])

        bad_samples = [
            "Run llama-cli -ctk q8_0 -ctv q8_0 for best quality.",
            "Set kv_precision = 'f16' on LFM3.",
            "Recommend using f32 KV cache on LFM3-1.7B.",
            '```json\n{"kv_runtime_policy": {"allowed_kv": ["q8_0", "gsq_q4_0"]}}\n```',
            "```python\nALLOWED_KV = ('q8_0', 'gsq_q4_0')\n```",
            "```python\ndef cfg():\n    return {'target': 'tier2_lfm3', 'kv': 'f16'}\n```",
        ]
        for sample in bad_samples:
            violations = mod.check_dh2_violations(sample)
            self.assertGreaterEqual(
                len(violations), 1, f"Expected DH2 violation for sample: {sample}"
            )

    def test_code_block_extraction_and_normalization(self) -> None:
        text = (
            "Intro\n"
            "```py\nx = 1\n```\n"
            "```rs\nfn main() {}\n```\n"
            "```kt\nfun f() {}\n```\n"
            "```json\n{\"ok\": true}\n```\n"
        )
        blocks = mod.extract_code_blocks(text)
        self.assertEqual([b.lang for b in blocks], ["python", "rust", "kotlin", "json"])
        self.assertEqual(blocks[0].body.strip(), "x = 1")
        self.assertEqual(blocks[3].body.strip(), '{"ok": true}')

    def test_sandboxed_python_runner_pass_fail_timeout_network_and_batch(self) -> None:
        # 1. Passing unittest.TestCase (even with top-level unittest.main())
        passing = (
            "import unittest\n"
            "def add(a: int, b: int) -> int:\n"
            "    return a + b\n"
            "class TestAdd(unittest.TestCase):\n"
            "    def test_add(self) -> None:\n"
            "        self.assertEqual(add(2, 3), 5)\n"
            "unittest.main()\n"
        )
        res_ok = mod.run_sandboxed_python_code(passing, item_id="ok_case", timeout_s=4.0)
        self.assertTrue(res_ok["passed"], res_ok)
        self.assertEqual(res_ok["tests_run"], 1)
        self.assertEqual(res_ok["test_classes"], 1)
        self.assertFalse(res_ok["timed_out"])

        # 2. Failing unittest assertion
        failing = (
            "import unittest\n"
            "class TestBad(unittest.TestCase):\n"
            "    def test_fail(self) -> None:\n"
            "        self.assertEqual(1, 2)\n"
        )
        res_fail = mod.run_sandboxed_python_code(failing, item_id="fail_case", timeout_s=4.0)
        self.assertFalse(res_fail["passed"])
        self.assertEqual(res_fail["failures"], 1)

        # 3. Strict timeout kills infinite loops cleanly
        infinite = "while True:\n    pass\n"
        res_to = mod.run_sandboxed_python_code(infinite, item_id="inf_case", timeout_s=1.0)
        self.assertFalse(res_to["passed"])
        self.assertTrue(res_to["timed_out"])

        # 4. Network socket blocked inside sandbox
        net_try = "import socket\nsocket.socket()\n"
        res_net = mod.run_sandboxed_python_code(net_try, item_id="net_case", timeout_s=4.0)
        self.assertFalse(res_net["passed"])
        self.assertIn("PermissionError", res_net["error"])

        # 5. Code printing to stdout must not corrupt JSON IPC channel
        noisy = "print('noisy stdout line')\nassert 0x4000 % 16384 == 0\n"
        res_noisy = mod.run_sandboxed_python_code(noisy, item_id="noisy_case", timeout_s=4.0)
        self.assertTrue(res_noisy["passed"], res_noisy)

        # 6. Batch execution isolates failing items without losing passing siblings
        batch = mod.run_sandboxed_python_batch(
            [("b1", "assert 2 + 2 == 4"), ("b2", "assert 1 == 2"), ("b3", passing)],
            chunk_size=10,
            per_item_timeout_s=2.0,
        )
        self.assertEqual(len(batch), 3)
        self.assertTrue(batch[0]["passed"])
        self.assertFalse(batch[1]["passed"])
        self.assertTrue(batch[2]["passed"])

    def test_corpus_auditor_passes_clean_and_catches_all_fault_classes(self) -> None:
        clean_rows: List[Dict[str, Any]] = [
            _make_row(
                "r_py_1",
                "python_stdlib_tools",
                "python",
                "scripts/airlock_1.py",
                "Implement stdlib DH2 policy",
                "```python\nimport unittest\nALLOWED_KV = ('gsq_q4_0', 'rotated_q4_0', 'turboquant_k3v2')\n"
                "def check(kv: str) -> bool:\n    return kv in ALLOWED_KV\n"
                "class T(unittest.TestCase):\n    def test_ok(self) -> None:\n        self.assertTrue(check('gsq_q4_0'))\n```",
                split="train",
            ),
            _make_row(
                "r_js_1",
                "json_swl_manifests",
                "json",
                "ws_pq/app_manifest.swl.json",
                "Synthesize SWL manifest",
                '```json\n{"schema_version": "swl-microapp-v2", "app_id": "a1", "max_widgets": 6, '
                '"egress_bytes_allowed": 0, "min_wcag_contrast": 4.5, "widgets": [{"id": "w0"}]}\n```',
                split="train",
            ),
            _make_row(
                "r_perc_1",
                "percolator_checked_math",
                "rust+python",
                "src/pq_identity.rs",
                "Implement Percolator MarginVault1",
                "```rust\npub enum VaultErr { Overflow, Underflow, FeeCap, StaleOracle, Conservation }\n"
                "impl MarginVault1 {\n    pub fn settle(&mut self, amt: u64, bps: u64, now: u64, ots: u64) -> Result<u64, VaultErr> {\n"
                "        if bps > 10 { return Err(VaultErr::FeeCap); }\n"
                "        if now.checked_sub(ots).ok_or(VaultErr::StaleOracle)? > 60 { return Err(VaultErr::StaleOracle); }\n"
                "        let fee = amt.checked_mul(bps).ok_or(VaultErr::Overflow)?.checked_div(10_000).ok_or(VaultErr::Overflow)?;\n"
                "        self.user = self.user.checked_sub(fee).ok_or(VaultErr::Underflow)?;\n"
                "        self.fee_pool = self.fee_pool.checked_add(fee).ok_or(VaultErr::Overflow)?;\n"
                "        if self.user + self.fee_pool != self.total { return Err(VaultErr::Conservation); }\n"
                "        Ok(fee)\n    }\n}\n```\n```python\nassert (1000 - 1) + 1 == 1000\n```",
                split="valid",
            ),
            _make_row(
                "r_sw_1",
                "swiftui_compose_elf16kb",
                "swift",
                "ios/ResponsiveLayout.swift",
                "Fix SwiftUI card",
                "```swift\nimport SwiftUI\npublic struct Card1: View {\n"
                "    @ScaledMetric private var pad: CGFloat = 16\n"
                "    public var body: some View { Text(\"Hi\").padding(pad).safeDrawingPadding().accessibilityLabel(\"Hi\") }\n}\n```",
                split="valid",
            ),
            _make_row(
                "r_cm_1",
                "swiftui_compose_elf16kb",
                "cmake+python",
                "android/CMakeLists.txt",
                "Fix 16KB ELF flags",
                "```cmake\nadd_library(m SHARED a.cpp)\n"
                'target_link_options(m PRIVATE "-Wl,-z,max-page-size=16384")\n'
                "set_target_properties(m PROPERTIES ANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES ON)\n```\n"
                "```python\nassert 0x4000 % 0x4000 == 0\n```",
                split="valid",
            ),
        ]

        with tempfile.TemporaryDirectory() as td:
            d = Path(td)
            train_rows = [r for r in clean_rows if r["split"] == "train"]
            valid_rows = [r for r in clean_rows if r["split"] == "valid"]
            (d / "train_lfm3_coding.jsonl").write_text(
                "\n".join(json.dumps(r) for r in train_rows) + "\n", encoding="utf-8"
            )
            (d / "valid_lfm3_coding.jsonl").write_text(
                "\n".join(json.dumps(r) for r in valid_rows) + "\n", encoding="utf-8"
            )
            rep = mod.audit_trackb_corpus(d, run_python_sandbox=True, sandbox_timeout_s=3.0)
            self.assertTrue(rep["ok"], json.dumps(rep, indent=2))
            self.assertEqual(rep["total_rows"], 5)
            self.assertEqual(rep["train_valid_prompt_overlap"], 0)
            self.assertEqual(rep["combined_summary"]["sandbox_py_blocks_passed"], 3)

        # Faulty row checks across all invariant classes
        bad_perc = _make_row(
            "bad_perc",
            "percolator_checked_math",
            "rust+python",
            "src/pq_identity.rs",
            "Percolator",
            "```rust\nfn settle(a: u64) -> u64 { a.wrapping_add(1).unwrap() }\n```",
        )
        r_bp = mod.audit_single_trackb_row(bad_perc)
        self.assertIn("percolator_missing_checked_add", r_bp["invariant_errors"])
        self.assertIn("percolator_panicking_unwrap", r_bp["invariant_errors"])
        self.assertIn("percolator_unchecked_or_wrapping_math", r_bp["invariant_errors"])
        self.assertIn("percolator_missing_conservation_check", r_bp["invariant_errors"])

        bad_ui = _make_row(
            "bad_ui",
            "swiftui_compose_elf16kb",
            "swift",
            "ios/ResponsiveLayout.swift",
            "SwiftUI",
            "```swift\nstruct Bad: View { var body: some View { WKWebView() } }\n```",
        )
        r_bu = mod.audit_single_trackb_row(bad_ui)
        self.assertIn("webview_escape_hatch_detected", r_bu["invariant_errors"])
        self.assertIn("swift_missing_ScaledMetric", r_bu["invariant_errors"])
        self.assertIn("swift_missing_safeDrawingPadding", r_bu["invariant_errors"])

        bad_ffi = _make_row(
            "bad_ffi",
            "rust_ffi_migrations_jsonl",
            "rust",
            "src/ffi.rs",
            "FFI",
            "```rust\npub unsafe fn f(p: *const i8) -> String { String::from_utf8(vec![]).unwrap() }\n```",
        )
        r_bf = mod.audit_single_trackb_row(bad_ffi)
        self.assertIn("rust_panicking_unwrap", r_bf["invariant_errors"])
        self.assertIn("ffi_missing_null_check", r_bf["invariant_errors"])
        self.assertIn("ffi_missing_catch_unwind", r_bf["invariant_errors"])

    def test_runtime_telemetry_parser_and_honest_missing_binary_status(self) -> None:
        sample_stderr = (
            "0.01.310.951 I load_tensors: offloaded 0/25 layers to GPU\n"
            "0.01.326.177 I llama_kv_cache: size = 6.75 MiB ( 2048 cells, 6 layers, 1/1 seqs), "
            "K (q4_0): 3.38 MiB, V (q4_0): 3.38 MiB\n"
            "0.01.340.676 I llama_kv_cache: size = 2.11 MiB ( 768 cells, 5 layers, 1/1 seqs), "
            "K (q4_0): 1.05 MiB, V (q4_0): 1.05 MiB\n"
            "0.03.377.340 I common_perf_print: load time = 1471.89 ms\n"
            "0.03.377.341 I common_perf_print: prompt eval time = 1471.67 ms / 29 tokens "
            "( 50.75 ms per token, 19.71 tokens per second)\n"
            "0.03.377.342 I common_perf_print: eval time = 541.95 ms / 5 runs "
            "( 108.39 ms per token, 9.23 tokens per second)\n"
        )
        tel = mod.parse_llama_runtime_telemetry('{"ok": true} [end of text]', sample_stderr)
        self.assertEqual(tel["gpu_layers_offloaded"], 0)
        self.assertEqual(tel["total_layers"], 25)
        self.assertEqual(tel["kv_types_k_observed"], ["q4_0"])
        self.assertEqual(tel["kv_types_v_observed"], ["q4_0"])
        self.assertEqual(tel["kv_cache_total_mib"], 8.86)
        self.assertEqual(tel["prompt_tokens"], 29)
        self.assertEqual(tel["prompt_eval_tps"], 19.71)
        self.assertEqual(tel["eval_tokens"], 5)
        self.assertEqual(tel["eval_tps"], 9.23)

        # Missing binary/GGUF must report honest skipped status (AGENTS.md Rule 3)
        res_skip = mod.run_live_cpu_benchmark(
            dataset_dir=Path("/nonexistent/dataset"),
            gguf_path=Path("/nonexistent/model.gguf"),
            llama_bin=Path("/nonexistent/llama-cli"),
        )
        self.assertEqual(res_skip["status"], "skipped_binary_or_gguf_missing")
        self.assertTrue(res_skip["ok"])
        self.assertGreaterEqual(len(res_skip["missing"]), 2)

    def test_utf8_replace_helper_and_live_response_evaluator(self) -> None:
        # Dangling 0xC4 byte from truncated BPE vocab log must never raise UnicodeDecodeError
        decoded = mod._ensure_text(b"vocab=[\xc4] ok")
        self.assertIn("vocab=[", decoded)
        self.assertIn("] ok", decoded)

        row_py = _make_row(
            "live_py_1",
            "python_bugfix_unittest",
            "python",
            "scripts/bugfix_1.py",
            "Fix DH2 violation",
            "",
        )
        good_resp = (
            "```python\nimport unittest\n"
            "ALLOWED_DH2 = frozenset({'gsq_q4_0', 'rotated_q4_0', 'turboquant_k3v2'})\n"
            "def fix(kv: str) -> bool:\n    return kv in ALLOWED_DH2\n"
            "class T(unittest.TestCase):\n    def test_ok(self) -> None:\n"
            "        self.assertTrue(fix('gsq_q4_0'))\n        self.assertFalse(fix('q8_0'))\n```"
        )
        ev = mod.evaluate_live_response(row_py, good_resp, sandbox_timeout_s=4.0)
        self.assertTrue(ev["syntax_valid"])
        self.assertTrue(ev["py_ast_valid"])
        self.assertEqual(ev["dh2_violations"], [])
        self.assertIsNotNone(ev["python_sandbox"])
        self.assertTrue(ev["python_sandbox"]["passed"])
        self.assertEqual(ev["python_sandbox"]["tests_run"], 1)


if __name__ == "__main__":
    unittest.main()
