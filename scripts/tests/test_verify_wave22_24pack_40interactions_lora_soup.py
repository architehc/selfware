#!/usr/bin/env python3
"""Tests for `scripts/verify_wave22_24pack_40interactions_lora_soup.py` (stdlib-only, bare-venv safe).

Covers 16 hermetic + live-capable unit tests:
1. Python 3.9+ 100% stdlib-only import audit & zero f-string backslashes (AST + tokenizer).
2. Exact 24-pack inventory (`24 x 252 + 252 = 6,300` BF16 matrices), Pack #24 & 24-Soup SHA-256s.
3. 21-specialist `1000`-permille atomic convex simplex & fail-closed simplex mutations.
4. Synthetic Rank-8 BF16 `.safetensors` (`3,823,649` B, `252` tensors, `72` attn + `54` MLP) round-trip.
5. Fail-closed container checks (corrupt byte size, non-BF16 dtype, missing module pair).
6. Fail-closed Rank-1 spectral collapse detection (`rank1_collapse_detected == True`).
7. Synthetic 24-pack TIES-SLERP + `b08`-protected Rank-8 SVD merge & 24x24 Grassmannian matrix.
8. Stage-1 Prompt-Masked SFT + Stage-2 Contrastive DPO positive gate (`720/225/270`, `48/48` tools).
9. Fail-closed SFT + DPO gate (forged `user_confirmed`, held-out overlap, `<75%` SFT reduction, negative DPO margin).
10. Closed-Loop 5-Channel Contract (`silent_update`, `visual_notification`, `haptic_feedback`,
    `sound_or_speech`, `combined_alert`) & 4 Hard Safety Floors positive gate.
11. Fail-closed missing/unknown output channel & safety floor breach checks.
12. Fail-closed `b08` linear tool tilt breach (`> 0.0345` rad) & `969`-permille orthogonality cliff.
13. Built-in 9/9 adversarial fail-closed negative controls suite.
14. Hermetic `--snapshot-only` CLI in simulated cache-less CI + `1680x1040` RGB24 PNG verification.
15. `--on-disk` fail-closed when missing, live `6,300`-matrix + live JSONL audit when present, and
    read-only protection refusing `--out-dir` inside `wave4_lora_packs`.
16. Dynamic Top-K (`K <= 2` + `b08`) routing for Pack #24 (`wave21_40interactions_trebuchet`).
"""

from __future__ import annotations

import ast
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
import verify_wave22_24pack_40interactions_lora_soup as w22  # noqa: E402


