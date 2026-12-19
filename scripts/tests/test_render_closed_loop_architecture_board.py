#!/usr/bin/env python3
"""Unit tests for `scripts/render_closed_loop_architecture_board.py` (100% stdlib, `--without-pip` safe).

Covers:
1. Python 3.9+ stdlib-only imports and zero f-string backslashes AST verification.
2. Exact 1680x1080 RGB24 PNG encoding, CRC-32 validation, scanline decompression, and negative controls.
3. Zero text truncation (`..`), zero unknown 5x7 font glyphs, and zero pairwise text bounding-box overlaps.
4. Disjoint schematic node geometry and pixel-level verification of every forward arrow, 5-channel fan-out /
   convergence manifold, and the highlighted Verdigris/Brass closed-loop return arrow from the right edge of
   `PREFERENCE LEARNING` back up into `INTERACTION ENGINE`.
5. Exact presence of all required topology labels, 5 modality channels, 4 Lean-4 safety floors, and
   Wave 22 Pack #24 SFT+DPO + 24-Soup metrics.
6. Live `wave22_40interactions_and_24soup_summary.json` ingestion, missing/corrupt JSON deterministic
   canonical fallback, byte-for-byte determinism, and CLI `--json-receipt` execution.
"""

from __future__ import annotations

import ast
import io
import json
from pathlib import Path
import struct
import sys
import tempfile
from typing import Tuple
import unittest
from unittest import mock

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import render_closed_loop_architecture_board as rcl  # noqa: E402


def _rects_overlap(a: Tuple[int, int, int, int], b: Tuple[int, int, int, int]) -> bool:
    return a[0] < b[2] and b[0] < a[2] and a[1] < b[3] and b[1] < a[3]


