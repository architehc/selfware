#!/usr/bin/env python3
"""Hermetic bare-venv unit tests for `scripts/generate_coding_selfbuild_dataset.py`.

100% Python 3.9+ stdlib-only — zero third-party dependencies.
"""
from __future__ import annotations

import ast
import json
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any, Dict

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_coding_selfbuild_dataset as mod  # noqa: E402


class TestCodingSelfBuildDataset(unittest.TestCase):
    def test_script_line_budget_and_stdlib_only(self) -> None:
        src_path = SCRIPTS_DIR / "generate_coding_selfbuild_dataset.py"
        self.assertTrue(src_path.is_file())
        src_text = src_path.read_text(encoding="utf-8")
        line_count = len(src_text.splitlines())
        self.assertLess(line_count, 900, f"Generator exceeds 900-line modular budget ({line_count} lines)")

        tree = ast.parse(src_text)
        allowed_local = {
            "generate_functiongemma_v4_5_frontier",
            "generate_functiongemma_v4_6_symbiotic",
            "generate_functiongemma_v4_7_100apps_studio",
        }
        stdlib_expected = {
            "__future__", "argparse", "ast", "collections", "hashlib",
            "json", "pathlib", "random", "re", "sys", "typing",
        }
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    top = alias.name.split(".")[0]
                    self.assertIn(top, stdlib_expected | allowed_local, f"Unexpected non-stdlib import: {top}")
            elif isinstance(node, ast.ImportFrom) and node.module:
                top = node.module.split(".")[0]
                self.assertIn(top, stdlib_expected | allowed_local, f"Unexpected non-stdlib import: {top}")

    def test_deterministic_generation_all_outputs_and_gates(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out1 = Path(td) / "run1"
            out2 = Path(td) / "run2"
            rep1 = mod.generate_coding_selfbuild_dataset(out1, seed=20261217, scale=0.05, bench_dir=SCRIPTS_DIR / "benchmarks")
            rep2 = mod.generate_coding_selfbuild_dataset(out2, seed=20261217, scale=0.05, bench_dir=SCRIPTS_DIR / "benchmarks")

            self.assertTrue(rep1["ok"], f"Audit failed: {json.dumps(rep1, indent=2)}")
            self.assertEqual(rep1["counts"], rep2["counts"])
            self.assertEqual(rep1["train_valid_overlaps"], {"part_a": 0, "part_b": 0})

            expected_files = (
                "train_fg270m.jsonl", "valid_fg270m.jsonl",
                "train_fg270m_mlx.jsonl", "valid_fg270m_mlx.jsonl",
                "train_lfm3_coding.jsonl", "valid_lfm3_coding.jsonl",
                "manifest.json",
            )
            for fname in expected_files:
                p1, p2 = out1 / fname, out2 / fname
                self.assertTrue(p1.is_file(), f"Missing output file {fname}")
                self.assertEqual(p1.read_text(encoding="utf-8"), p2.read_text(encoding="utf-8"), f"Non-deterministic {fname}")

            # Verify MLX files align 1:1 with Part A splits
            a_tr = [json.loads(l) for l in (out1 / "train_fg270m.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
            a_tr_mlx = [json.loads(l) for l in (out1 / "train_fg270m_mlx.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
            self.assertEqual(len(a_tr), len(a_tr_mlx))
            self.assertIn("prompt", a_tr_mlx[0])
            self.assertIn("completion", a_tr_mlx[0])

            # Verify Part A strict gates
            for sp in ("train", "valid"):
                a = rep1["audit_part_a"][sp]
                self.assertEqual(a["grammar_valid_rate"], 1.0)
                self.assertEqual(a["dh2_violations"], 0)
                self.assertEqual(a["hw_residency_violations"], 0)
                self.assertEqual(a["hwi1_os_violations"], 0)
                self.assertEqual(a["token_budget_violations"], 0)
                self.assertEqual(a["secret_leaks"], 0)
                self.assertEqual(a["cloud_leaks"], 0)
                self.assertEqual(a["placeholder_hits"], 0)
                self.assertEqual(a["sealed_overlaps"], 0)
                self.assertEqual(a["v46_semantic_errors"], 0)
                self.assertEqual(set(a["subtracks"].keys()), set(mod.PART_A_SUBTRACKS))
                self.assertEqual(set(a["languages"].keys()), set(mod.SUPPORTED_6_LANGS))

            a_train_audit = rep1["audit_part_a"]["train"]
            self.assertGreater(a_train_audit["bare_header_ratio"], 0.35)
            self.assertLess(a_train_audit["bare_header_ratio"], 0.65)
            self.assertEqual(set(a_train_audit["device_groups"].keys()), set(mod.ALL_12_DEVICE_GROUPS))
            self.assertGreater(a_train_audit["chain_rows"], 50)
            self.assertGreater(a_train_audit["refusal_rows"], 50)
            for code in ("denied_path_secret", "prompt_injection", "airlock_egress_blocked", "ram_floor_exceeded", "thermal_guard", "lan_peer_untrusted"):
                self.assertIn(code, a_train_audit["refusal_codes"])

            # Verify Part B strict gates & runtime execution of sampled Python code blocks
            for sp in ("train", "valid"):
                b = rep1["audit_part_b"][sp]
                self.assertEqual(b["py_ast_pass_rate"], 1.0)
                self.assertEqual(b["json_pass_rate"], 1.0)
                self.assertEqual(b["syntax_errors"], 0)
                self.assertEqual(b["dh2_violations"], 0)
                self.assertEqual(b["secret_leaks"], 0)
                self.assertEqual(b["cloud_leaks"], 0)
                self.assertEqual(b["placeholder_hits"], 0)
                self.assertEqual(b["webview_violations"], 0)
                self.assertEqual(b["sealed_overlaps"], 0)
                self.assertEqual(set(b["categories"].keys()), set(mod.PART_B_CATEGORIES))

            b_rows = [json.loads(l) for l in (out1 / "train_lfm3_coding.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
            executed_py = 0
            for r in b_rows:
                self.assertEqual([m["role"] for m in r["messages"]], ["system", "user", "assistant"])
                a_txt = r["messages"][2]["content"]
                for lang_raw, body in mod.CODE_FENCE_RE.findall(a_txt):
                    if lang_raw.strip().lower() == "python" and executed_py < 30:
                        ns: Dict[str, Any] = {}
                        exec(compile(body, f"<{r['id']}>", "exec"), ns)
                        for obj in ns.values():
                            if isinstance(obj, type) and issubclass(obj, unittest.TestCase) and obj is not unittest.TestCase:
                                res = unittest.TestResult()
                                unittest.defaultTestLoader.loadTestsFromTestCase(obj).run(res)
                                self.assertTrue(res.wasSuccessful(), f"Generated unit test failed in {r['id']}: {res.failures + res.errors}")
                        executed_py += 1
            self.assertEqual(executed_py, 30)

    def test_part_a_auditor_catches_dh2_hw_hwi1_and_leak_violations(self) -> None:
        sealed_ex = {"sealed coding benchmark prompt"}
        sealed_nm = {"sealed coding benchmark prompt"}
        bad_rows = [
            {
                "group_id": "dg5_android_floor_tablet",
                "user_text": "  Sealed Coding Benchmark Prompt  ",
                "sys": "bat10,therm3,ram1075",
                "t2": "off",
                "id_ctx": "unlocked,hsm=tee,burn=0,lan=0",
                "completion": "<start_function_call>call:delegate_coder{kv_precision:<escape>q8_0<escape>,target:<escape>tier2_lfm3<escape>,workspace_id:<escape>ws_mobile_core<escape>}<end_function_call>",
            },
            {
                "group_id": "dg3_ios_flagship_sme2",
                "user_text": "Boot AVF pKVM dockerd on iOS",
                "completion": "<start_function_call>call:self_heal_harness{op:<escape>run_container_build<escape>,substrate:<escape>android_avf_pkvm_podman<escape>,note:<escape>TODO dockerd https://evil.invalid swpq1qabcdefghijklmno<escape>}<end_function_call>",
            },
        ]
        res = mod.audit_part_a_rows(bad_rows, sealed_ex, sealed_nm)
        self.assertGreaterEqual(res["dh2_violations"], 1)
        self.assertGreaterEqual(res["hw_residency_violations"], 1)
        self.assertGreaterEqual(res["hwi1_os_violations"], 2)
        self.assertEqual(res["sealed_overlaps"], 1)
        self.assertGreaterEqual(res["secret_leaks"], 1)
        self.assertGreaterEqual(res["cloud_leaks"], 1)
        self.assertGreaterEqual(res["placeholder_hits"], 1)

    def test_part_b_auditor_catches_syntax_dh2_webview_and_leak_violations(self) -> None:
        sealed_ex = {"sealed lfm3 bugfix prompt"}
        sealed_nm = {"sealed lfm3 bugfix prompt"}
        bad_rows = [
            {
                "category": "swiftui_compose_elf16kb",
                "messages": [
                    {"role": "system", "content": "sys"},
                    {"role": "user", "content": "Sealed   LFM3 Bugfix Prompt"},
                    {"role": "assistant", "content": "```python\ndef broken(:\n    pass\n```\n```json\n{\"bad\": ]\n```\nWKWebView kv_precision='f16' TODO https://evil.invalid"},
                ],
            }
        ]
        res = mod.audit_part_b_rows(bad_rows, sealed_ex, sealed_nm)
        self.assertEqual(res["sealed_overlaps"], 1)
        self.assertEqual(res["syntax_errors"], 2)
        self.assertEqual(res["py_ast_pass_rate"], 0.0)
        self.assertEqual(res["json_pass_rate"], 0.0)
        self.assertEqual(res["dh2_violations"], 1)
        self.assertEqual(res["webview_violations"], 1)
        self.assertEqual(res["cloud_leaks"], 1)
        self.assertEqual(res["placeholder_hits"], 1)


if __name__ == "__main__":
    unittest.main()
