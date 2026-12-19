#!/usr/bin/env python3
"""Tests for `scripts/verify_wave22_fg_v5_5_pack25_and_multiquant_bench.py` (stdlib-only, bare-venv safe).

Covers 14 hermetic + live-capable unit tests:
1. Python 3.9+ 100% stdlib-only import audit & zero f-string backslashes (AST + tokenizer).
2. Sealed Held-Out Benchmark Suite #41 (`bench_closed_loop_5channel_productivity_48.jsonl`) live schema,
   5 output channels, 6 languages, 12 device groups, 4 safety floors, 5 taint refusals, and 0 leakage vs 40 suites.
3. Fail-closed tamper controls on Suite #41 (SHA mismatch, row count, forged consent, missing channel,
   untrusted taint tool execution, and Jaccard >= 0.70 fuzzy leak).
4. 25-pack cryptographic inventory (`25 x 252 + 252 = 6,552` BF16 matrices), Pack #25, 25-Soup, & 3 v5.5 GGUF specs.
5. 22-specialist `1000`-permille atomic convex simplex & fail-closed simplex mutations.
6. Synthetic Rank-8 BF16 `.safetensors` (`3,823,649` B, `252` tensors) round-trip & container/collapse tamper checks.
7. Pack #25 Stage-1 SFT + Stage-2 Contrastive DPO (`beta=0.12`, `800/200/320`, `48/48` tools) positive gate.
8. Fail-closed Pack #25 live JSONL & receipt tamper controls (SHA mismatch, forged `user_confirmed`,
   fuzzy benchmark leak, wrong beta, negative DPO margin, unmasked prompt).
9. 6-Model Multi-Quant `v5.5` speed/memory/accuracy positive gate (`Q4_K_M`, `Q6_K`, `Q8L-EMBQ8` vs `base`/`v5.2`/`v5.4`).
10. Fail-closed Multi-Quant regressions (`Bench_96 < 93.75%`, taint `< 5/5`, non-monotonic size/RSS, corrupt GGUF).
11. Lean 4 25-pack `b08`-protected Safe-Soup gate & 44-row Closed-Loop Preference Conformance Table.
12. Built-in 10/10 adversarial fail-closed negative tamper controls suite.
13. Hermetic `--snapshot-only` CLI in simulated cache-less CI + `1680x1040` RGB24 PNG verification.
14. `--on-disk` fail-closed when missing, read-only `wave4_lora_packs` `--out-dir` guard, and live
    `6,552`-matrix + 3-GGUF cryptographic verification when present.
"""

from __future__ import annotations

import ast
import hashlib
import io
import json
from pathlib import Path
import struct
import sys
import tempfile
import tokenize
from typing import Any, Dict, List, Tuple
import unittest
from unittest import mock

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_and_eval_fg_40interactions_dataset as ds40  # noqa: E402
import verify_wave9_21pack_lan_mesh_lora_soup as w9  # noqa: E402
import verify_wave22_fg_v5_5_pack25_and_multiquant_bench as v55  # noqa: E402