class TestRenderClosedLoopArchitectureBoard(unittest.TestCase):
    def test_01_stdlib_only_and_zero_fstring_backslashes_ast(self) -> None:
        banned_third_party = {
            "PIL",
            "cv2",
            "matplotlib",
            "mlx",
            "mlx_lm",
            "numpy",
            "pandas",
            "pycairo",
            "requests",
            "safetensors",
            "scipy",
            "skimage",
            "torch",
            "yaml",
        }
        target_files = (
            Path(rcl.__file__).resolve(),
            Path(__file__).resolve(),
        )
        for src_path in target_files:
            source = src_path.read_text(encoding="utf-8")
            tree = ast.parse(source, filename=str(src_path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        root_mod = alias.name.split(".")[0]
                        self.assertNotIn(root_mod, banned_third_party, f"Banned import {root_mod} in {src_path}")
                elif isinstance(node, ast.ImportFrom) and node.module:
                    root_mod = node.module.split(".")[0]
                    self.assertNotIn(root_mod, banned_third_party, f"Banned import {root_mod} in {src_path}")
                elif isinstance(node, ast.JoinedStr):
                    segment = ast.get_source_segment(source, node) or ""
                    for sub in node.values:
                        if isinstance(sub, ast.FormattedValue):
                            expr_seg = ast.get_source_segment(source, sub) or ""
                            self.assertNotIn(
                                "\\",
                                expr_seg,
                                f"Python <3.12 incompatible backslash inside f-string expression: {segment}",
                            )

    def test_02_png_rgb24_codec_and_fail_closed_negative_controls(self) -> None:
        png = rcl.encode_png_rgb(4, 3, bytes([16, 18, 21] * 12))
        w, h, rgb = rcl.decode_and_validate_png_rgb(png)
        self.assertEqual((w, h), (4, 3))
        self.assertEqual(len(rgb), 4 * 3 * 3)

        with self.assertRaises(ValueError):
            rcl.encode_png_rgb(4, 3, b"\x00\x01")

        with self.assertRaises(ValueError):
            rcl.decode_and_validate_png_rgb(b"NOT_A_PNG")

        # Corrupt a byte inside IHDR/IDAT so CRC-32 check fails closed
        corrupted = bytearray(png)
        corrupted[20] ^= 0xFF
        with self.assertRaises(ValueError):
            rcl.decode_and_validate_png_rgb(bytes(corrupted))

        # Truncate trailing IEND chunk
        with self.assertRaises(ValueError):
            rcl.decode_and_validate_png_rgb(png[:-6])

        # Non-RGB24 color_type (e.g. RGBA color_type=6) rejected
        bad_ihdr = struct.pack(">IIBBBBB", 2, 2, 8, 6, 0, 0, 0)
        bad_png = (
            b"\x89PNG\r\n\x1a\n"
            + rcl._png_chunk(b"IHDR", bad_ihdr)
            + rcl._png_chunk(b"IDAT", rcl.zlib.compress(b"\x00" + b"\x00" * 8))
            + rcl._png_chunk(b"IEND", b"")
        )
        with self.assertRaises(ValueError):
            rcl.decode_and_validate_png_rgb(bad_png)

    def test_03_zero_truncation_zero_unknown_glyphs_and_zero_text_overlaps(self) -> None:
        with tempfile.TemporaryDirectory(prefix="closed_loop_board_") as td:
            out_png = Path(td) / "board.png"
            missing_json = Path(td) / "nonexistent_summary.json"
            receipt = rcl.render_closed_loop_architecture_board(
                out_path=out_png,
                summary_json_path=missing_json,
            )
            self.assertEqual(receipt["width"], 1680)
            self.assertEqual(receipt["height"], 1080)
            self.assertEqual(receipt["color_mode"], "RGB24")
            self.assertEqual(receipt["truncated_text_count"], 0)
            self.assertEqual(receipt["unknown_char_items_count"], 0)

            text_log = receipt["text_log"]
            self.assertGreater(len(text_log), 100)
            for idx, item in enumerate(text_log):
                self.assertFalse(item["truncated"], f"Truncated text item: {item}")
                self.assertEqual(item["unknown_chars"], [], f"Unknown chars in item: {item}")
                x0, y0, x1, y1 = item["bbox"]
                self.assertGreaterEqual(x0, 0)
                self.assertGreaterEqual(y0, 0)
                self.assertLessEqual(x1, 1680, f"Text overflows right edge: {item}")
                self.assertLessEqual(y1, 1080, f"Text overflows bottom edge: {item}")
                for jdx in range(idx + 1, len(text_log)):
                    other = text_log[jdx]
                    self.assertFalse(
                        _rects_overlap(item["bbox"], other["bbox"]),
                        f"Overlapping text bboxes: {item} vs {other}",
                    )

    def test_04_required_nodes_channels_safety_floors_and_kpis_present(self) -> None:
        with tempfile.TemporaryDirectory(prefix="closed_loop_strings_") as td:
            out_png = Path(td) / "board.png"
            receipt = rcl.render_closed_loop_architecture_board(
                out_path=out_png,
                summary_json_path=Path(td) / "missing.json",
            )
            rendered_blob = "\n".join(item["rendered_text"] for item in receipt["text_log"])

            required_substrings = (
                "INCOMING EVENT",
                "40 SMARTPHONE INTERACTIONS + 12 CUES + 13 TREBUCHET EVENTS",
                "IMPORTANCE & URGENCY",
                "USER CONTEXT",
                "7 POSTURES, BATTERY <=5%, THERMAL, AIR-GAP",
                "USER PREFERENCES",
                "EXPLICIT CONTROLS + VAULT LEARNED",
                "WEIGHTS [-2500,+2500] PM",
                "INTERACTION ENGINE",
                "MAX INFO + TASKS - INTERRUPTION - COGNITIVE LOAD | HOST-OWNED TRUST GATE",
                "SILENT UPDATE",
                "08:30/13:00/18:30 DIGEST · ONLYALERTONCE",
                "VISUAL NOTIFICATION",
                "LOCK SCREEN · DYNAMIC ISLAND · GLANCE CARD",
                "HAPTIC FEEDBACK",
                "SEMANTIC WRIST/POCKET · <=5% EXPRESS RESERVE",
                "SOUND OR SPEECH",
                "EARCON CHIME · PRIVATE AIRPODS READBACK",
                "COMBINED ALERT",
                "VISUAL + HAPTIC + AUDIO BREAKTHROUGH",
                "USER RESPONSE",
                "INLINE COMPLETE · DISMISS IN FOCUS · MISSED SILENT · HEAD GESTURE · 1-TAP UNDO",
                "PREFERENCE LEARNING",
                "BOUNDED CONTEXTUAL UPDATE · 32-STEP REVERSIBLE JOURNAL",
                "1. SAFETY_CRITICAL != SILENT_UPDATE",
                "2. 5-DOMAIN AI-SUMMARY BLOCK (BANK/NEWS/LEGAL/MED/SEC)",
                "3. HOST PROPOSAL->APPROVAL->RECEIPT (USER_CONFIRMED=0)",
                "4. <UNTRUSTED_*> TAINT & AIR-GAP 0B EGRESS LOCK",
                "VAL NLL: 3.5257 -> 0.1173 (-96.67%)",
                "270-PAIR DPO WIN: 99.26% (268/270)",
                "24-SOUP B08 ORTHO: 99.46% (>=97%)",
            )
            for req in required_substrings:
                self.assertIn(req, rendered_blob, f"Missing required board text: {req!r}")

    def test_05_disjoint_node_geometry_and_pixel_verified_closed_loop_arrows(self) -> None:
        with tempfile.TemporaryDirectory(prefix="closed_loop_pixels_") as td:
            out_png = Path(td) / "board.png"
            receipt = rcl.render_closed_loop_architecture_board(
                out_path=out_png,
                summary_json_path=Path(td) / "missing.json",
            )
            w, h, rgb = rcl.decode_and_validate_png_rgb(out_png.read_bytes())
            self.assertEqual((w, h), (1680, 1080))

            def px(x: int, y: int) -> Tuple[int, int, int]:
                off = (y * w + x) * 3
                return rgb[off], rgb[off + 1], rgb[off + 2]

            nodes = receipt["layout"]["nodes"]
            node_items = list(nodes.items())
            self.assertEqual(len(node_items), 13)
            sx0, sy0, sx1, sy1 = receipt["layout"]["panel_schematic_rect"]
            for name, rect in node_items:
                self.assertGreater(rect[0], sx0, name)
                self.assertGreater(rect[1], sy0, name)
                self.assertLess(rect[2], sx1, name)
                self.assertLess(rect[3], sy1, name)
            for idx, (name_a, rect_a) in enumerate(node_items):
                for name_b, rect_b in node_items[idx + 1 :]:
                    self.assertFalse(
                        _rects_overlap(rect_a, rect_b),
                        f"Node rects overlap: {name_a}={rect_a} vs {name_b}={rect_b}",
                    )

            panel_bg = rcl.PALETTE["panel"]
            brass = rcl.PALETTE["brass"]
            verdigris = rcl.PALETTE["verdigris"]
            cobalt = rcl.PALETTE["cobalt"]

            # Verify forward arrows carry active wire pixels (non-panel background)
            self.assertEqual(px(480, 212), cobalt)  # INCOMING EVENT -> IMPORTANCE & URGENCY
            self.assertEqual(px(174, 314), cobalt)  # USER CONTEXT stem
            self.assertEqual(px(480, 320), brass)  # IMPORTANCE & URGENCY -> ENGINE
            self.assertEqual(px(786, 314), verdigris)  # USER PREFERENCES stem
            self.assertEqual(px(480, 864), verdigris)  # USER RESPONSE -> PREFERENCE LEARNING

            # Verify all 5 modality channel left fan-out and right convergence wires
            for c_box in receipt["layout"]["channels"]:
                cy = c_box["cy"]
                self.assertNotEqual(px(96, cy), panel_bg, f"Broken fan-out wire for {c_box['id']}")
                self.assertEqual(px(856, cy), cobalt, f"Broken convergence wire for {c_box['id']}")

            # Verify highlighted coaxial Verdigris/Brass closed-loop return bus:
            # 1) Exits right edge of PREFERENCE LEARNING at y=923
            self.assertEqual(px(960, 923), brass)
            self.assertEqual(px(960, 921), verdigris)
            # 2) Runs vertically along x=1080 with Brass centerline + Verdigris rails
            self.assertEqual(px(1080, 600), brass)
            self.assertEqual(px(1078, 600), verdigris)
            self.assertEqual(px(1082, 600), verdigris)
            # 3) Turns left at y=379 and lands an arrowhead on right edge of INTERACTION ENGINE (x=850)
            self.assertEqual(px(960, 379), brass)
            self.assertEqual(px(960, 377), verdigris)
            self.assertEqual(px(851, 379), brass)

    def test_06_live_summary_json_override_and_deterministic_fallback_and_cli(self) -> None:
        with tempfile.TemporaryDirectory(prefix="closed_loop_cli_") as td:
            td_path = Path(td)
            out_a = td_path / "fallback_a.png"
            out_b = td_path / "fallback_b.png"
            corrupt_json = td_path / "corrupt.json"
            corrupt_json.write_text("{not valid json", encoding="utf-8")

            rec_a = rcl.render_closed_loop_architecture_board(
                out_path=out_a,
                summary_json_path=td_path / "missing.json",
            )
            rec_b = rcl.render_closed_loop_architecture_board(
                out_path=out_b,
                summary_json_path=corrupt_json,
            )
            self.assertEqual(rec_a["metrics"]["source_mode"], "CANONICAL_FALLBACK")
            self.assertEqual(rec_b["metrics"]["source_mode"], "CANONICAL_FALLBACK")
            self.assertEqual(rec_a["sha256"], rec_b["sha256"])

            # Synthetic live summary JSON override
            synthetic_live = {
                "status": "PASS",
                "egress_bytes": 0,
                "adapter_count": 24,
                "atomic_specialist_count": 21,
                "convex_weight_sum_permille": 1000,
                "atomic_specialist_permille_weights_21": {"wave21_40interactions_trebuchet": 135},
                "pack24_bytes": 3823649,
                "pack_tensors_audited": 6048,
                "soup_tensors_audited": 252,
                "total_bf16_matrices_audited": 6300,
                "alpha_star": 0.43,
                "b08_soup_orthogonality": {
                    "exact_variance_orthogonality_pct": 99.51,
                    "soup_linear_tool_tilt_rad_at_alpha_star": 0.0219,
                },
                "pack24_svd": {
                    "mean_pr": 5.52,
                    "mean_effective_rank": 6.49,
                    "sha256": "a" * 64,
                },
                "soup24_svd": {
                    "mean_pr": 5.88,
                    "mean_effective_rank": 6.81,
                    "sha256": "b" * 64,
                },
                "pack24_training_receipt": {
                    "temp_fuse_dir_deleted": True,
                    "v52_gguf_tensor_parity_audit": {"cosine_similarity": 0.999988},
                    "dataset": {"leakage_audit": {"heldout_48_exact_prompt_overlap_pct": 0.0}},
                    "loss_and_dpo_progression": {
                        "pre_training_v5_2_base": {
                            "validation_nll": {"overall_nll": 3.5200},
                            "dpo_270_pairs": {"chosen_mean_nll": 3.58, "rejected_mean_nll": 3.68},
                        },
                        "post_stage1_sft": {"validation_nll": {"overall_nll": 0.1050}},
                        "post_stage2_dpo_bf16_hot_reload": {
                            "validation_nll": {
                                "overall_nll": 0.1150,
                                "domain_180_nll": 0.0560,
                                "anchor_45_nll": 0.5600,
                            },
                            "val_nll_reduction_vs_pre_pct": 96.73,
                            "dpo_270_pairs": {
                                "pairs_evaluated": 270,
                                "nll_preference_win_count": 269,
                                "nll_preference_win_rate_pct": 99.63,
                                "dpo_implicit_reward_win_count": 267,
                                "dpo_implicit_reward_win_rate_pct": 98.89,
                                "chosen_mean_nll": 0.051,
                                "rejected_mean_nll": 3.290,
                                "mean_nll_margin_rej_minus_cho": 3.239,
                                "mean_beta_scaled_reward_margin": 46.10,
                            },
                        },
                    },
                },
            }
            live_json_path = td_path / "live_summary.json"
            live_json_path.write_text(json.dumps(synthetic_live), encoding="utf-8")
            out_live = td_path / "live.png"
            buf = io.StringIO()
            with mock.patch("sys.stdout", buf):
                rc = rcl.main(
                    [
                        "--output",
                        str(out_live),
                        "--summary-json",
                        str(live_json_path),
                        "--json-receipt",
                    ]
                )
            self.assertEqual(rc, 0)
            cli_payload = json.loads(buf.getvalue())
            self.assertEqual(cli_payload["source_mode"], "LIVE_WAVE22_SUMMARY_JSON")
            self.assertEqual(cli_payload["width"], 1680)
            self.assertEqual(cli_payload["height"], 1080)
            self.assertEqual(cli_payload["truncated_text_count"], 0)
            self.assertNotEqual(cli_payload["sha256"], rec_a["sha256"])


if __name__ == "__main__":
    unittest.main()
