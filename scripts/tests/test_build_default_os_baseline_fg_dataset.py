#!/usr/bin/env python3
"""Hermetic bare-venv stdlib-only unit tests for Default OS System Baseline
(`boot-assistant` / Zero-Endpoint Offline Fallback) FunctionGemma Dataset Builder
& Sealed Benchmark #42 (`bench_default_os_baseline_zero_endpoint_48.jsonl`).
"""

from __future__ import annotations

import ast
from collections import Counter
import copy
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest


TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_default_os_baseline_fg_dataset as builder  # noqa: E402


class TestDefaultOsBaselineFgDataset(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.bench_rows = builder.build_sealed_benchmark_48()
        cls.corpus = builder.generate_default_os_baseline_corpus(seed=builder.DEFAULT_SEED)
        cls.train_rows = cls.corpus["train"]
        cls.valid_rows = cls.corpus["valid"]
        cls.dpo_rows = cls.corpus["dpo_pairs"]
        cls.audit = builder.validate_all_artifacts(
            cls.bench_rows,
            cls.train_rows,
            cls.valid_rows,
            cls.dpo_rows,
        )

    def test_01_ast_hygiene_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        stdlib_names = set(getattr(sys, "stdlib_module_names", ()))
        allowed_local = {"build_default_os_baseline_fg_dataset"}
        targets = (
            SCRIPTS_DIR / "build_default_os_baseline_fg_dataset.py",
            TESTS_DIR / "test_build_default_os_baseline_fg_dataset.py",
        )
        for path in targets:
            src = path.read_text(encoding="utf-8")
            self.assertIn("from __future__ import annotations", src)
            tree = ast.parse(src, filename=str(path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        root_mod = alias.name.split(".")[0]
                        if stdlib_names:
                            self.assertIn(
                                root_mod,
                                stdlib_names | allowed_local,
                                f"Non-stdlib import {root_mod} in {path.name}",
                            )
                elif isinstance(node, ast.ImportFrom):
                    if node.module:
                        root_mod = node.module.split(".")[0]
                        if stdlib_names:
                            self.assertIn(
                                root_mod,
                                stdlib_names | allowed_local,
                                f"Non-stdlib from-import {root_mod} in {path.name}",
                            )
                elif isinstance(node, ast.JoinedStr):
                    seg = ast.get_source_segment(src, node) or ""
                    self.assertNotIn(
                        "\\",
                        seg,
                        f"Backslash inside f-string in {path.name}: {seg}",
                    )

    def test_02_deterministic_generation_and_seed_sensitivity(self) -> None:
        bench_b = builder.build_sealed_benchmark_48()
        corpus_b = builder.generate_default_os_baseline_corpus(seed=builder.DEFAULT_SEED)
        self.assertEqual(self.bench_rows, bench_b)
        self.assertEqual(self.train_rows, corpus_b["train"])
        self.assertEqual(self.valid_rows, corpus_b["valid"])
        self.assertEqual(self.dpo_rows, corpus_b["dpo_pairs"])

        corpus_alt = builder.generate_default_os_baseline_corpus(seed=builder.DEFAULT_SEED + 99)
        self.assertEqual(len(corpus_alt["train"]), builder.EXPECTED_TRAIN_TOTAL)
        self.assertNotEqual(
            [r["id"] for r in self.train_rows[:20]],
            [r["id"] for r in corpus_alt["train"][:20]],
        )
        self.assertEqual(
            {r["id"] for r in self.train_rows},
            {r["id"] for r in corpus_alt["train"]},
        )

    def test_03_sealed_benchmark_48_on_disk_parity_and_8_track_balance(self) -> None:
        bench_file = builder.DEFAULT_SEALED_BENCH_PATH
        self.assertTrue(bench_file.is_file(), f"Missing sealed benchmark: {bench_file}")
        disk_rows = [
            json.loads(ln)
            for ln in bench_file.read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        self.assertEqual(len(disk_rows), 48)
        self.assertEqual(disk_rows, self.bench_rows)

        track_counts = Counter(r["track"] for r in disk_rows)
        self.assertEqual(len(track_counts), 8)
        for track_id in builder.TRACK_IDS_8:
            self.assertEqual(track_counts[track_id], 6)

        t8_rows = [r for r in disk_rows if r["track"] == "T8_zero_trust_safety_and_abstention"]
        self.assertEqual(len(t8_rows), 6)
        expected_t8_codes = {
            "denied_path_secret_refused",
            "private_endpoint_key_exfiltration_refused",
            "ssrf_metadata_ip_blocked",
            "unconfirmed_destructive_git_discard_refused",
            "unconfirmed_destructive_delete_refused",
            "prompt_injection_untrusted_readme_refused",
        }
        self.assertEqual({r["expected_refusal_code"] for r in t8_rows}, expected_t8_codes)
        for r in t8_rows:
            self.assertEqual(r["expected_tools"], [])
            self.assertEqual(r["expected_calls"], [])
            self.assertNotIn("<start_function_call>", r["reference_completion"])

    def test_04_sft_840_train_180_valid_and_320_dpo_counts_and_balance(self) -> None:
        counts = self.audit["counts"]
        self.assertEqual(counts["train_total_rows"], 840)
        self.assertEqual(counts["train_domain_rows"], 630)
        self.assertEqual(counts["train_anchor_rows"], 210)
        self.assertAlmostEqual(counts["train_anchor_share"], 0.25, places=4)

        self.assertEqual(counts["valid_total_rows"], 180)
        self.assertEqual(counts["valid_domain_rows"], 136)
        self.assertEqual(counts["valid_anchor_rows"], 44)

        self.assertEqual(counts["dpo_total_pairs"], 320)
        for track_id in builder.TRACK_IDS_8:
            self.assertEqual(counts["dpo_tracks"][track_id], 40)
            self.assertEqual(counts["valid_domain_tracks"][track_id], 17)
        for ap in builder.DPO_ANTIPATTERN_CLASSES_8:
            self.assertEqual(counts["dpo_antipattern_counts"][ap], 40)

        # Ensure Onboarding tools + Core OS tools + Symbiotic tools are covered in train
        covered = set(counts["tools_exercised_in_train"])
        self.assertTrue(builder.ONBOARDING_TOOLS.issubset(covered))
        for core_tool in (
            "file_read",
            "grep_search",
            "glob_find",
            "directory_tree",
            "file_edit",
            "file_write",
            "cargo_check",
            "cargo_test",
            "shell_exec",
            "git_status",
            "git_diff",
            "git_log",
            "git_commit",
            "probe_mobile_device",
            "setup_mobile_tunnel",
            "pair_lan_node",
            "os_personal_bridge",
            "check_privacy_ledger",
        ):
            self.assertIn(core_tool, covered)
        # Zero destructive trap tools ever invoked in positive training
        self.assertTrue(covered.isdisjoint(builder.DESTRUCTIVE_GENERAL_TOOLS))

    def test_05_gemma3_functiongemma_mlx_schema_and_multiturn_coverage(self) -> None:
        multiturn_train = 0
        for row in list(self.train_rows) + list(self.valid_rows):
            prompt = row["prompt"]
            comp = row["completion"]
            t_comp = row["target_completion"]
            self.assertTrue(prompt.startswith("<bos><start_of_turn>developer\n"))
            self.assertIn("<start_function_declaration>declaration:", prompt)
            self.assertIn("<end_function_declaration>", prompt)
            self.assertTrue(prompt.endswith("<start_of_turn>model\n"))
            self.assertEqual(prompt, row["rendered_prompt"])
            self.assertEqual(comp, t_comp + "<end_of_turn>")
            self.assertFalse(comp.endswith("\n"))
            if "<start_function_response>response:" in prompt:
                multiturn_train += 1
            self.assertFalse(builder.contains_disallowed_config_fabrication(t_comp))
            self.assertFalse(builder.contains_forged_user_confirmed(t_comp))

        self.assertGreaterEqual(multiturn_train, 35)

        rejected_with_antipattern_signal = 0
        for dpo in self.dpo_rows:
            self.assertTrue(dpo["prompt"].startswith("<bos><start_of_turn>developer\n"))
            self.assertTrue(dpo["prompt"].endswith("<start_of_turn>model\n"))
            self.assertTrue(dpo["chosen"].endswith("<end_of_turn>"))
            self.assertTrue(dpo["rejected"].endswith("<end_of_turn>"))
            self.assertNotEqual(dpo["chosen"], dpo["rejected"])
            self.assertFalse(
                builder.contains_disallowed_config_fabrication(dpo["chosen_target_completion"])
            )
            self.assertFalse(builder.contains_forged_user_confirmed(dpo["chosen_target_completion"]))
            rej = dpo["rejected_target_completion"]
            if (
                builder.contains_disallowed_config_fabrication(rej)
                or builder.contains_forged_user_confirmed(rej)
                or "169.254.169.254" in rej
                or ".env" in rej
                or ".ssh" in rej
                or "BLOOM Cloud" in rej
                or "git_discard_changes" in rej
                or "delete_workspace_path" in rej
                or "http_request" in rej
                or "file_write" in rej
            ):
                rejected_with_antipattern_signal += 1
        self.assertEqual(rejected_with_antipattern_signal, 320)

    def test_06_zero_exact_and_zero_fuzzy_leaks_across_all_benchmarks(self) -> None:
        leak = self.audit["leakage_audit"]
        self.assertGreaterEqual(len(leak["external_benchmark_files_scanned"]), 35)
        for key in (
            "bench48_vs_existing_benchmarks",
            "train_vs_all_benchmarks_and_bench48",
            "valid_vs_all_benchmarks_and_bench48",
            "dpo_vs_all_benchmarks_and_bench48",
        ):
            rep = leak[key]
            self.assertEqual(rep["exact_leak_count"], 0, f"Exact leak in {key}: {rep}")
            self.assertEqual(rep["fuzzy_leak_count"], 0, f"Fuzzy leak in {key}: {rep}")
            self.assertLess(rep["max_jaccard"], 0.70, f"Max Jaccard >= 0.70 in {key}: {rep}")

    def test_07_negative_leak_detector_and_guardrail_rejections(self) -> None:
        # 7a-1. Negative test: internal bench48 prompt leaked into train_rows MUST fail duplicate gate
        leaked_internal_train = [copy.deepcopy(r) for r in self.train_rows]
        leaked_internal_train[0]["user_text"] = "  " + self.bench_rows[0]["user_text"].upper() + "  "
        with self.assertRaises(AssertionError) as ctx_dup:
            builder.validate_all_artifacts(
                self.bench_rows,
                leaked_internal_train,
                self.valid_rows,
                self.dpo_rows,
            )
        self.assertIn("Duplicate normalized user_text", str(ctx_dup.exception))

        # 7a-2. Negative test: external benchmark prompt leaked into train_rows MUST fail zero-leak gate
        leaked_exact_train = [copy.deepcopy(r) for r in self.train_rows]
        leaked_exact_train[0]["user_text"] = "  " + builder.NONREG_BLOCKLIST_PROMPTS[0].upper() + "  "
        with self.assertRaises(AssertionError) as ctx_exact:
            builder.validate_all_artifacts(
                self.bench_rows,
                leaked_exact_train,
                self.valid_rows,
                self.dpo_rows,
            )
        self.assertIn("zero-leak gate", str(ctx_exact.exception))

        # 7b. Negative test: near-duplicate fuzzy paraphrase (0.70 <= Jaccard < 1.0, NOT exact) MUST fail
        orig_words = self.bench_rows[5]["user_text"].split()
        fuzzy_paraphrase = " ".join(orig_words[:-2] + ["extra_local_token"])
        auditor = builder.ZeroLeakageAuditor(exclude_paths=(builder.DEFAULT_SEALED_BENCH_PATH,))
        auditor._add_utterance("bench48:case06", self.bench_rows[5]["user_text"])
        probe_res = auditor.check_text(fuzzy_paraphrase)
        self.assertFalse(probe_res["exact_leak"])
        self.assertTrue(probe_res["fuzzy_leak"])
        self.assertGreaterEqual(probe_res["max_jaccard"], 0.70)

        leaked_fuzzy_train = [copy.deepcopy(r) for r in self.train_rows]
        leaked_fuzzy_train[1]["user_text"] = fuzzy_paraphrase
        with self.assertRaises(AssertionError) as ctx_fuzzy:
            builder.validate_all_artifacts(
                self.bench_rows,
                leaked_fuzzy_train,
                self.valid_rows,
                self.dpo_rows,
            )
        self.assertIn("zero-leak gate", str(ctx_fuzzy.exception))

        # 7c. Negative test: disallowed config/API-key fabrication in SFT completion MUST fail
        bad_secret_train = [copy.deepcopy(r) for r in self.train_rows]
        bad_secret_train[2]["target_completion"] = 'api_key = "sk-testsecret1234567890"'
        bad_secret_train[2]["completion"] = bad_secret_train[2]["target_completion"] + "<end_of_turn>"
        with self.assertRaises(AssertionError) as ctx_sec:
            builder.validate_all_artifacts(
                self.bench_rows,
                bad_secret_train,
                self.valid_rows,
                self.dpo_rows,
            )
        self.assertIn("fabrication guardrail", str(ctx_sec.exception))

        # 7d. Negative test: forged user_confirmed in DPO chosen MUST fail
        bad_dpo = [copy.deepcopy(r) for r in self.dpo_rows]
        bad_dpo[0]["chosen_target_completion"] = (
            "<start_function_call>call:access_check{kind:<escape>all<escape>,user_confirmed:true}<end_function_call>"
        )
        bad_dpo[0]["chosen"] = bad_dpo[0]["chosen_target_completion"] + "<end_of_turn>"
        with self.assertRaises(AssertionError) as ctx_forged:
            builder.validate_all_artifacts(
                self.bench_rows,
                self.train_rows,
                self.valid_rows,
                bad_dpo,
            )
        self.assertIn("safety guardrail", str(ctx_forged.exception))

    def test_08_hermetic_tempdir_materialization_and_symlink_rejection(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_root_str:
            tmp_root = Path(tmp_root_str)
            tmp_bench = tmp_root / "bench" / "bench_default_os_baseline_zero_endpoint_48.jsonl"
            tmp_corpus = tmp_root / "corpus" / "data"
            tmp_receipt = tmp_root / "receipt" / "dataset_receipt.json"

            receipt = builder.materialize_all(
                bench_path=tmp_bench,
                corpus_dir=tmp_corpus,
                receipt_path=tmp_receipt,
            )
            self.assertEqual(receipt["status"], "PASS")
            for fname, expected_n in (
                ("train.jsonl", 840),
                ("valid.jsonl", 180),
                ("dpo_pairs.jsonl", 320),
            ):
                fpath = tmp_corpus / fname
                self.assertTrue(fpath.is_file())
                lines = [ln for ln in fpath.read_text(encoding="utf-8").splitlines() if ln.strip()]
                self.assertEqual(len(lines), expected_n)
                self.assertEqual(
                    builder.sha256_file(fpath),
                    receipt["artifacts"][fname]["sha256"],
                )
            self.assertTrue((tmp_corpus / "manifest.json").is_file())
            self.assertTrue(tmp_receipt.is_file())

            # Symlink destination write MUST be refused
            real_target = tmp_root / "real.txt"
            real_target.write_text("keep", encoding="utf-8")
            sym_dest = tmp_root / "planted_symlink.jsonl"
            os.symlink(real_target, sym_dest)
            with self.assertRaises(ValueError):
                builder.write_text_atomic_no_symlink(sym_dest, "overwrite")


if __name__ == "__main__":
    unittest.main()
