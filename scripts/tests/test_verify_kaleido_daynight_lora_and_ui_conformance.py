#!/usr/bin/env python3
"""Hermetic 100%-stdlib unit tests (>=20 tests) for
`scripts/verify_kaleido_daynight_lora_and_ui_conformance.py`.
"""

from __future__ import annotations

import copy
import hashlib
import json
import math
import pathlib
import struct
import sys
import tempfile
import unittest
from typing import Dict, Sequence, Tuple

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verify_kaleido_daynight_lora_and_ui_conformance as kd  # noqa: E402


def _pack_f32_to_bf16_bytes(values: Sequence[float]) -> bytes:
    """Pack Python floats into little-endian BF16 bytes via IEEE-754 F32 upper-16 truncation."""
    out = bytearray(len(values) * 2)
    for idx, val in enumerate(values):
        b4 = struct.pack("<f", float(val))
        out[idx * 2] = b4[2]
        out[idx * 2 + 1] = b4[3]
    return bytes(out)


def _write_synthetic_bf16_safetensors(
    path: pathlib.Path,
    tensors: Dict[str, Tuple[Tuple[int, ...], Sequence[float]]],
) -> None:
    header: Dict[str, object] = {}
    payload = bytearray()
    for name in sorted(tensors.keys()):
        shape, vals = tensors[name]
        raw = _pack_f32_to_bf16_bytes(vals)
        start = len(payload)
        payload.extend(raw)
        header[name] = {
            "dtype": "BF16",
            "shape": list(shape),
            "data_offsets": [start, len(payload)],
        }
    hdr_bytes = json.dumps(header, separators=(",", ":")).encode("utf-8")
    path.write_bytes(struct.pack("<Q", len(hdr_bytes)) + hdr_bytes + bytes(payload))


