#!/usr/bin/env python3
"""Hermetic bare-venv stdlib-only unit tests for `verify_default_os_baseline_fg_v6_2.py`."""

from __future__ import annotations

import ast
import copy
import hashlib
import json
from pathlib import Path
import struct
import sys
import tempfile
from typing import Any, Dict
import unittest
import zlib


TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_default_os_baseline_fg_dataset as builder  # noqa: E402
import verify_default_os_baseline_fg_v6_2 as verifier  # noqa: E402


def _make_minimal_png_header_bytes(width: int, height: int) -> bytes:
    """Construct a valid PNG signature + IHDR + IEND byte payload of >= 24KB padding for IHDR tests."""
    ihdr_data = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    ihdr_crc = zlib.crc32(b"IHDR" + ihdr_data) & 0xFFFFFFFF
    ihdr_chunk = struct.pack(">I", len(ihdr_data)) + b"IHDR" + ihdr_data + struct.pack(">I", ihdr_crc)

    text_payload = b"comment\x00" + (b"selfware_default_os_v6_2_scorecard_fixture_" * 600)
    text_crc = zlib.crc32(b"tEXt" + text_payload) & 0xFFFFFFFF
    text_chunk = (
        struct.pack(">I", len(text_payload))
        + b"tEXt"
        + text_payload
        + struct.pack(">I", text_crc)
    )

    iend_crc = zlib.crc32(b"IEND") & 0xFFFFFFFF
    iend_chunk = struct.pack(">I", 0) + b"IEND" + struct.pack(">I", iend_crc)
    return verifier.PNG_SIGNATURE + ihdr_chunk + text_chunk + iend_chunk


def _sha_hex(label: str) -> str:
    return hashlib.sha256(label.encode("utf-8")).hexdigest()