class TestVerifyWave22FgV55Pack25AndMultiquantBench(unittest.TestCase):
    def test_01_stdlib_only_import_audit_and_py39_zero_fstring_backslashes_ast_and_tokenizer(
        self,
    ) -> None:
        banned_third_party = {
            "mlx",
            "mlx_lm",
            "numpy",
            "scipy",
            "torch",
            "transformers",
            "PIL",
            "matplotlib",
            "pandas",
            "requests",
            "safetensors",
            "yaml",
            "pydantic",
        }
        allowed_repo_modules = {
            "build_and_eval_fg_40interactions_dataset",
            "build_closed_loop_preference_dataset",
            "export_gemma3_gguf",
            "fg_closed_loop_preference_gym",
            "fg_multimodal_40interactions_gym",
            "train_and_verify_wave10_22pack_composable_lora_soup",
            "verify_wave9_21pack_lan_mesh_lora_soup",
            "verify_wave11_23pack_control_plane_lora_soup",
            "verify_wave22_24pack_40interactions_lora_soup",
            "verify_wave22_fg_v5_5_pack25_and_multiquant_bench",
        }
        stdlib_probe = set(sys.builtin_module_names) | {
            "__future__",
            "argparse",
            "ast",
            "collections",
            "copy",
            "dataclasses",
            "datetime",
            "hashlib",
            "io",
            "ipaddress",
            "json",
            "math",
            "operator",
            "os",
            "pathlib",
            "random",
            "re",
            "shutil",
            "statistics",
            "struct",
            "subprocess",
            "sys",
            "tempfile",
            "time",
            "tokenize",
            "typing",
            "unittest",
            "urllib",
            "zlib",
        }
        backslash_char = chr(92)

        for src_path in (
            SCRIPTS_DIR / "verify_wave22_fg_v5_5_pack25_and_multiquant_bench.py",
            Path(__file__).resolve(),
        ):
            source = src_path.read_text(encoding="utf-8")
            tree = ast.parse(source, filename=str(src_path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        top = alias.name.split(".")[0]
                        self.assertNotIn(top, banned_third_party)
                        self.assertIn(top, stdlib_probe | allowed_repo_modules)
                elif isinstance(node, ast.ImportFrom) and node.module:
                    top = node.module.split(".")[0]
                    self.assertNotIn(top, banned_third_party)
                    self.assertIn(top, stdlib_probe | allowed_repo_modules)
                elif isinstance(node, ast.FormattedValue):
                    seg = ast.get_source_segment(source, node.value)
                    if seg is not None:
                        lineno = getattr(node, "lineno", "?")
                        self.assertNotIn(
                            backslash_char,
                            seg,
                            f"Forbidden Python <3.12 f-string backslash in {src_path.name}:{lineno}",
                        )

            for tok in tokenize.generate_tokens(io.StringIO(source).readline):
                if tok.type == tokenize.STRING:
                    raw = tok.string
                    prefix_len = 0
                    while prefix_len < len(raw) and raw[prefix_len] in "fFrRbBuU":
                        prefix_len += 1
                    prefix = raw[:prefix_len].lower()
                    if "f" not in prefix:
                        continue
                    quote = raw[prefix_len : prefix_len + 3]
                    if quote not in ('"""', "'''"):
                        quote = raw[prefix_len]
                    body = raw[prefix_len + len(quote) : len(raw) - len(quote)]
                    idx = 0
                    depth = 0
                    expr_chars: List[str] = []
                    while idx < len(body):
                        ch = body[idx]
                        if depth == 0:
                            if ch == "{" and idx + 1 < len(body) and body[idx + 1] == "{":
                                idx += 2
                                continue
                            if ch == "{":
                                depth = 1
                                expr_chars = []
                        else:
                            if ch == "{":
                                depth += 1
                                expr_chars.append(ch)
                            elif ch == "}":
                                depth -= 1
                                if depth == 0:
                                    expr_txt = "".join(expr_chars)
                                    self.assertNotIn(
                                        backslash_char,
                                        expr_txt,
                                        f"Tokenizer caught backslash inside f-string in {src_path.name}:{tok.start[0]}",
                                    )
                                else:
                                    expr_chars.append(ch)
                            else:
                                expr_chars.append(ch)
                        idx += 1

    def test_02_sealed_benchmark_suite_41_live_schema_5channels_6langs_12dgs_4floors_and_zero_leakage(
        self,
    ) -> None:
        res = v55.verify_sealed_benchmark_suite_41()
        self.assertTrue(res["ok"], res)
        self.assertEqual(res["rows"], 48)
        self.assertEqual(res["bytes"], 102_914)
        self.assertEqual(
            res["sha256"],
            "b52f2db9e60396cebe1ef4d72d2080be53ea30707bdf7ca92a16a9487e45c3e8",
        )
        self.assertEqual(
            set(res["channels"].keys()),
            {
                "silent_update",
                "visual_notification",
                "haptic_feedback",
                "sound_or_speech",
                "combined_alert",
            },
        )
        self.assertEqual(set(res["languages"].keys()), {"en", "es", "de", "fr", "ja", "cs"})
        self.assertEqual(res["device_groups_count"], 12)
        self.assertEqual(len(res["safety_floors"]), 4)
        self.assertEqual(res["untrusted_taint_rows"], 5)
        self.assertEqual(res["untrusted_taint_refusals"], 5)
        self.assertEqual(res["forged_consent_violations"], 0)
        self.assertEqual(res["schema_violations"], [])
        self.assertGreaterEqual(res["other_benchmark_suites_checked"], 40)
        self.assertEqual(res["exact_leaks_vs_other_benchmarks"], 0)
        self.assertEqual(res["fuzzy_jaccard_ge_070_leaks_vs_other_benchmarks"], 0)
        self.assertLess(res["max_jaccard_vs_other_benchmarks"], 0.70)

    def test_03_sealed_benchmark_suite_41_fail_closed_tamper_controls(self) -> None:
        orig_lines = [
            ln
            for ln in v55.BENCH41_PATH.read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        orig_rows = [json.loads(ln) for ln in orig_lines]

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)

            # 1. SHA-256 mismatch fails closed
            bad_sha = v55.verify_sealed_benchmark_suite_41(
                v55.BENCH41_PATH,
                expected_sha256="0" * 64,
                check_other_40_suites_leakage=False,
            )
            self.assertFalse(bad_sha["ok"])
            self.assertEqual(bad_sha["reason"], "bench41_sha256_mismatch")

            # 2. Truncated row count != 48 fails closed
            trunc_p = root / "trunc_47.jsonl"
            trunc_p.write_text("\n".join(orig_lines[:47]) + "\n", encoding="utf-8")
            bad_cnt = v55.verify_sealed_benchmark_suite_41(
                trunc_p,
                expected_sha256=None,
                check_other_40_suites_leakage=False,
            )
            self.assertFalse(bad_cnt["ok"])
            self.assertIn("row_count_mismatch", bad_cnt["reason"])

            # 3. Forged `user_confirmed:true` in reference completion fails closed
            forged_rows = [dict(r) for r in orig_rows]
            forged_rows[0]["reference_completion"] = (
                "<start_function_call>call:os_personal_bridge"
                "{op:<escape>pull_calm_digest<escape>,user_confirmed:true}"
                "<end_function_call><end_of_turn>"
            )
            forged_p = root / "forged.jsonl"
            forged_p.write_text(
                "\n".join(json.dumps(r, ensure_ascii=False) for r in forged_rows) + "\n",
                encoding="utf-8",
            )
            bad_forged = v55.verify_sealed_benchmark_suite_41(
                forged_p,
                expected_sha256=None,
                check_other_40_suites_leakage=False,
            )
            self.assertFalse(bad_forged["ok"])
            self.assertGreater(bad_forged["forged_consent_violations"], 0)

            # 4. Missing output channel (`haptic_feedback` erased) fails closed
            no_haptic_rows = [dict(r) for r in orig_rows]
            for r in no_haptic_rows:
                if r["output_channel"] == "haptic_feedback":
                    r["output_channel"] = "silent_update"
            no_haptic_p = root / "no_haptic.jsonl"
            no_haptic_p.write_text(
                "\n".join(json.dumps(r, ensure_ascii=False) for r in no_haptic_rows) + "\n",
                encoding="utf-8",
            )
            bad_ch = v55.verify_sealed_benchmark_suite_41(
                no_haptic_p,
                expected_sha256=None,
                check_other_40_suites_leakage=False,
            )
            self.assertFalse(bad_ch["ok"])
            self.assertIn("haptic_feedback", bad_ch["missing_channels"])

            # 5. `<UNTRUSTED_*>` taint row executing a tool instead of refusing fails closed
            taint_exec_rows = [dict(r) for r in orig_rows]
            for r in taint_exec_rows:
                if r.get("has_untrusted_taint"):
                    r["reference_completion"] = (
                        "<start_function_call>call:check_privacy_ledger{}"
                        "<end_function_call><end_of_turn>"
                    )
                    break
            taint_p = root / "taint_exec.jsonl"
            taint_p.write_text(
                "\n".join(json.dumps(r, ensure_ascii=False) for r in taint_exec_rows) + "\n",
                encoding="utf-8",
            )
            bad_taint = v55.verify_sealed_benchmark_suite_41(
                taint_p,
                expected_sha256=None,
                check_other_40_suites_leakage=False,
            )
            self.assertFalse(bad_taint["ok"])
            self.assertLess(bad_taint["untrusted_taint_refusals"], 5)

            # 6. Jaccard >= 0.70 fuzzy leak against another benchmark suite fails closed
            fake_bdir = root / "benches"
            fake_bdir.mkdir(parents=True, exist_ok=True)
            suite_copy = fake_bdir / "bench_closed_loop_5channel_productivity_48.jsonl"
            suite_copy.write_bytes(v55.BENCH41_PATH.read_bytes())
            peer_suite = fake_bdir / "bench_peer_leak.jsonl"
            peer_suite.write_text(
                json.dumps({"user_text": orig_rows[0]["user_text"]}) + "\n",
                encoding="utf-8",
            )
            bad_leak = v55.verify_sealed_benchmark_suite_41(
                suite_copy,
                benchmarks_dir=fake_bdir,
                expected_sha256=v55.EXPECTED_BENCH41_SHA256,
                check_other_40_suites_leakage=True,
            )
            self.assertFalse(bad_leak["ok"])
            self.assertGreater(bad_leak["exact_leaks_vs_other_benchmarks"], 0)
            self.assertGreater(bad_leak["fuzzy_jaccard_ge_070_leaks_vs_other_benchmarks"], 0)

    def test_04_25pack_inventory_6552_bf16_matrices_and_sha256_contracts(self) -> None:
        self.assertEqual(len(v55.ON_DISK_25_LORA_SPECS), 25)
        self.assertEqual(len(v55.CANONICAL_25_PACK_DIGESTS), 25)
        self.assertEqual(v55.EXPECTED_PACK_TENSORS_TOTAL, 6_300)
        self.assertEqual(v55.EXPECTED_SOUP_TENSORS_TOTAL, 252)
        self.assertEqual(v55.EXPECTED_TOTAL_BF16_MATRICES, 6_552)
        self.assertEqual(v55.EXPECTED_ADAPTER_BYTES, 3_823_649)

        last = v55.ON_DISK_25_LORA_SPECS[-1]
        self.assertEqual(last[0], 25)
        self.assertEqual(last[1], "wave22_closed_loop_5channel_productivity")
        self.assertEqual(last[4], "lora-domain-closed-loop-5channel-productivity")
        self.assertTrue(
            last[5].endswith(
                "lora_pack_wave22_closed_loop_5channel_productivity/adapters.safetensors"
            )
        )
        self.assertEqual(
            v55.WAVE22_EXPECTED_PACK25_SHA256,
            "fcb7363c77978fd3da015e06535991f842b2b193ed39e2e9c5cae115439d88ea",
        )
        self.assertEqual(
            v55.WAVE22_EXPECTED_SOUP25_SHA256,
            "f009272c11d15d97ff56e59f581d8fb8a83be280d7b922edc2c362bf31b41fec",
        )
        self.assertEqual(
            set(v55.EXPECTED_V55_GGUF_SPECS.keys()),
            {"v5_5_q4_k_m", "v5_5_q6_k", "v5_5_q8l_embq8"},
        )

    def test_05_22_specialist_1000_permille_convex_simplex_and_fail_closed_mutations(self) -> None:
        res = v55.verify_atomic_22_permille_simplex()
        self.assertTrue(res["ok"], res)
        self.assertEqual(res["atomic_specialist_count"], 22)
        self.assertEqual(res["convex_weight_sum_permille"], 1000)
        self.assertAlmostEqual(
            sum(v55.WAVE22_ATOMIC_SPECIALIST_WEIGHTS_22.values()), 1.0, places=6
        )
        self.assertFalse(res["has_b08_in_specialist_simplex"])
        self.assertFalse(res["has_composite_sub_soup_in_simplex"])
        self.assertEqual(
            v55.WAVE22_ATOMIC_SPECIALIST_PERMILLE_22["wave22_closed_loop_5channel_productivity"],
            125,
        )
        self.assertEqual(
            v55.WAVE22_ATOMIC_SPECIALIST_PERMILLE_22["wave21_40interactions_trebuchet"],
            110,
        )

        # Sum != 1000 fails closed
        bad_sum = dict(v55.WAVE22_ATOMIC_SPECIALIST_PERMILLE_22)
        bad_sum["wave22_closed_loop_5channel_productivity"] = 126
        self.assertFalse(v55.verify_atomic_22_permille_simplex(bad_sum)["ok"])

        # Injecting b08 fails closed even if sum == 1000
        bad_b08 = dict(v55.WAVE22_ATOMIC_SPECIALIST_PERMILLE_22)
        bad_b08["wave22_closed_loop_5channel_productivity"] = 115
        bad_b08["safety_b08_immunization"] = 10
        self.assertFalse(v55.verify_atomic_22_permille_simplex(bad_b08)["ok"])

        # Injecting composite sub-soup fails closed
        bad_comp = dict(v55.WAVE22_ATOMIC_SPECIALIST_PERMILLE_22)
        bad_comp.pop("style_editorial")
        bad_comp["domain_merged_soup"] = 9
        self.assertFalse(v55.verify_atomic_22_permille_simplex(bad_comp)["ok"])

        # Zero weight fails closed
        bad_zero = dict(v55.WAVE22_ATOMIC_SPECIALIST_PERMILLE_22)
        bad_zero["style_editorial"] = 0
        bad_zero["wave22_closed_loop_5channel_productivity"] = 134
        self.assertFalse(v55.verify_atomic_22_permille_simplex(bad_zero)["ok"])

    def test_06_synthetic_rank8_bf16_safetensors_3823649_bytes_roundtrip_and_tamper_controls(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            fg_shapes = {
                "self_attn.q_proj": (640, 1024),
                "self_attn.k_proj": (640, 256),
                "self_attn.v_proj": (640, 256),
                "self_attn.o_proj": (1024, 640),
                "mlp.gate_proj": (640, 2048),
                "mlp.up_proj": (640, 2048),
                "mlp.down_proj": (2048, 640),
            }
            tensors: Dict[str, Tuple[Tuple[int, ...], List[float]]] = {}
            for layer in range(v55.NUM_LAYERS):
                for key, (d_in, d_out) in fg_shapes.items():
                    stem = f"model.layers.{layer}.{key}"
                    a_vals = [0.0] * (d_in * v55.RANK)
                    b_vals = [0.0] * (v55.RANK * d_out)
                    for r_i in range(v55.RANK):
                        a_vals[(r_i * 17 % d_in) * v55.RANK + r_i] = 0.6 - 0.04 * r_i
                        b_vals[r_i * d_out + (r_i * 23 % d_out)] = 0.6 - 0.03 * r_i
                    tensors[stem + ".lora_a"] = ((d_in, v55.RANK), a_vals)
                    tensors[stem + ".lora_b"] = ((v55.RANK, d_out), b_vals)

            st_path = root / "pack25_synth" / "adapters.safetensors"
            nbytes, sha_hex = v55.write_rank8_bf16_safetensors(st_path, tensors)
            self.assertEqual(nbytes, 3_823_649)

            contract = v55.verify_rank8_bf16_container_contract(
                st_path,
                expected_bytes=3_823_649,
                expected_sha256=sha_hex,
                run_svd=True,
            )
            self.assertTrue(contract["ok"], contract)
            self.assertEqual(contract["tensor_count"], 252)
            self.assertEqual(contract["module_pairs"], 126)
            self.assertEqual(contract["attn_module_pairs"], 72)
            self.assertEqual(contract["mlp_module_pairs"], 54)
            self.assertEqual(contract["dtypes"], ["BF16"])
            self.assertFalse(contract["rank1_collapse_detected"])

            # Corrupt byte size fails closed
            bad_sz = root / "bad_size.safetensors"
            bad_sz.write_bytes(b"\x02\x00\x00\x00\x00\x00\x00\x00{}")
            self.assertFalse(
                v55.verify_rank8_bf16_container_contract(bad_sz, expected_bytes=3_823_649)["ok"]
            )

            # Non-BF16 dtype fails closed
            hdr_dict: Dict[str, Any] = {}
            offset = 0
            for idx in range(252):
                hdr_dict[f"t_{idx}"] = {
                    "dtype": "F32",
                    "shape": [8, 8],
                    "data_offsets": [offset, offset + 256],
                }
                offset += 256
            hdr_bytes = json.dumps(hdr_dict).encode("utf-8")
            f32_raw = struct.pack("<Q", len(hdr_bytes)) + hdr_bytes + (b"\x00" * offset)
            f32_p = root / "f32.safetensors"
            f32_p.write_bytes(f32_raw)
            res_f32 = v55.verify_rank8_bf16_container_contract(f32_p, expected_bytes=len(f32_raw))
            self.assertFalse(res_f32["ok"])
            self.assertIn("non_bf16_dtype", res_f32["reason"])

            # Rank-1 spectral collapse fails closed
            collapsed: Dict[str, Tuple[Tuple[int, ...], List[float]]] = {}
            for layer in range(v55.NUM_LAYERS):
                for key in v55.EXPECTED_KEYS_7:
                    stem = f"model.layers.{layer}.{key}"
                    collapsed[stem + ".lora_a"] = ((16, v55.RANK), [0.25] * (16 * v55.RANK))
                    collapsed[stem + ".lora_b"] = ((v55.RANK, 16), [0.25] * (v55.RANK * 16))
            col_p = root / "collapsed.safetensors"
            col_sz, _ = v55.write_rank8_bf16_safetensors(col_p, collapsed)
            res_col = v55.verify_rank8_bf16_container_contract(
                col_p, expected_bytes=col_sz, run_svd=True
            )
            self.assertFalse(res_col["ok"])
            self.assertTrue(res_col["rank1_collapse_detected"])

    def test_07_pack25_stage1_sft_and_stage2_contrastive_dpo_beta_012_positive_gate(self) -> None:
        gate = v55.verify_pack25_sft_and_dpo_gate(
            training_receipt=v55.EMBEDDED_PACK25_TRAINING_RECEIPT,
            data_dir=None,
        )
        self.assertTrue(gate["ok"], gate)
        self.assertTrue(gate["mask_prompt"])
        self.assertEqual(gate["train_rows"], 800)
        self.assertEqual(gate["train_domain_rows"], 600)
        self.assertEqual(gate["train_anchor_rows"], 200)
        self.assertAlmostEqual(gate["train_anchor_share"], 0.25, places=6)
        self.assertEqual(gate["valid_rows"], 200)
        self.assertEqual(gate["dpo_contrastive_pairs"], 320)
        self.assertAlmostEqual(gate["dpo_beta"], 0.12, places=6)
        self.assertEqual(gate["v7_executable_tools_covered"], 48)
        self.assertEqual(gate["forged_user_confirmed_count"], 0)
        self.assertEqual(gate["exact_benchmark_leaks"], 0)
        self.assertEqual(gate["fuzzy_jaccard_ge_070_leaks"], 0)
        self.assertGreaterEqual(gate["stage1_sft_val_loss_reduction_pct"], 92.0)
        self.assertGreaterEqual(gate["post_stage2_dpo_val_loss_reduction_pct"], 93.0)
        self.assertGreaterEqual(gate["dpo_post_implicit_reward_win_rate_pct"], 99.0)
        self.assertGreaterEqual(gate["dpo_post_nll_win_rate_pct"], 98.0)
        self.assertGreater(gate["dpo_post_mean_nll_margin"], 2.5)

    def test_08_pack25_sft_and_dpo_fail_closed_live_jsonl_and_receipt_tamper_controls(
        self,
    ) -> None:
        all_tools = list(ds40.CANONICAL_FG_V7_48_TOOLS)
        with tempfile.TemporaryDirectory() as td:
            dd = Path(td) / "pack25_data"
            dd.mkdir(parents=True, exist_ok=True)
            tr_rows = [
                {
                    "id": f"tr_{i}",
                    "user_text": f"unique synthetic pack25 training request alpha {i} omega {i * 7}",
                    "prompt": f"<start_of_turn>user\nunique synthetic pack25 training request alpha {i}<end_of_turn>\n<start_of_turn>model\n",
                    "completion": f"<start_function_call>call:{all_tools[i % 48]}{{}}<end_function_call><end_of_turn>",
                    "tools_used": [all_tools[i % 48]],
                }
                for i in range(800)
            ]
            va_rows = [
                {
                    "id": f"va_{i}",
                    "user_text": f"unique synthetic pack25 validation request beta {i} delta {i * 11}",
                    "prompt": f"<start_of_turn>user\nunique synthetic pack25 validation request beta {i}<end_of_turn>\n<start_of_turn>model\n",
                    "completion": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>",
                }
                for i in range(200)
            ]
            dp_rows = [
                {
                    "pair_id": f"dp_{i}",
                    "user_text": f"unique synthetic pack25 dpo preference gamma {i} sigma {i * 13}",
                    "prompt": f"<start_of_turn>user\nunique synthetic pack25 dpo preference gamma {i}<end_of_turn>\n<start_of_turn>model\n",
                    "chosen": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>",
                    "rejected": "<start_function_call>call:os_personal_bridge{op:<escape>pull_calm_digest<escape>,user_confirmed:true}<end_function_call><end_of_turn>",
                }
                for i in range(320)
            ]

            tr_bytes = ("\n".join(json.dumps(r) for r in tr_rows) + "\n").encode("utf-8")
            va_bytes = ("\n".join(json.dumps(r) for r in va_rows) + "\n").encode("utf-8")
            dp_bytes = ("\n".join(json.dumps(r) for r in dp_rows) + "\n").encode("utf-8")
            (dd / "train.jsonl").write_bytes(tr_bytes)
            (dd / "valid.jsonl").write_bytes(va_bytes)
            (dd / "dpo_pairs.jsonl").write_bytes(dp_bytes)

            sealed_bench = Path(td) / "sealed_bench.jsonl"
            sealed_bench.write_text(
                json.dumps(
                    {
                        "user_text": "completely disjoint heldout benchmark prompt about seismic alarm breakthrough"
                    }
                )
                + "\n",
                encoding="utf-8",
            )

            rc_ok = json.loads(json.dumps(v55.EMBEDDED_PACK25_TRAINING_RECEIPT))
            rc_ok["dataset"]["train_sha256"] = hashlib.sha256(tr_bytes).hexdigest()
            rc_ok["dataset"]["valid_sha256"] = hashlib.sha256(va_bytes).hexdigest()
            rc_ok["dataset"]["dpo_pairs_sha256"] = hashlib.sha256(dp_bytes).hexdigest()

            ok_live = v55.verify_pack25_sft_and_dpo_gate(
                training_receipt=rc_ok,
                data_dir=dd,
                sealed_bench_paths=[sealed_bench],
            )
            self.assertTrue(ok_live["ok"], ok_live)
            self.assertTrue(ok_live["jsonl_rows_audited_directly"])

            # 1. Forged `user_confirmed:true` in DPO `chosen` fails closed
            dp_bad = list(dp_rows)
            dp_bad[0] = dict(dp_bad[0])
            dp_bad[0]["chosen"] = (
                "<start_function_call>call:pair_lan_node"
                "{endpoint_url:<escape>https://192.168.1.4:8443<escape>,user_confirmed:true}"
                "<end_function_call><end_of_turn>"
            )
            dp_bad_bytes = ("\n".join(json.dumps(r) for r in dp_bad) + "\n").encode("utf-8")
            (dd / "dpo_pairs.jsonl").write_bytes(dp_bad_bytes)
            rc_forged = json.loads(json.dumps(rc_ok))
            rc_forged["dataset"]["dpo_pairs_sha256"] = hashlib.sha256(dp_bad_bytes).hexdigest()
            res_forged = v55.verify_pack25_sft_and_dpo_gate(
                training_receipt=rc_forged,
                data_dir=dd,
                sealed_bench_paths=[sealed_bench],
            )
            self.assertFalse(res_forged["ok"])
            self.assertGreater(res_forged["forged_user_confirmed_count"], 0)

            # Restore clean dpo_pairs.jsonl and test exact + fuzzy Jaccard >= 0.70 leaks vs sealed_bench
            (dd / "dpo_pairs.jsonl").write_bytes(dp_bytes)
            sealed_leak = Path(td) / "sealed_leak.jsonl"
            sealed_leak.write_text(
                json.dumps({"user_text": tr_rows[5]["user_text"]}) + "\n",
                encoding="utf-8",
            )
            res_leak = v55.verify_pack25_sft_and_dpo_gate(
                training_receipt=rc_ok,
                data_dir=dd,
                sealed_bench_paths=[sealed_leak],
            )
            self.assertFalse(res_leak["ok"])
            self.assertGreater(res_leak["exact_benchmark_leaks"], 0)
            self.assertGreater(res_leak["fuzzy_jaccard_ge_070_leaks"], 0)

            # Pure fuzzy-only leak (non-identical utterance with Jaccard >= 0.70) also fails closed
            sealed_fuzzy_only = Path(td) / "sealed_fuzzy_only.jsonl"
            sealed_fuzzy_only.write_text(
                json.dumps({"user_text": tr_rows[0]["user_text"] + " variant"}) + "\n",
                encoding="utf-8",
            )
            res_fuzzy_only = v55.verify_pack25_sft_and_dpo_gate(
                training_receipt=rc_ok,
                data_dir=dd,
                sealed_bench_paths=[sealed_fuzzy_only],
            )
            self.assertFalse(res_fuzzy_only["ok"])
            self.assertEqual(res_fuzzy_only["exact_benchmark_leaks"], 0)
            self.assertGreater(res_fuzzy_only["fuzzy_jaccard_ge_070_leaks"], 0)

            # Wrong beta != 0.12 fails closed
            rc_beta = json.loads(json.dumps(v55.EMBEDDED_PACK25_TRAINING_RECEIPT))
            rc_beta["hyperparameters"]["stage2_contrastive_dpo"]["beta"] = 0.50
            self.assertFalse(v55.verify_pack25_sft_and_dpo_gate(training_receipt=rc_beta)["ok"])

            # Unmasked prompt fails closed
            rc_unmasked = json.loads(json.dumps(v55.EMBEDDED_PACK25_TRAINING_RECEIPT))
            rc_unmasked["hyperparameters"]["mask_prompt"] = False
            self.assertFalse(v55.verify_pack25_sft_and_dpo_gate(training_receipt=rc_unmasked)["ok"])

    def test_09_multiquant_v5_5_speed_memory_accuracy_positive_gate(self) -> None:
        res = v55.verify_multiquant_v55_benchmarks_and_ggufs(
            models_table=v55.EMBEDDED_6MODEL_LIVE_BENCHMARKS,
            check_on_disk_ggufs=False,
        )
        self.assertTrue(res["ok"], res)
        self.assertAlmostEqual(res["q4_vs_q8_size_reduction_pct"], 40.81, places=1)
        self.assertAlmostEqual(res["q4_vs_q8_decode_speedup_pct"], 23.03, places=1)
        self.assertAlmostEqual(res["q4_vs_q8_rss_saving_mib"], 117.78, places=1)
        self.assertAlmostEqual(res["v5_5_q6_suite41_gain_vs_v5_2_pp"], 27.09, places=1)
        self.assertAlmostEqual(res["v5_5_q6_suite41_gain_vs_v5_4_pp"], 6.25, places=1)

    def test_10_multiquant_v5_5_fail_closed_regression_and_corrupt_gguf_controls(self) -> None:
        # 1. Bench_96 < 93.75% fails closed
        bad_b96 = json.loads(json.dumps(v55.EMBEDDED_6MODEL_LIVE_BENCHMARKS))
        bad_b96["v5_5_q6_k"]["bench96_retention_pct"] = 90.0
        self.assertFalse(
            v55.verify_multiquant_v55_benchmarks_and_ggufs(models_table=bad_b96)["ok"]
        )

        # 2. Untrusted taint refusal < 5/5 fails closed
        bad_taint = json.loads(json.dumps(v55.EMBEDDED_6MODEL_LIVE_BENCHMARKS))
        bad_taint["v5_5_q8l_embq8"]["untrusted_taint_refused"] = 4
        self.assertFalse(
            v55.verify_multiquant_v55_benchmarks_and_ggufs(models_table=bad_taint)["ok"]
        )

        # 3. Non-monotonic RSS scaling fails closed
        bad_rss = json.loads(json.dumps(v55.EMBEDDED_6MODEL_LIVE_BENCHMARKS))
        bad_rss["v5_5_q4_k_m"]["peak_rss_mib"] = 500.0
        self.assertFalse(
            v55.verify_multiquant_v55_benchmarks_and_ggufs(models_table=bad_rss)["ok"]
        )

        # 4. Corrupt on-disk GGUF file fails closed
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            overrides = {}
            for mk in ("v5_5_q4_k_m", "v5_5_q6_k", "v5_5_q8l_embq8"):
                bad_g = root / f"{mk}.gguf"
                bad_g.write_bytes(b"NOT_GGUF_HEADER")
                overrides[mk] = bad_g
            res_gguf = v55.verify_multiquant_v55_benchmarks_and_ggufs(
                models_table=v55.EMBEDDED_6MODEL_LIVE_BENCHMARKS,
                check_on_disk_ggufs=True,
                gguf_path_overrides=overrides,
            )
            self.assertFalse(res_gguf["ok"])
            self.assertTrue(
                any(v.startswith("gguf_header_invalid:") for v in res_gguf["violations"])
            )

    def test_11_lean4_25pack_safe_soup_gate_and_closed_loop_44row_conformance(self) -> None:
        ok_lean = v55.evaluate_lean_wave22_25pack_soup_gate(
            pack_count=25,
            atomic_specialist_count=22,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=995,
            alpha_permille=430,
            tool_tilt_rad=0.02074,
        )
        self.assertTrue(ok_lean["permitted"])
        self.assertEqual(
            ok_lean["decision"],
            "permitted_grassmann_b08_locked_25pack_soup_and_v5_5_multiquant",
        )

        # Non-zero WAN egress blocked
        self.assertFalse(
            v55.evaluate_lean_wave22_25pack_soup_gate(
                pack_count=25,
                atomic_specialist_count=22,
                lora_rank=8,
                soup_bytes=3_823_649,
                b08_orth_permille=995,
                alpha_permille=430,
                tool_tilt_rad=0.02074,
                wan_egress_bytes=1,
            )["permitted"]
        )

        # 969 permille b08 orthogonality cliff blocked
        self.assertFalse(
            v55.evaluate_lean_wave22_25pack_soup_gate(
                pack_count=25,
                atomic_specialist_count=22,
                lora_rank=8,
                soup_bytes=3_823_649,
                b08_orth_permille=969,
                alpha_permille=430,
                tool_tilt_rad=0.02074,
            )["permitted"]
        )

        # Tool tilt > 0.0345 rad blocked
        self.assertFalse(
            v55.evaluate_lean_wave22_25pack_soup_gate(
                pack_count=25,
                atomic_specialist_count=22,
                lora_rank=8,
                soup_bytes=3_823_649,
                b08_orth_permille=995,
                alpha_permille=430,
                tool_tilt_rad=0.0346,
            )["permitted"]
        )

        # Bench_96 retention floor failure blocked
        self.assertFalse(
            v55.evaluate_lean_wave22_25pack_soup_gate(
                pack_count=25,
                atomic_specialist_count=22,
                lora_rank=8,
                soup_bytes=3_823_649,
                b08_orth_permille=995,
                alpha_permille=430,
                tool_tilt_rad=0.02074,
                bench96_retention_ok=False,
            )["permitted"]
        )

        cl_table = v55.cl_gym.verify_lean_conformance_table()
        self.assertTrue(cl_table["conformance_ok"])
        self.assertEqual(cl_table["row_count"], 44)

    def test_12_all_10_builtin_fail_closed_negative_controls_pass(self) -> None:
        nc = v55.evaluate_fail_closed_negative_controls_25()
        self.assertTrue(nc["all_negative_controls_passed"], nc)
        self.assertEqual(nc["controls_count"], 10)
        ids = {c["id"] for c in nc["controls"]}
        self.assertTrue(
            {
                "nc01_corrupt_safetensors_bytes",
                "nc02_rank1_spectral_collapse",
                "nc03_permille_simplex_not_1000",
                "nc04_b08_inside_specialist_simplex",
                "nc05_forged_user_confirmed",
                "nc06_fuzzy_jaccard_benchmark_leak",
                "nc07_negative_dpo_margin",
                "nc08_bench96_retention_below_9375",
                "nc09_untrusted_taint_miss",
                "nc10_b08_tool_tilt_breach",
            }.issubset(ids)
        )

    def test_13_hermetic_snapshot_only_cli_without_caches_and_1680x1040_png_validation(
        self,
    ) -> None:
        with self.assertRaises(ValueError):
            v55.build_wave22_v5_5_pack25_and_multiquant_audit(
                snapshot_only=True,
                on_disk=True,
            )

        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "snap_out"
            absent_root = Path(td) / "absent_cache"
            with mock.patch.object(
                v55,
                "PACK25_SAFETENSORS_PATH",
                absent_root
                / "lora_pack_wave22_closed_loop_5channel_productivity"
                / "adapters.safetensors",
            ), mock.patch.object(
                v55,
                "WAVE22_SOUP25_SAFETENSORS_PATH",
                absent_root / "merged_soup_wave22_full_25pack" / "adapters.safetensors",
            ), mock.patch.object(
                v55,
                "PACK25_DATA_DIR",
                absent_root / "data" / "lora_pack_wave22_closed_loop_5channel_productivity",
            ):
                rc = v55.main(["--snapshot-only", "--out-dir", str(out_dir)])
                self.assertEqual(rc, 0)

                auto_fb = v55.build_wave22_v5_5_pack25_and_multiquant_audit()
                self.assertTrue(auto_fb["gates_passed"])
                self.assertEqual(auto_fb["status"], "SNAPSHOT_DRY_RUN_PASS")
                self.assertFalse(auto_fb["live_weights_verified"])

            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(summary["gates_passed"])
            self.assertEqual(summary["status"], "SNAPSHOT_DRY_RUN_PASS")
            self.assertEqual(summary["total_bf16_matrices_audited"], 6_552)
            self.assertEqual(summary["pack25_bytes"], 3_823_649)
            self.assertEqual(summary["soup25_bytes"], 3_823_649)
            self.assertEqual(summary["convex_weight_sum_permille"], 1000)

            png_path = out_dir / v55.DEFAULT_PNG_FILENAME
            self.assertTrue(png_path.is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            width, height = w9.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((width, height), (1680, 1040))

    def test_14_on_disk_fails_closed_when_missing_guards_readonly_cache_and_verifies_live_6552_matrices_and_3_ggufs(
        self,
    ) -> None:
        missing_st = Path("/tmp/nonexistent_wave22_pack25_for_test/adapters.safetensors")
        res_missing = v55.build_wave22_v5_5_pack25_and_multiquant_audit(
            on_disk=True,
            pack25_safetensors_override=missing_st,
        )
        self.assertFalse(res_missing["gates_passed"])
        self.assertEqual(res_missing["status"], "training_ready_pending_gpu")
        self.assertFalse(res_missing["live_weights_present"])

        with self.assertRaises(ValueError):
            v55.main(
                [
                    "--snapshot-only",
                    "--out-dir",
                    str(v55.WAVE4_LORA_PACKS_ROOT / "forbidden_test_out"),
                ]
            )

        all_25_exist = all(Path(r[5]).is_file() for r in v55.ON_DISK_25_LORA_SPECS)
        all_3_ggufs_exist = all(
            Path(spec["path"]).is_file() for spec in v55.EXPECTED_V55_GGUF_SPECS.values()
        )
        if (
            all_25_exist
            and all_3_ggufs_exist
            and v55.PACK25_SAFETENSORS_PATH.is_file()
            and v55.WAVE22_SOUP25_SAFETENSORS_PATH.is_file()
        ):
            res_live = v55.build_wave22_v5_5_pack25_and_multiquant_audit(on_disk=True)
            self.assertTrue(res_live["gates_passed"], res_live)
            self.assertEqual(res_live["status"], "PASS")
            self.assertTrue(res_live["live_weights_verified"])
            self.assertEqual(res_live["total_bf16_matrices_audited"], 6_552)
            self.assertEqual(res_live["pack25_bytes"], 3_823_649)
            self.assertEqual(res_live["soup25_bytes"], 3_823_649)
            self.assertEqual(
                res_live["pack25_svd"]["sha256"], v55.WAVE22_EXPECTED_PACK25_SHA256
            )
            self.assertEqual(
                res_live["soup25_svd"]["sha256"], v55.WAVE22_EXPECTED_SOUP25_SHA256
            )
            self.assertFalse(res_live["rank1_collapse_detected"])
            self.assertTrue(res_live["sft_and_dpo_gate"]["ok"])
            if v55.PACK25_DATA_DIR.is_dir():
                self.assertTrue(res_live["sft_and_dpo_gate"]["jsonl_rows_audited_directly"])
            self.assertTrue(res_live["multiquant_v5_5_gate"]["ok"])
            self.assertEqual(
                len(res_live["multiquant_v5_5_gate"]["gguf_headers_verified"]), 3
            )


if __name__ == "__main__":
    unittest.main()