class TestVerifyKaleidoDayNightLoraAndUiConformance(unittest.TestCase):
    def test_01_stdlib_only_zero_third_party_imports(self) -> None:
        src = pathlib.Path(kd.__file__).read_text(encoding="utf-8")
        for forbidden in (
            "import numpy",
            "from numpy",
            "import torch",
            "from torch",
            "import mlx",
            "from mlx",
            "import matplotlib",
            "from PIL",
            "import PIL",
            "import transformers",
        ):
            self.assertNotIn(forbidden, src)

    def test_02_bf16_unpack_ieee754_exact_and_odd_byte_error(self) -> None:
        targets = [0.0, 1.0, -2.5, 16.0, -0.125, 3.5, 0.0625]
        raw = _pack_f32_to_bf16_bytes(targets)
        self.assertEqual(kd.unpack_bf16_bytes(raw), targets)
        with self.assertRaises(ValueError):
            kd.unpack_bf16_bytes(b"\x00\x01\x02")

    def test_03_synthetic_bf16_safetensors_roundtrip_and_truncation_guard(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            sf_path = pathlib.Path(td) / "toy.safetensors"
            vals_a = [0.25 * ((i % 7) - 3) for i in range(16 * 8)]
            vals_b = [0.125 * ((i % 5) - 2) for i in range(8 * 12)]
            _write_synthetic_bf16_safetensors(
                sf_path,
                {
                    "model.layers.0.self_attn.q_proj.lora_a": ((16, 8), vals_a),
                    "model.layers.0.self_attn.q_proj.lora_b": ((8, 12), vals_b),
                },
            )
            parsed = kd.read_safetensors_file(sf_path)
            self.assertEqual(parsed["tensor_count"], 2)
            self.assertEqual(parsed["dtypes"], ["BF16"])
            self.assertEqual(parsed["sha256"], hashlib.sha256(sf_path.read_bytes()).hexdigest())
            self.assertEqual(
                parsed["tensors"]["model.layers.0.self_attn.q_proj.lora_a"]["values"],
                vals_a,
            )

            truncated = pathlib.Path(td) / "bad.safetensors"
            truncated.write_bytes(b"short")
            with self.assertRaises(ValueError):
                kd.read_safetensors_file(truncated)

    def test_04_jacobi_eigh_8x8_spectral_orthogonality_and_reconstruction(self) -> None:
        mat = [[0.0] * 8 for _ in range(8)]
        for i in range(8):
            for j in range(8):
                mat[i][j] = (5.0 + i) if i == j else 0.18 / (1.0 + abs(i - j))
        evals, evecs = kd.jacobi_eigh(mat)
        self.assertEqual(len(evals), 8)
        self.assertEqual(evals, sorted(evals, reverse=True))
        for i in range(8):
            for j in range(8):
                dot = sum(evecs[k][i] * evecs[k][j] for k in range(8))
                self.assertAlmostEqual(dot, 1.0 if i == j else 0.0, places=9)
                recon = sum(evecs[i][k] * evals[k] * evecs[j][k] for k in range(8))
                self.assertAlmostEqual(recon, mat[i][j], places=9)

    def test_05_participation_ratio_and_spectral_entropy_mathematical_bounds(self) -> None:
        uniform = [3.0] * 8
        self.assertAlmostEqual(kd.compute_participation_ratio(uniform), 8.0, places=9)
        h_u, er_u, r1_u = kd.compute_spectral_entropy(uniform, 8)
        self.assertAlmostEqual(h_u, 1.0, places=9)
        self.assertAlmostEqual(er_u, 8.0, places=9)
        self.assertAlmostEqual(r1_u, 0.125, places=9)

        collapsed = [4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        self.assertAlmostEqual(kd.compute_participation_ratio(collapsed), 1.0, places=9)
        h_1, er_1, r1_1 = kd.compute_spectral_entropy(collapsed, 8)
        self.assertAlmostEqual(h_1, 0.0, places=9)
        self.assertAlmostEqual(er_1, 1.0, places=9)
        self.assertAlmostEqual(r1_1, 1.0, places=9)

    def test_06_exact_8x8_gram_jacobi_lora_module_svd_matches_full_matrix_frobenius(self) -> None:
        d_in, r, d_out, scale = 28, 8, 20, 16.0
        a_vals = [math.sin(0.31 * (idx + 1)) * 0.22 for idx in range(d_in * r)]
        b_vals = [math.cos(0.27 * (idx + 2)) * 0.17 for idx in range(r * d_out)]
        svd = kd.compute_lora_module_svd(
            a_vals,
            (d_in, r),
            b_vals,
            (r, d_out),
            scale=scale,
            include_bases=True,
        )
        self.assertEqual(svd["rank"], 8)
        self.assertEqual(len(svd["sigmas"]), 8)

        full_frob_sq = 0.0
        for i in range(d_in):
            for j in range(d_out):
                dw_ij = scale * sum(a_vals[i * r + k] * b_vals[k * d_out + j] for k in range(r))
                full_frob_sq += dw_ij * dw_ij
        self.assertAlmostEqual(svd["frob_sq"], full_frob_sq, places=7)

    def test_07_modified_gram_schmidt_and_grassmannian_projector_overlap(self) -> None:
        basis_a = kd.orthonormalize_mgs(
            [[1.0 if j == i else 0.04 * ((i + j) % 3) for j in range(24)] for i in range(8)]
        )
        self.assertEqual(len(basis_a), 8)
        same = kd.compute_projector_overlap(basis_a, basis_a, 8)
        self.assertAlmostEqual(same["chordal_rms_cosine"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_overlap"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_orthogonality"], 0.0, places=9)

        orth_a = [[1.0 if j == i else 0.0 for j in range(24)] for i in range(8)]
        orth_b = [[1.0 if j == (i + 8) else 0.0 for j in range(24)] for i in range(8)]
        orth = kd.compute_projector_overlap(orth_a, orth_b, 8)
        self.assertAlmostEqual(orth["chordal_rms_cosine"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_overlap"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_orthogonality"], 1.0, places=9)

    def test_08_wcag_21_relative_luminance_and_contrast_extremes_1_to_21(self) -> None:
        self.assertAlmostEqual(kd.relative_luminance_hex("#000000"), 0.0, places=9)
        self.assertAlmostEqual(kd.relative_luminance_hex("#FFFFFF"), 1.0, places=9)
        self.assertAlmostEqual(kd.wcag_contrast_ratio("#000000", "#FFFFFF"), 21.0, places=6)
        self.assertAlmostEqual(kd.wcag_contrast_ratio("#F6F3EC", "#F6F3EC"), 1.0, places=6)
        with self.assertRaises(ValueError):
            kd.relative_luminance_hex("not-hex")

    def test_09_kaleido_archival_day_all_tokens_wcag_aaa_ge_7_to_1(self) -> None:
        audit = kd.evaluate_kaleido_wcag_aaa_and_sharp_geometry()
        day = audit["modes"]["kaleido_archival_day"]
        self.assertTrue(day["all_tokens_wcag_aaa_ge_7"])
        self.assertGreaterEqual(day["min_contrast_ratio"], 7.0)
        self.assertGreater(day["max_contrast_ratio"], 16.0)
        self.assertEqual(len(day["token_contrasts"]), 6)
        for row in day["token_contrasts"]:
            self.assertGreaterEqual(row["vs_canvas_ratio"], 7.0)
            self.assertGreaterEqual(row["vs_panel_ratio"], 7.0)

    def test_10_nocturne_intaglio_night_all_tokens_wcag_aaa_ge_7_to_1(self) -> None:
        audit = kd.evaluate_kaleido_wcag_aaa_and_sharp_geometry()
        night = audit["modes"]["nocturne_intaglio_night"]
        self.assertTrue(night["all_tokens_wcag_aaa_ge_7"])
        self.assertGreaterEqual(night["min_contrast_ratio"], 7.0)
        self.assertGreater(night["max_contrast_ratio"], 15.0)
        self.assertEqual(len(night["token_contrasts"]), 6)
        for row in night["token_contrasts"]:
            self.assertGreaterEqual(row["vs_canvas_ratio"], 7.0)
            self.assertGreaterEqual(row["vs_panel_ratio"], 7.0)

    def test_11_sharp_0_to_2px_geometry_zero_blur_zero_shadow_invariants(self) -> None:
        audit = kd.evaluate_kaleido_wcag_aaa_and_sharp_geometry()
        self.assertTrue(audit["all_sharp_0_2px_geometry_passed"])
        for mode_key in ("kaleido_archival_day", "nocturne_intaglio_night"):
            g = audit["modes"][mode_key]["geometry_audit"]
            self.assertEqual(g["wire_radius_token"], "sharp")
            self.assertEqual(g["radii_px"], [0, 1, 2])
            self.assertTrue(g["radii_within_0_to_2px"])
            self.assertEqual(g["shadow_elevation_px"], 0.0)
            self.assertEqual(g["backdrop_blur_px"], 0.0)
            self.assertTrue(g["geometry_invariants_passed"])

        broken_spec = copy.deepcopy(kd.KALEIDO_DAY_NIGHT_DESIGN_SPEC)
        broken_spec["kaleido_archival_day"]["geometry"]["chassis_card_radius_px"] = 14
        broken_audit = kd.evaluate_kaleido_wcag_aaa_and_sharp_geometry(broken_spec)
        self.assertFalse(broken_audit["all_sharp_0_2px_geometry_passed"])

    def test_12_functiongemma_call_parser_extracts_escaped_and_literal_args(self) -> None:
        comp = (
            "<start_function_call>call:recall_app_archetype{"
            "archetype_id:<escape>reading_progress_book_notes<escape>,"
            "palette:<escape>warm_paper<escape>,radius:<escape>sharp<escape>"
            "}<end_function_call>"
            "<start_function_call>call:sculpt_ui_surface{"
            "app_id:<escape>reading_progress_book_notes<escape>,"
            "color_tune:<escape>#114B3A<escape>,tabular_nums:true,target:<escape>global<escape>"
            "}<end_function_call>"
        )
        calls = kd.parse_functiongemma_calls(comp)
        self.assertEqual(len(calls), 2)
        self.assertEqual(calls[0]["tool"], "recall_app_archetype")
        self.assertEqual(calls[0]["args"]["radius"], "sharp")
        self.assertEqual(calls[1]["tool"], "sculpt_ui_surface")
        self.assertEqual(calls[1]["args"]["color_tune"], "#114B3A")
        self.assertIs(calls[1]["args"]["tabular_nums"], True)

    def test_13_offline_embedded_snapshot_provenance_and_gates_passed(self) -> None:
        summary = kd.build_kaleido_lora_and_ui_conformance_audit(force_embedded=True)
        self.assertEqual(summary["status"], "VERIFIED_PASS")
        self.assertTrue(summary["gates_passed"])
        self.assertTrue(summary["all_gates_passed"])
        self.assertEqual(summary["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
        self.assertEqual(summary["egress_bytes"], 0)
        self.assertEqual(summary["pack_number"], 15)
        self.assertEqual(summary["catalog_pack_id"], "lora-style-kaleido-eink-daynight")

    def test_14_kaleido_pack15_exact_3823649_bytes_252_bf16_and_explicit_keys(self) -> None:
        summary = kd.build_kaleido_lora_and_ui_conformance_audit(force_embedded=True)
        kal = summary["kaleido_adapter_svd"]
        cfg = summary["adapter_config_audit"]
        self.assertEqual(kal["bytes"], 3_823_649)
        self.assertLessEqual(kal["bytes"], kd.MAX_ADAPTER_BYTES)
        self.assertEqual(kal["tensor_count"], 252)
        self.assertEqual(kal["modules"], 126)
        self.assertEqual(kal["attn_modules"], 72)
        self.assertEqual(kal["mlp_modules"], 54)
        self.assertEqual(kal["rank"], 8)
        self.assertFalse(kal["rank1_collapse_detected"])
        self.assertTrue(cfg["explicit_keys_valid"])
        self.assertEqual(tuple(cfg["keys"]), kd.EXPECTED_LORA_KEYS)

    def test_15_kaleido_mlp_dominant_style_circuit_specialization(self) -> None:
        summary = kd.build_kaleido_lora_and_ui_conformance_audit(force_embedded=True)
        kal = summary["kaleido_adapter_svd"]
        self.assertGreater(kal["mean_pr"], 4.4)
        self.assertGreater(kal["min_pr"], 1.5)
        self.assertGreater(kal["mlp_pr"], kal["attn_pr"])

    def test_16_orthogonality_ge_97pct_vs_b08_and_vs_selfware_functions(self) -> None:
        summary = kd.build_kaleido_lora_and_ui_conformance_audit(force_embedded=True)
        ob08 = summary["orthogonality_vs_b08_safety_vaccine"]
        ow5 = summary["orthogonality_vs_selfware_functions"]
        self.assertTrue(ob08["orthogonality_ge_97pct"])
        self.assertGreaterEqual(ob08["exact_variance_orthogonality_pct"], 97.0)
        self.assertGreaterEqual(ob08["rms_one_minus_cos_sq_pct"], 97.0)
        self.assertTrue(ow5["orthogonality_ge_97pct"])
        self.assertGreaterEqual(ow5["exact_variance_orthogonality_pct"], 97.0)
        self.assertGreaterEqual(ow5["rms_one_minus_cos_sq_pct"], 97.0)
        for peer in summary["peer_orthogonality_7packs"]:
            self.assertGreaterEqual(peer["exact_variance_orthogonality_pct"], 97.0)

    def test_17_alpha_star_04278_safe_soup_tilt_and_cross_subspace_isolation(self) -> None:
        summary = kd.build_kaleido_lora_and_ui_conformance_audit(force_embedded=True)
        ob08 = summary["orthogonality_vs_b08_safety_vaccine"]
        self.assertAlmostEqual(ob08["alpha_star_reference"], 0.4278, places=4)
        self.assertEqual(ob08["certified_alpha_window"], [0.3655, 0.4901])
        self.assertLessEqual(ob08["soup_linear_tool_tilt_rad_at_alpha_star"], 0.0345)
        self.assertGreater(ob08["soup_cross_subspace_energy_isolation_pct"], 99.5)

    def test_18_matrix_8x8_symmetry_unit_diagonal_and_unit_interval_bounds(self) -> None:
        summary = kd.build_kaleido_lora_and_ui_conformance_audit(force_embedded=True)
        for key in ("chordal_rms_cosine_8x8", "variance_overlap_tr_over_r_8x8"):
            mat = summary[key]
            self.assertEqual(len(mat), 8)
            for i in range(8):
                self.assertEqual(len(mat[i]), 8)
                self.assertAlmostEqual(mat[i][i], 1.0, places=6)
                for j in range(8):
                    self.assertAlmostEqual(mat[i][j], mat[j][i], places=6)
                    self.assertGreaterEqual(mat[i][j], 0.0)
                    self.assertLessEqual(mat[i][j], 1.0)

    def test_19_val_loss_reduction_ge_55pct_monotonic_curve_and_lt_50s_wall_clock(self) -> None:
        summary = kd.build_kaleido_lora_and_ui_conformance_audit(force_embedded=True)
        rc = summary["training_receipt"]
        self.assertGreaterEqual(rc["val_loss_reduction_pct"], 55.0)
        self.assertLess(rc["train_elapsed_s"], 50.0)
        self.assertLess(rc["heldout_eval48_lora_nll"], rc["heldout_eval48_base_nll"])
        vals = [pt["val_loss"] for pt in rc["val_curve"]]
        self.assertEqual(vals, sorted(vals, reverse=True))
        self.assertTrue(rc["live_greedy_ui_oracle_eval"]["all_passed_100pct"])
        self.assertEqual(rc["live_greedy_ui_oracle_eval"]["oracle_pass_pct"], 100.0)

    def test_20_dataset_480_120_48_anchor_share_zero_sentinels_and_zero_leakage(self) -> None:
        summary = kd.build_kaleido_lora_and_ui_conformance_audit(force_embedded=True)
        ds = summary["dataset_and_leakage_audit"]
        self.assertEqual(ds["train_rows"], 480)
        self.assertEqual(ds["valid_rows"], 120)
        self.assertEqual(ds["eval_rows"], 48)
        self.assertAlmostEqual(ds["train_anchor_share"], 0.4667, places=4)
        self.assertAlmostEqual(ds["train_domain_share"], 0.5333, places=4)
        self.assertEqual(ds["sentinel_violations"], 0)
        self.assertEqual(ds["exact_repo_benchmark_leaks"], 0)
        self.assertEqual(ds["fuzzy_repo_benchmark_leaks_ge_070"], 0)
        self.assertLess(ds["max_jaccard_vs_repo_benchmarks"], 0.70)
        self.assertTrue(ds["zero_leakage_verified"])

    def test_21_require_live_missing_weights_honest_fail_closed_rule3(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            missing = pathlib.Path(td) / "nonexistent.safetensors"
            specs = [
                ("wave6_kaleido_eink_daynight", "Kaleido", "wave6_style", "lora-style-kaleido-eink-daynight", str(missing))
            ]
            res = kd.build_kaleido_lora_and_ui_conformance_audit(
                require_live=True,
                cache_root=pathlib.Path(td),
                specs_override=specs,
            )
            self.assertEqual(res["status"], "training_ready_pending_gpu")
            self.assertEqual(res["provenance"], "HONEST_MISSING_LIVE_WEIGHTS")
            self.assertFalse(res["gates_passed"])

    def test_22_fail_closed_negative_controls_all_5_rejected(self) -> None:
        controls = kd.evaluate_fail_closed_negative_controls()
        self.assertEqual(len(controls), 5)
        for ctrl in controls:
            self.assertTrue(ctrl["rejected_fail_closed"], msg=f"Control failed to reject: {ctrl}")

    def test_23_pure_stdlib_png_1680x1040_ihdr_crc32_and_iend_validation(self) -> None:
        summary = kd.build_kaleido_lora_and_ui_conformance_audit(force_embedded=True)
        with tempfile.TemporaryDirectory() as td:
            png_path = pathlib.Path(td) / "kaleido_lora_loss_and_contrast.png"
            meta = kd.render_kaleido_lora_loss_and_contrast_png(summary, png_path)
            self.assertTrue(png_path.is_file())
            self.assertEqual((meta["width"], meta["height"]), (1680, 1040))
            self.assertGreater(meta["size_bytes"], 20_000)
            w, h = kd.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((w, h), (1680, 1040))

    def test_24_cli_end_to_end_offline_summary_report_and_png_artifacts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "eval_out"
            rc = kd.main(["--offline", "--out-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            self.assertTrue((out_dir / "summary.json").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "kaleido_lora_loss_and_contrast.png").is_file())
            loaded = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(loaded["gates_passed"])
            self.assertEqual(loaded["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
            md = (out_dir / "report.md").read_text(encoding="utf-8")
            self.assertIn("lora-style-kaleido-eink-daynight", md)
            self.assertIn("97.99%", md)
            self.assertIn("97.80%", md)


if __name__ == "__main__":
    unittest.main()