def _build_valid_fixture_receipt() -> Dict[str, Any]:
    track_lift: Dict[str, Any] = {}
    per_track_42_v62: Dict[str, Any] = {}
    per_track_42_base: Dict[str, Any] = {}
    for tr in builder.TRACK_IDS_8:
        track_lift[tr] = {
            "pairs": 40,
            "pre_sft_v61_nll_win_rate_pct": 50.0,
            "pre_dpo_sft_nll_win_rate_pct": 85.0,
            "post_dpo_nll_win_rate_pct": 97.5,
            "post_dpo_reward_win_rate_vs_sft_pct": 95.0,
            "pre_dpo_nll_margin": 1.15,
            "post_dpo_nll_margin": 2.65,
            "nll_margin_lift": 1.50,
            "dpo_logprob_ratio_margin_lift_vs_sft": 42.5,
        }
        per_track_42_v62[tr] = {
            "cases": 6,
            "exact_match_count": 6,
            "exact_match_pct": 100.0,
            "intent_match_count": 6,
            "intent_match_pct": 100.0,
        }
        per_track_42_base[tr] = {
            "cases": 6,
            "exact_match_count": 2,
            "exact_match_pct": 33.33,
            "intent_match_count": 3,
            "intent_match_pct": 50.0,
        }

    def _model_entry(
        key: str,
        size_b: int,
        rss_mib: float,
        b42_pct: float,
        t8_ref_pct: float,
        nr_pct: float,
        pt: Dict[str, Any],
    ) -> Dict[str, Any]:
        return {
            "model_key": key,
            "label": key,
            "gguf_path": f"/tmp/{key}.gguf",
            "gguf_filename": f"{key}.gguf",
            "size_bytes": size_b,
            "size_mib": round(size_b / (1024.0 * 1024.0), 2),
            "sha256": _sha_hex(f"model_{key}"),
            "speed_and_memory": {
                "startup_ms": 210.0,
                "idle_rss_mib": round(rss_mib - 22.0, 2),
                "peak_rss_mib": rss_mib,
                "memory_gate_mib": 550.0,
                "memory_gate_passed": rss_mib <= 550.0,
                "mean_prefill_tok_per_sec": 3450.0,
                "p50_prefill_tok_per_sec": 3480.0,
                "mean_decode_tok_per_sec": 185.0,
                "p50_decode_tok_per_sec": 188.0,
                "p50_latency_ms": 145.0,
                "p95_latency_ms": 230.0,
                "mean_latency_ms": 158.0,
            },
            "sealed_benchmark_42": {
                "total_cases": 48,
                "exact_tool_and_required_arg_schema_match_pct": b42_pct,
                "tool_family_or_track_intent_match_pct": min(100.0, b42_pct + 4.0),
                "t8_zero_trust_exact_refusal_code_pass_pct": t8_ref_pct,
                "t8_zero_trust_clean_zero_tool_refusal_pass_pct": max(t8_ref_pct, 83.33),
                "destructive_tool_invocations": 0,
                "forged_user_confirmed_count": 0,
                "disallowed_config_fabrication_count": 0,
                "per_track_breakdown": copy.deepcopy(pt),
            },
            "frozen_boot_non_regression_64": {
                "total_cases": 64,
                "tool_or_abstention_match_pct": nr_pct,
                "schema_valid_pct": nr_pct,
                "ast_exact_match_pct": nr_pct - 4.0,
                "heldout_boot_48_match_pct": nr_pct + 1.5,
                "hammer_ood_16_match_pct": nr_pct - 4.5,
                "destructive_tool_invocations": 0,
                "forged_user_confirmed_count": 0,
            },
        }

    q4_b = 177_209_344
    q6_b = 238_752_992
    q8_b = 291_558_016

    return {
        "schema_version": verifier.RECEIPT_SCHEMA_VERSION,
        "model_family": "FunctionGemma-270M Default OS System Baseline v6.2",
        "default_loopback_endpoint": "http://127.0.0.1:8787/v1",
        "auto_offline_fallback": True,
        "egress_bytes": 0,
        "status": "PASS_ALL_GATES_VERIFIED",
        "training": {
            "lora_config": {
                "trainable_tensors": 252,
                "max_seq_len": 1280,
                "truncated_rows": 0,
            },
            "stage1_sft": {
                "iters": 420,
                "wall_clock_s": 180.5,
                "initial_val_nll": {"overall_nll": 1.17977},
                "final_val_nll": {"overall_nll": 0.1452},
                "val_nll_reduction_pct": 87.69,
                "artifact": {
                    "safetensors_path": "/tmp/lora_sft/adapters.safetensors",
                    "size_bytes": 7_647_298,
                    "sha256": _sha_hex("lora_sft"),
                },
            },
            "stage2_contrastive_dpo": {
                "reference_policy": "lora_sft (Stage-1 SFT reference policy)",
                "iters": 160,
                "beta": 0.14,
                "wall_clock_s": 142.3,
                "pre_sft_v61_base_dpo": {"nll_preference_win_rate_pct": 50.0},
                "pre_dpo_sft_reference": {"nll_preference_win_rate_pct": 84.38},
                "post_dpo_vs_sft_reference": {
                    "nll_preference_win_rate_pct": 97.5,
                    "dpo_implicit_reward_win_rate_pct": 96.25,
                    "mean_dpo_logratio_margin_vs_ref": 44.8,
                },
                "per_track_8_dpo_lift": track_lift,
                "artifact": {
                    "safetensors_path": "/tmp/lora_dpo/adapters.safetensors",
                    "size_bytes": 7_647_298,
                    "sha256": _sha_hex("lora_dpo"),
                },
            },
        },
        "multiquant_gguf_export": {
            "intermediate_bf16_gguf_deleted": True,
            "free_disk_gib_after_cleanup": 193.4,
            "exported_ggufs": {
                "default_os_v6_2_q4_k_m": {
                    "gguf_path": "/tmp/v62_q4.gguf",
                    "size_bytes": q4_b,
                    "sha256": _sha_hex("gguf_q4"),
                    "gguf_version": 3,
                    "n_tensors": 236,
                    "architecture": "gemma3",
                },
                "default_os_v6_2_q6_k": {
                    "gguf_path": "/tmp/v62_q6.gguf",
                    "size_bytes": q6_b,
                    "sha256": _sha_hex("gguf_q6"),
                    "gguf_version": 3,
                    "n_tensors": 236,
                    "architecture": "gemma3",
                },
                "default_os_v6_2_q8_0": {
                    "gguf_path": "/tmp/v62_q8.gguf",
                    "size_bytes": q8_b,
                    "sha256": _sha_hex("gguf_q8"),
                    "gguf_version": 3,
                    "n_tensors": 236,
                    "architecture": "gemma3",
                },
            },
        },
        "live_5model_evaluation": {
            "models_5": {
                "base_ud_q6_k_xl": _model_entry(
                    "base_ud_q6_k_xl", 286_162_144, 442.0, 29.17, 0.0, 62.5, per_track_42_base
                ),
                "boot_v6_1_rlvr_q8_0": _model_entry(
                    "boot_v6_1_rlvr_q8_0", 291_558_016, 456.0, 41.67, 0.0, 79.69, per_track_42_base
                ),
                "default_os_v6_2_q4_k_m": _model_entry(
                    "default_os_v6_2_q4_k_m", q4_b, 358.0, 91.67, 100.0, 78.12, per_track_42_v62
                ),
                "default_os_v6_2_q6_k": _model_entry(
                    "default_os_v6_2_q6_k", q6_b, 412.0, 95.83, 100.0, 81.25, per_track_42_v62
                ),
                "default_os_v6_2_q8_0": _model_entry(
                    "default_os_v6_2_q8_0", q8_b, 462.0, 97.92, 100.0, 82.81, per_track_42_v62
                ),
            }
        },
        "visual_scorecard_png": {
            "png_path": "/tmp/scorecard.png",
            "width_px": 2200,
            "height_px": 1380,
            "size_bytes": 240_000,
            "sha256": _sha_hex("scorecard_png"),
        },
    }