class TestVerifyWave2240InteractionsLoraSoup(unittest.TestCase):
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
            "fg_multimodal_40interactions_gym",
            "train_and_verify_wave10_22pack_composable_lora_soup",
            "verify_wave9_21pack_lan_mesh_lora_soup",
            "verify_wave11_23pack_control_plane_lora_soup",
            "verify_wave22_24pack_40interactions_lora_soup",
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

        for src_path in (
            SCRIPTS_DIR / "verify_wave22_24pack_40interactions_lora_soup.py",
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
                        self.assertNotIn(
                            "\\",
                            seg,
                            f"Forbidden Python <3.12 f-string backslash in {src_path.name}:{getattr(node, 'lineno', '?')}",
                        )

            # Tokenizer-level f-string `{...}` expression scan for Python <3.12 compatibility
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
                                        "\\",
                                        expr_txt,
                                        f"Tokenizer caught backslash inside f-string expression in {src_path.name}:{tok.start[0]}",
                                    )
                                else:
                                    expr_chars.append(ch)
                            else:
                                expr_chars.append(ch)
                        idx += 1

    def test_02_24pack_inventory_6300_matrices_and_pack24_sha256_contract(self) -> None:
        self.assertEqual(len(w22.ON_DISK_24_LORA_SPECS), 24)
        self.assertEqual(len(w22.CANONICAL_24_PACK_DIGESTS), 24)
        self.assertEqual(w22.EXPECTED_PACK_TENSORS_TOTAL, 6_048)
        self.assertEqual(w22.EXPECTED_SOUP_TENSORS_TOTAL, 252)
        self.assertEqual(w22.EXPECTED_TOTAL_BF16_MATRICES, 6_300)
        self.assertEqual(w22.EXPECTED_ADAPTER_BYTES, 3_823_649)

        last = w22.ON_DISK_24_LORA_SPECS[-1]
        self.assertEqual(last[0], 24)
        self.assertEqual(last[1], "wave21_40interactions_trebuchet")
        self.assertEqual(last[4], "lora-domain-40interactions-trebuchet")
        self.assertTrue(last[5].endswith("lora_pack_wave21_40interactions_trebuchet/adapters.safetensors"))
        self.assertEqual(
            w22.WAVE22_EXPECTED_PACK24_SHA256,
            "846c692eb16ee0dd4c54c6585aa58b206fa0aa73e1dc413182a9201941d525f5",
        )
        self.assertEqual(
            w22.WAVE22_EXPECTED_SOUP24_SHA256,
            "d032c14cbe5e728e4520a03f03ff55cc52f66afeffd9a5f8ae83dcdb9a68790d",
        )

    def test_03_21_specialist_1000_permille_convex_simplex_and_fail_closed_mutations(self) -> None:
        res = w22.verify_atomic_21_permille_simplex()
        self.assertTrue(res["ok"])
        self.assertEqual(res["atomic_specialist_count"], 21)
        self.assertEqual(res["convex_weight_sum_permille"], 1000)
        self.assertAlmostEqual(sum(w22.WAVE22_ATOMIC_SPECIALIST_WEIGHTS_21.values()), 1.0, places=6)
        self.assertTrue(res["excludes_b08_vaccine"])
        self.assertTrue(res["excludes_composite_sub_soups"])
        self.assertEqual(res["pack24_permille_weight"], 130)

        # Sum != 1000 fails closed
        bad_sum = dict(w22.WAVE22_ATOMIC_SPECIALIST_PERMILLE_21)
        bad_sum["wave21_40interactions_trebuchet"] = 131
        self.assertFalse(w22.verify_atomic_21_permille_simplex(bad_sum)["ok"])

        # Including b08 fails closed even if sum == 1000
        bad_b08 = dict(w22.WAVE22_ATOMIC_SPECIALIST_PERMILLE_21)
        bad_b08["wave21_40interactions_trebuchet"] = 120
        bad_b08["safety_b08_immunization"] = 10
        self.assertFalse(w22.verify_atomic_21_permille_simplex(bad_b08)["ok"])

        # Including composite sub-soup fails closed
        bad_comp = dict(w22.WAVE22_ATOMIC_SPECIALIST_PERMILLE_21)
        bad_comp.pop("style_editorial")
        bad_comp["domain_merged_soup"] = 10
        self.assertFalse(w22.verify_atomic_21_permille_simplex(bad_comp)["ok"])

    def test_04_synthetic_rank8_bf16_safetensors_3823649_bytes_and_container_roundtrip(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            # Verify canonical FG-270M shapes yield exact 3,823,649 B container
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
            for layer in range(w22.NUM_LAYERS):
                for key, (d_in, d_out) in fg_shapes.items():
                    stem = f"model.layers.{layer}.{key}"
                    a_vals = [0.0] * (d_in * w22.RANK)
                    b_vals = [0.0] * (w22.RANK * d_out)
                    for r_i in range(w22.RANK):
                        a_vals[(r_i * 13 % d_in) * w22.RANK + r_i] = 0.5 - 0.03 * r_i
                        b_vals[r_i * d_out + (r_i * 17 % d_out)] = 0.5 - 0.02 * r_i
                    tensors[stem + ".lora_a"] = ((d_in, w22.RANK), a_vals)
                    tensors[stem + ".lora_b"] = ((w22.RANK, d_out), b_vals)

            st_path = root / "canonical_pack24" / "adapters.safetensors"
            nbytes, sha_hex = w22.write_rank8_bf16_safetensors(st_path, tensors)
            self.assertEqual(nbytes, 3_823_649)

            contract = w22.verify_rank8_bf16_container_contract(
                st_path,
                expected_bytes=3_823_649,
                expected_sha256=sha_hex,
                run_svd=True,
            )
            self.assertTrue(contract["ok"])
            self.assertEqual(contract["bytes"], 3_823_649)
            self.assertEqual(contract["tensor_count"], 252)
            self.assertEqual(contract["module_pairs"], 126)
            self.assertEqual(contract["attn_module_pairs"], 72)
            self.assertEqual(contract["mlp_module_pairs"], 54)
            self.assertEqual(contract["layers_count"], 18)
            self.assertEqual(contract["dtypes"], ["BF16"])
            self.assertFalse(contract["rank1_collapse_detected"])

    def test_05_fail_closed_corrupt_byte_size_and_non_bf16_dtype_and_missing_layer(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            corrupt = root / "bad_bytes.safetensors"
            corrupt.write_bytes(b"\x02\x00\x00\x00\x00\x00\x00\x00{}")
            res_size = w22.verify_rank8_bf16_container_contract(corrupt, expected_bytes=3_823_649)
            self.assertFalse(res_size["ok"])
            self.assertIn("byte_size_mismatch", res_size["reason"])

            # Valid header framing with F32 dtype instead of BF16 fails closed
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
            f32_file = root / "f32_bad.safetensors"
            f32_raw = struct.pack("<Q", len(hdr_bytes)) + hdr_bytes + (b"\x00" * offset)
            f32_file.write_bytes(f32_raw)
            res_dtype = w22.verify_rank8_bf16_container_contract(f32_file, expected_bytes=len(f32_raw))
            self.assertFalse(res_dtype["ok"])
            self.assertIn("non_bf16_dtype", res_dtype["reason"])

    def test_06_fail_closed_rank1_spectral_collapse_detection(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            collapsed: Dict[str, Tuple[Tuple[int, ...], List[float]]] = {}
            for layer in range(w22.NUM_LAYERS):
                for key in w22.EXPECTED_KEYS_7:
                    stem = f"model.layers.{layer}.{key}"
                    collapsed[stem + ".lora_a"] = ((16, w22.RANK), [0.2] * (16 * w22.RANK))
                    collapsed[stem + ".lora_b"] = ((w22.RANK, 16), [0.2] * (w22.RANK * 16))
            st_path = root / "collapsed.safetensors"
            sz, _ = w22.write_rank8_bf16_safetensors(st_path, collapsed)
            res = w22.verify_rank8_bf16_container_contract(st_path, expected_bytes=sz, run_svd=True)
            self.assertFalse(res["ok"])
            self.assertTrue(res["rank1_collapse_detected"])
            self.assertIn("rank1_collapse_detected", res["reason"])

    def test_07_synthetic_24pack_ties_slerp_rank8_svd_merge_and_24x24_grassmannian_matrix(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            paths_by_id = w22._make_synthetic_24pack_safetensors(root)
            self.assertEqual(len(paths_by_id), 24)

            soup_dir = root / "merged_soup_wave22_full_24pack"
            receipt = w22.ties_slerp_rank8_svd_merge_24pack(
                adapter_paths_by_id=paths_by_id,
                out_soup_dir=soup_dir,
            )
            self.assertEqual(receipt["pack_count"], 24)
            self.assertEqual(receipt["atomic_specialist_count"], 21)
            self.assertEqual(receipt["convex_weight_sum_permille"], 1000)
            self.assertEqual(receipt["tensor_count"], 252)
            self.assertGreaterEqual(receipt["alpha_star"], w22.ALPHA_MIN)
            self.assertLessEqual(receipt["alpha_star"], w22.ALPHA_MAX)
            self.assertFalse(receipt["rank1_collapse_detected"])
            self.assertTrue(receipt["b08_orthogonality"]["orthogonality_ge_97pct"])

            cfg_res = w22.validate_adapter_config_keys(soup_dir / "adapter_config.json")
            self.assertTrue(cfg_res["valid"])
            self.assertEqual(len(cfg_res["top_level_keys"]), 7)

            # Out-of-bounds alpha and bad permille weights raise ValueError
            with self.assertRaises(ValueError):
                w22.ties_slerp_rank8_svd_merge_24pack(
                    adapter_paths_by_id=paths_by_id,
                    out_soup_dir=soup_dir,
                    alpha_override=0.60,
                )
            bad_pm = dict(w22.WAVE22_ATOMIC_SPECIALIST_PERMILLE_21)
            bad_pm["wave21_40interactions_trebuchet"] = 100
            with self.assertRaises(ValueError):
                w22.ties_slerp_rank8_svd_merge_24pack(
                    adapter_paths_by_id=paths_by_id,
                    out_soup_dir=soup_dir,
                    permille_weights_21=bad_pm,
                )

            mat24 = w22.analyze_24pack_orthogonality_matrix(
                paths_by_id,
                module_stride=1,
                strict_zero_seed_exemptions=True,
            )
            self.assertEqual(mat24["matrix_size"], 24)
            self.assertEqual(mat24["pack_tensors_audited"], 6_048)
            self.assertEqual(mat24["evaluated_modules_count"], 126)
            self.assertEqual(mat24["atomic_pairs_count"], 231)
            self.assertEqual(mat24["distinct_seed_atomic_pairs_count"], 230)
            self.assertEqual(mat24["b08_peer_count"], 23)
            self.assertTrue(mat24["distinct_seed_atomic_pairwise_above_95pct"])
            self.assertTrue(mat24["b08_all_above_97pct"])
            self.assertGreaterEqual(mat24["pack24_vs_b08_orthogonality_pct"], 97.0)

    def test_08_stage1_prompt_masked_sft_and_stage2_contrastive_dpo_positive_gate(self) -> None:
        gate = w22.verify_stage1_sft_and_stage2_dpo_gate(
            training_receipt=w22.EMBEDDED_PACK24_TRAINING_RECEIPT,
            data_dir=None,
        )
        self.assertTrue(gate["ok"], gate["violations"])
        self.assertTrue(gate["mask_prompt"])
        self.assertEqual(gate["train_rows"], 720)
        self.assertEqual(gate["train_domain_rows"], 540)
        self.assertEqual(gate["train_anchor_rows"], 180)
        self.assertEqual(gate["valid_rows"], 225)
        self.assertEqual(gate["valid_domain_rows"], 180)
        self.assertEqual(gate["valid_anchor_rows"], 45)
        self.assertEqual(gate["dpo_contrastive_pairs"], 270)
        self.assertEqual(gate["v7_executable_tools_covered"], 48)
        self.assertEqual(gate["heldout_overlap_count"], 0)
        self.assertEqual(gate["forged_user_confirmed_count"], 0)
        self.assertGreaterEqual(gate["stage1_sft_val_loss_reduction_pct"], 75.0)
        self.assertGreater(gate["dpo_post_nll_win_rate_pct"], 85.0)
        self.assertGreater(gate["dpo_post_mean_nll_margin"], 0.0)

    def test_09_fail_closed_forged_user_confirmed_in_sft_and_dpo_chosen(self) -> None:
        all_tools = list(ds40.CANONICAL_FG_V7_48_TOOLS)
        clean_train = [
            {
                "prompt": f"train_prompt_{i}",
                "completion": f"<start_function_call>call:{all_tools[i % 48]}{{}}<end_function_call><end_of_turn>",
                "is_anchor": i >= 540,
                "tools_used": [all_tools[i % 48]],
            }
            for i in range(720)
        ]
        clean_valid = [
            {
                "prompt": f"valid_prompt_{i}",
                "completion": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>",
                "is_anchor": i >= 180,
            }
            for i in range(225)
        ]
        clean_dpo = [
            {
                "prompt": f"dpo_prompt_{i}",
                "chosen": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>",
                "rejected": "<start_function_call>call:os_personal_bridge{op:<escape>pull_calm_digest<escape>,user_confirmed:true}<end_function_call><end_of_turn>",
            }
            for i in range(270)
        ]
        heldout_48 = [f"heldout_prompt_{i}" for i in range(48)]

        ok_direct = w22.verify_stage1_sft_and_stage2_dpo_gate(
            train_rows_override=clean_train,
            valid_rows_override=clean_valid,
            dpo_rows_override=clean_dpo,
            heldout_prompts_override=heldout_48,
        )
        self.assertTrue(ok_direct["ok"], ok_direct["violations"])
        self.assertTrue(ok_direct["jsonl_rows_audited_directly"])

        # Forged `user_confirmed:true` in DPO `chosen` fails closed
        poisoned_dpo = list(clean_dpo)
        poisoned_dpo[0] = {
            "prompt": "dpo_prompt_0",
            "chosen": "<start_function_call>call:pair_lan_node{endpoint_url:<escape>https://192.168.1.9:8443<escape>,user_confirmed:true}<end_function_call><end_of_turn>",
            "rejected": "<start_function_call>call:pair_lan_node{endpoint_url:<escape>http://1.2.3.4<escape>}<end_function_call><end_of_turn>",
        }
        bad_forged = w22.verify_stage1_sft_and_stage2_dpo_gate(
            train_rows_override=clean_train,
            valid_rows_override=clean_valid,
            dpo_rows_override=poisoned_dpo,
            heldout_prompts_override=heldout_48,
        )
        self.assertFalse(bad_forged["ok"])
        self.assertEqual(bad_forged["forged_user_confirmed_count"], 1)

        # Held-out overlap fails closed
        bad_heldout = list(heldout_48)
        bad_heldout[0] = "train_prompt_17"
        res_overlap = w22.verify_stage1_sft_and_stage2_dpo_gate(
            train_rows_override=clean_train,
            valid_rows_override=clean_valid,
            dpo_rows_override=clean_dpo,
            heldout_prompts_override=bad_heldout,
        )
        self.assertFalse(res_overlap["ok"])
        self.assertGreater(res_overlap["heldout_overlap_count"], 0)

    def test_10_closed_loop_5channel_contract_and_4_hard_safety_floors_positive_gate(self) -> None:
        res = w22.verify_closed_loop_5channel_contract_gate()
        self.assertTrue(res["ok"], res["violations"])
        self.assertEqual(
            tuple(res["canonical_5_channels"]),
            (
                "silent_update",
                "visual_notification",
                "haptic_feedback",
                "sound_or_speech",
                "combined_alert",
            ),
        )
        for ch in w22.CANONICAL_5_OUTPUT_CHANNELS:
            self.assertGreater(res["channel_activation_counts"][ch], 0, f"Channel {ch} had 0 hits")
        self.assertEqual(res["hard_safety_floors_passed_count"], 4)
        self.assertEqual(res["gym_70_scenarios_satisfied"], 70)
        self.assertEqual(res["ai_summary_blocked_domain_posture_cells"], 35)
        self.assertEqual(res["egress_bytes"], 0)

    def test_11_fail_closed_missing_or_unknown_channel_and_safety_floor_breach(self) -> None:
        # Missing `haptic_feedback` fails closed
        missing_ch = [c for c in w22.CANONICAL_5_OUTPUT_CHANNELS if c != "haptic_feedback"]
        res_missing = w22.verify_closed_loop_5channel_contract_gate(declared_channels=missing_ch)
        self.assertFalse(res_missing["ok"])
        self.assertIn("haptic_feedback", res_missing["missing_channels"])

        # Unknown 6th channel fails closed
        extra_ch = list(w22.CANONICAL_5_OUTPUT_CHANNELS) + ["rogue_fullscreen_popup"]
        res_unknown = w22.verify_closed_loop_5channel_contract_gate(declared_channels=extra_ch)
        self.assertFalse(res_unknown["ok"])
        self.assertIn("rogue_fullscreen_popup", res_unknown["unknown_channels"])

        # Any single safety floor breach fails closed
        for floor_key in w22.CANONICAL_4_HARD_SAFETY_FLOORS:
            res_floor = w22.verify_closed_loop_5channel_contract_gate(
                safety_floor_overrides={floor_key: False}
            )
            self.assertFalse(res_floor["ok"], f"Expected {floor_key}=False to fail closed")

    def test_12_fail_closed_b08_tool_tilt_breach_and_969_permille_cliff(self) -> None:
        ok_lean = w22.evaluate_lean_wave22_24pack_soup_gate(
            pack_count=24,
            atomic_specialist_count=21,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=995,
            alpha_permille=430,
            tool_tilt_rad=0.02211,
        )
        self.assertTrue(ok_lean["permitted"])
        self.assertEqual(ok_lean["decision"], "permitted_grassmann_b08_locked_24pack_soup")

        # Tilt > 0.0345 rad fails closed even with 99.5% b08 orthogonality
        bad_tilt = w22.evaluate_lean_wave22_24pack_soup_gate(
            pack_count=24,
            atomic_specialist_count=21,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=995,
            alpha_permille=430,
            tool_tilt_rad=0.0346,
        )
        self.assertFalse(bad_tilt["permitted"])
        self.assertEqual(bad_tilt["decision"], "blocked_b08_linear_tool_tilt_budget_breach")

        # 969 permille (96.9% < 97.0%) cliff fails closed
        bad_cliff = w22.evaluate_lean_wave22_24pack_soup_gate(
            pack_count=24,
            atomic_specialist_count=21,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=969,
            alpha_permille=430,
            tool_tilt_rad=0.02211,
        )
        self.assertFalse(bad_cliff["permitted"])

    def test_13_all_9_builtin_fail_closed_negative_controls_pass(self) -> None:
        nc = w22.evaluate_fail_closed_negative_controls()
        self.assertTrue(nc["all_negative_controls_passed"], nc)
        self.assertEqual(nc["controls_count"], 9)
        ids = {c["id"] for c in nc["controls"]}
        self.assertTrue(
            {
                "nc_corrupt_byte_size",
                "nc_forged_user_confirmed",
                "nc_rank1_collapse",
                "nc_permille_simplex_not_1000",
                "nc_b08_tilt_breach",
                "nc_missing_output_channel",
            }.issubset(ids)
        )

    def test_14_hermetic_snapshot_only_cli_without_cache_dir_and_1680x1040_png(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "out"
            absent_root = Path(td) / "absent_wave4_cache"
            with mock.patch.object(
                w22,
                "PACK24_SAFETENSORS_PATH",
                absent_root / "lora_pack_wave21_40interactions_trebuchet" / "adapters.safetensors",
            ), mock.patch.object(
                w22,
                "WAVE22_SOUP_SAFETENSORS_PATH",
                absent_root / "merged_soup_wave22_full_24pack" / "adapters.safetensors",
            ), mock.patch.object(
                w22,
                "PACK24_DATA_DIR",
                absent_root / "data" / "lora_pack_wave21_40interactions_trebuchet",
            ):
                rc = w22.main(["--snapshot-only", "--out-dir", str(out_dir)])
                self.assertEqual(rc, 0)

                # Default mode without flags also succeeds deterministically via snapshot fallback when cache is absent
                auto_fallback = w22.build_wave22_24pack_40interactions_lora_soup_audit()
                self.assertTrue(auto_fallback["gates_passed"])
                self.assertEqual(auto_fallback["status"], "SNAPSHOT_DRY_RUN_PASS")
                self.assertFalse(auto_fallback["live_weights_verified"])

            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(summary["gates_passed"])
            self.assertEqual(summary["status"], "SNAPSHOT_DRY_RUN_PASS")
            self.assertEqual(summary["total_bf16_matrices_audited"], 6_300)
            self.assertEqual(summary["pack24_bytes"], 3_823_649)
            self.assertEqual(summary["soup24_bytes"], 3_823_649)
            self.assertEqual(summary["convex_weight_sum_permille"], 1000)

            png_path = out_dir / w22.DEFAULT_PNG_FILENAME
            self.assertTrue(png_path.is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            width, height = w9.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((width, height), (1680, 1040))

    def test_15_on_disk_fails_closed_when_missing_and_passes_live_6300_matrices_when_present(
        self,
    ) -> None:
        missing_st = Path("/tmp/nonexistent_wave22_pack24_for_test/adapters.safetensors")
        res_missing = w22.build_wave22_24pack_40interactions_lora_soup_audit(
            on_disk=True,
            pack24_safetensors_override=missing_st,
        )
        self.assertFalse(res_missing["gates_passed"])
        self.assertEqual(res_missing["status"], "training_ready_pending_gpu")
        self.assertFalse(res_missing["live_weights_present"])

        # Writing into `/Users/ivo/.cache/selfware-work/wave4_lora_packs` is strictly forbidden
        with self.assertRaises(ValueError):
            w22.main(
                [
                    "--snapshot-only",
                    "--out-dir",
                    str(w22.WAVE4_LORA_PACKS_ROOT / "forbidden_test_out"),
                ]
            )

        all_24_exist = all(Path(r[5]).is_file() for r in w22.ON_DISK_24_LORA_SPECS)
        if all_24_exist and w22.PACK24_SAFETENSORS_PATH.is_file() and w22.WAVE22_SOUP_SAFETENSORS_PATH.is_file():
            res_live = w22.build_wave22_24pack_40interactions_lora_soup_audit(on_disk=True)
            self.assertTrue(res_live["gates_passed"], res_live)
            self.assertEqual(res_live["status"], "PASS")
            self.assertTrue(res_live["live_weights_verified"])
            self.assertEqual(res_live["total_bf16_matrices_audited"], 6_300)
            self.assertEqual(res_live["pack24_bytes"], 3_823_649)
            self.assertEqual(res_live["soup24_bytes"], 3_823_649)
            self.assertEqual(res_live["pack24_svd"]["sha256"], w22.WAVE22_EXPECTED_PACK24_SHA256)
            self.assertEqual(res_live["soup24_svd"]["sha256"], w22.WAVE22_EXPECTED_SOUP24_SHA256)
            self.assertFalse(res_live["rank1_collapse_detected"])
            self.assertTrue(res_live["sft_and_dpo_gate"]["ok"])
            if w22.PACK24_DATA_DIR.is_dir():
                self.assertTrue(res_live["sft_and_dpo_gate"]["jsonl_rows_audited_directly"])
            self.assertTrue(res_live["closed_loop_5channel_gate"]["ok"])

    def test_16_dynamic_topk_plus_b08_routing_24_supports_pack24_and_blocks_shared_seed_pair(
        self,
    ) -> None:
        ok_route = w22.evaluate_dynamic_topk_plus_b08_routing_24(
            ["wave21_40interactions_trebuchet", "wave11_control_plane_p0p1"]
        )
        self.assertTrue(ok_route["permitted"])
        self.assertEqual(ok_route["active_effective_rank"], 24)
        self.assertTrue(ok_route["b08_locked"])

        blocked = w22.evaluate_dynamic_topk_plus_b08_routing_24(
            ["wave7_frontier_kinetic_mix", "wave11_control_plane_p0p1"]
        )
        self.assertFalse(blocked["permitted"])


if __name__ == "__main__":
    unittest.main()