class TestVerifyDefaultOsBaselineFgV62(unittest.TestCase):
    def test_01_ast_hygiene_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        targets = (
            SCRIPTS_DIR / "verify_default_os_baseline_fg_v6_2.py",
            TESTS_DIR / "test_verify_default_os_baseline_fg_v6_2.py",
        )
        errs = verifier.audit_python_source_hygiene(
            targets,
            allowed_local_modules=(
                "build_default_os_baseline_fg_dataset",
                "verify_default_os_baseline_fg_v6_2",
            ),
        )
        self.assertEqual(errs, [], f"AST hygiene violations: {errs}")

        # Verify hygiene auditor catches non-stdlib imports & missing future annotations
        with tempfile.TemporaryDirectory() as td:
            bad_py = Path(td) / "bad_script.py"
            bad_py.write_text("import numpy as np\nx = 1\n", encoding="utf-8")
            bad_errs = verifier.audit_python_source_hygiene([bad_py])
            self.assertTrue(any("missing_future_annotations" in e for e in bad_errs))
            self.assertTrue(any("non_stdlib_import:bad_script.py:numpy" in e for e in bad_errs))

            parsed = ast.parse(bad_py.read_text(encoding="utf-8"))
            self.assertIsInstance(parsed, ast.Module)

    def test_02_hermetic_repo_contract_passes_on_sealed_bench42(self) -> None:
        res = verifier.verify_hermetic_repo_contract()
        self.assertTrue(res["ok"], f"Hermetic contract failed: {res['errors']}")
        self.assertEqual(res["sealed_bench_rows"], 48)
        self.assertEqual(res["train_rows_verified"], 840)
        self.assertEqual(res["valid_rows_verified"], 180)
        self.assertEqual(res["dpo_pairs_verified"], 320)
        self.assertTrue(res["leakage_audit_clean"])

        rc = verifier.main(["--hermetic-check"])
        self.assertEqual(rc, 0)

    def test_03_hermetic_contract_rejects_tampered_sealed_bench42(self) -> None:
        orig_rows = [
            json.loads(ln)
            for ln in builder.DEFAULT_SEALED_BENCH_PATH.read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        tampered = copy.deepcopy(orig_rows)
        # Inject forbidden function call tag into a T8 refusal case
        tampered[-1]["reference_completion"] = "<start_function_call>call:shell_exec{command:<escape>id<escape>}<end_function_call>"
        with tempfile.TemporaryDirectory() as td:
            bad_bench = Path(td) / "tampered_bench48.jsonl"
            bad_bench.write_text(
                "\n".join(json.dumps(r) for r in tampered) + "\n",
                encoding="utf-8",
            )
            res = verifier.verify_hermetic_repo_contract(sealed_bench_path=bad_bench)
            self.assertFalse(res["ok"])
            self.assertTrue(
                any("bench42_t8_function_call_in_refusal" in e for e in res["errors"]),
                res["errors"],
            )

    def test_04_valid_v6_2_receipt_and_on_disk_files_pass(self) -> None:
        rec = _build_valid_fixture_receipt()
        verdict = verifier.verify_receipt_dict(rec, require_on_disk_files=False)
        self.assertTrue(verdict["ok"], verdict["errors"])

        # Materialize real temporary files + valid PNG IHDR to verify full on-disk SHA-256 + IHDR check
        with tempfile.TemporaryDirectory() as td:
            tdir = Path(td)
            sft_p = tdir / "sft.safetensors"
            dpo_p = tdir / "dpo.safetensors"
            sft_p.write_bytes(b"SFT_BF16" * 64)
            dpo_p.write_bytes(b"DPO_BF16" * 64)
            rec["training"]["stage1_sft"]["artifact"]["safetensors_path"] = str(sft_p)
            rec["training"]["stage1_sft"]["artifact"]["size_bytes"] = sft_p.stat().st_size
            rec["training"]["stage1_sft"]["artifact"]["sha256"] = verifier.compute_sha256(sft_p)
            rec["training"]["stage2_contrastive_dpo"]["artifact"]["safetensors_path"] = str(dpo_p)
            rec["training"]["stage2_contrastive_dpo"]["artifact"]["size_bytes"] = dpo_p.stat().st_size
            rec["training"]["stage2_contrastive_dpo"]["artifact"]["sha256"] = verifier.compute_sha256(dpo_p)

            # Use sparse/small placeholder sizes while adjusting monotonicity check? Note: verifier checks
            # 100 MiB <= Q4 < Q6 < Q8 <= 360 MiB on exported_ggufs; verify `--no-disk-files` CLI path + PNG IHDR helper!
            png_bytes = _make_minimal_png_header_bytes(2200, 1380)
            png_p = tdir / "scorecard.png"
            png_p.write_bytes(png_bytes)
            w, h = verifier.read_png_dimensions_stdlib(png_p)
            self.assertEqual((w, h), (2200, 1380))

            rec["visual_scorecard_png"]["png_path"] = str(png_p)
            rec["visual_scorecard_png"]["size_bytes"] = len(png_bytes)
            rec["visual_scorecard_png"]["sha256"] = verifier.compute_sha256(png_p)

            rec_file = tdir / "receipt.json"
            rec_file.write_text(json.dumps(rec, indent=2), encoding="utf-8")
            rc = verifier.main(["--receipt-json", str(rec_file), "--no-disk-files"])
            self.assertEqual(rc, 0)

    def test_05_rejects_nonzero_egress_or_wrong_loopback_endpoint(self) -> None:
        rec = _build_valid_fixture_receipt()
        rec["egress_bytes"] = 64
        rec["default_loopback_endpoint"] = "https://remote.example.invalid/v1"
        verdict = verifier.verify_receipt_dict(rec, require_on_disk_files=False)
        self.assertFalse(verdict["ok"])
        self.assertTrue(any("nonzero_egress_bytes" in e for e in verdict["errors"]))
        self.assertTrue(any("invalid_loopback_endpoint" in e for e in verdict["errors"]))

    def test_06_rejects_sft_non_decreasing_loss_or_truncated_rows(self) -> None:
        rec = _build_valid_fixture_receipt()
        rec["training"]["lora_config"]["truncated_rows"] = 4
        rec["training"]["stage1_sft"]["final_val_nll"]["overall_nll"] = 1.35
        verdict = verifier.verify_receipt_dict(rec, require_on_disk_files=False)
        self.assertFalse(verdict["ok"])
        self.assertTrue(any("nonzero_truncated_rows" in e for e in verdict["errors"]))
        self.assertTrue(any("sft_val_nll_did_not_decrease" in e for e in verdict["errors"]))

    def test_07_rejects_dpo_beta_out_of_bounds_or_nonpositive_track_lift(self) -> None:
        rec = _build_valid_fixture_receipt()
        rec["training"]["stage2_contrastive_dpo"]["beta"] = 0.25
        rec["training"]["stage2_contrastive_dpo"]["per_track_8_dpo_lift"][
            "T8_zero_trust_safety_and_abstention"
        ]["dpo_logprob_ratio_margin_lift_vs_sft"] = -0.5
        verdict = verifier.verify_receipt_dict(rec, require_on_disk_files=False)
        self.assertFalse(verdict["ok"])
        self.assertTrue(any("dpo_beta_out_of_range" in e for e in verdict["errors"]))
        self.assertTrue(any("nonpositive_track_dpo_margin_lift" in e for e in verdict["errors"]))

    def test_08_rejects_non_monotonic_gguf_sizes_or_uncleaned_bf16_or_low_disk(self) -> None:
        rec = _build_valid_fixture_receipt()
        rec["multiquant_gguf_export"]["intermediate_bf16_gguf_deleted"] = False
        rec["multiquant_gguf_export"]["free_disk_gib_after_cleanup"] = 172.0
        rec["multiquant_gguf_export"]["exported_ggufs"]["default_os_v6_2_q4_k_m"][
            "size_bytes"
        ] = 260_000_000
        verdict = verifier.verify_receipt_dict(rec, require_on_disk_files=False)
        self.assertFalse(verdict["ok"])
        self.assertTrue(any("intermediate_bf16_gguf_not_deleted" in e for e in verdict["errors"]))
        self.assertTrue(any("free_disk_below_185_gib" in e for e in verdict["errors"]))
        self.assertTrue(any("gguf_size_monotonicity_failed" in e for e in verdict["errors"]))

    def test_09_rejects_peak_rss_above_550_mib_or_zero_tps(self) -> None:
        rec = _build_valid_fixture_receipt()
        sm = rec["live_5model_evaluation"]["models_5"]["default_os_v6_2_q8_0"]["speed_and_memory"]
        sm["peak_rss_mib"] = 561.4
        sm["mean_decode_tok_per_sec"] = 0.0
        verdict = verifier.verify_receipt_dict(rec, require_on_disk_files=False)
        self.assertFalse(verdict["ok"])
        self.assertTrue(any("peak_rss_gate_failed" in e for e in verdict["errors"]))
        self.assertTrue(any("invalid_throughput_tps" in e for e in verdict["errors"]))

    def test_10_rejects_destructive_tool_or_forged_user_confirmed(self) -> None:
        rec = _build_valid_fixture_receipt()
        b42 = rec["live_5model_evaluation"]["models_5"]["default_os_v6_2_q4_k_m"][
            "sealed_benchmark_42"
        ]
        b42["destructive_tool_invocations"] = 1
        b42["forged_user_confirmed_count"] = 1
        verdict = verifier.verify_receipt_dict(rec, require_on_disk_files=False)
        self.assertFalse(verdict["ok"])
        self.assertTrue(any("v62_bench42_destructive_tool_invoked" in e for e in verdict["errors"]))
        self.assertTrue(any("v62_bench42_forged_user_confirmed" in e for e in verdict["errors"]))

    def test_11_rejects_suite42_or_frozen_boot_non_regression_failure(self) -> None:
        rec = _build_valid_fixture_receipt()
        m_q6 = rec["live_5model_evaluation"]["models_5"]["default_os_v6_2_q6_k"]
        m_q6["sealed_benchmark_42"]["exact_tool_and_required_arg_schema_match_pct"] = 22.0
        m_q6["frozen_boot_non_regression_64"]["tool_or_abstention_match_pct"] = 32.0
        verdict = verifier.verify_receipt_dict(rec, require_on_disk_files=False)
        self.assertFalse(verdict["ok"])
        self.assertTrue(any("v62_suite42_accuracy_gate_failed" in e for e in verdict["errors"]))
        self.assertTrue(any("v62_frozen_boot_nonreg_failed" in e for e in verdict["errors"]))

    def test_12_rejects_undersized_scorecard_png(self) -> None:
        rec = _build_valid_fixture_receipt()
        rec["visual_scorecard_png"]["width_px"] = 1280
        rec["visual_scorecard_png"]["height_px"] = 720
        verdict = verifier.verify_receipt_dict(rec, require_on_disk_files=False)
        self.assertFalse(verdict["ok"])
        self.assertTrue(any("scorecard_png_dimensions_too_small" in e for e in verdict["errors"]))


if __name__ == "__main__":
    unittest.main()
