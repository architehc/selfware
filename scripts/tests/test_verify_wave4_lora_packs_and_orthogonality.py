#!/usr/bin/env python3
"""Hermetic stdlib unit tests for scripts/verify_wave4_lora_packs_and_orthogonality.py."""

from __future__ import annotations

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

import verify_wave4_lora_packs_and_orthogonality as w4  # noqa: E402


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


class TestWave4LoraPacksAndOrthogonality(unittest.TestCase):
    def test_01_stdlib_only_module_contract(self) -> None:
        src = pathlib.Path(w4.__file__).read_text(encoding="utf-8")
        for forbidden in ("import numpy", "import torch", "import mlx", "import matplotlib", "from PIL"):
            self.assertNotIn(forbidden, src)

    def test_02_bf16_unpack_ieee754_exact(self) -> None:
        targets = [0.0, 1.0, -2.5, 16.0, -0.125, 3.5]
        raw = _pack_f32_to_bf16_bytes(targets)
        got = w4.unpack_bf16_bytes(raw)
        self.assertEqual(got, targets)
        with self.assertRaises(ValueError):
            w4.unpack_bf16_bytes(b"\x00\x01\x02")

    def test_03_synthetic_bf16_safetensors_roundtrip_and_bounds(self) -> None:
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
            parsed = w4.read_safetensors_file(sf_path)
            self.assertEqual(parsed["tensor_count"], 2)
            self.assertEqual(parsed["dtypes"], ["BF16"])
            self.assertEqual(parsed["sha256"], hashlib.sha256(sf_path.read_bytes()).hexdigest())
            self.assertEqual(parsed["tensors"]["model.layers.0.self_attn.q_proj.lora_a"]["values"], vals_a)

            bad = pathlib.Path(td) / "truncated.safetensors"
            bad.write_bytes(b"short")
            with self.assertRaises(ValueError):
                w4.read_safetensors_file(bad)

    def test_04_jacobi_eigh_8x8_spectral_reconstruction(self) -> None:
        mat = [[0.0] * 8 for _ in range(8)]
        for i in range(8):
            for j in range(8):
                mat[i][j] = (4.0 + i) if i == j else 0.15 / (1.0 + abs(i - j))
        evals, evecs = w4.jacobi_eigh(mat)
        self.assertEqual(len(evals), 8)
        self.assertEqual(evals, sorted(evals, reverse=True))
        for i in range(8):
            for j in range(8):
                dot = sum(evecs[k][i] * evecs[k][j] for k in range(8))
                self.assertAlmostEqual(dot, 1.0 if i == j else 0.0, places=9)
                recon = sum(evecs[i][k] * evals[k] * evecs[j][k] for k in range(8))
                self.assertAlmostEqual(recon, mat[i][j], places=9)

    def test_05_participation_ratio_and_spectral_entropy_bounds(self) -> None:
        unif = [2.0] * 8
        self.assertAlmostEqual(w4.compute_participation_ratio(unif), 8.0, places=9)
        h_u, er_u, r1_u = w4.compute_spectral_entropy(unif, 8)
        self.assertAlmostEqual(h_u, 1.0, places=9)
        self.assertAlmostEqual(er_u, 8.0, places=9)
        self.assertAlmostEqual(r1_u, 0.125, places=9)

        rank1 = [5.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        self.assertAlmostEqual(w4.compute_participation_ratio(rank1), 1.0, places=9)
        h_1, er_1, r1_1 = w4.compute_spectral_entropy(rank1, 8)
        self.assertAlmostEqual(h_1, 0.0, places=9)
        self.assertAlmostEqual(er_1, 1.0, places=9)
        self.assertAlmostEqual(r1_1, 1.0, places=9)

    def test_06_exact_8x8_gram_jacobi_lora_module_svd_matches_full_matrix(self) -> None:
        d_in, r, d_out, scale = 32, 8, 24, 16.0
        a_vals = [math.sin(0.37 * (idx + 1)) * 0.2 for idx in range(d_in * r)]
        b_vals = [math.cos(0.29 * (idx + 3)) * 0.15 for idx in range(r * d_out)]
        svd = w4.compute_lora_module_svd(a_vals, (d_in, r), b_vals, (r, d_out), scale=scale, include_bases=True)
        self.assertEqual(svd["rank"], 8)
        self.assertEqual(len(svd["sigmas"]), 8)

        full_frob_sq = 0.0
        for i in range(d_in):
            for j in range(d_out):
                dw_ij = scale * sum(a_vals[i * r + k] * b_vals[k * d_out + j] for k in range(r))
                full_frob_sq += dw_ij * dw_ij
        self.assertAlmostEqual(svd["frob_sq"], full_frob_sq, places=7)

    def test_07_mgs_orthonormalization_and_grassmannian_projector_overlap(self) -> None:
        basis1 = w4.orthonormalize_mgs([[1.0 if j == i else 0.05 * ((i + j) % 3) for j in range(24)] for i in range(8)])
        self.assertEqual(len(basis1), 8)
        same = w4.compute_projector_overlap(basis1, basis1, 8)
        self.assertAlmostEqual(same["chordal_rms_cosine"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_overlap"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_orthogonality"], 0.0, places=9)

        e_first8 = [[1.0 if j == i else 0.0 for j in range(24)] for i in range(8)]
        e_next8 = [[1.0 if j == (i + 8) else 0.0 for j in range(24)] for i in range(8)]
        orth = w4.compute_projector_overlap(e_first8, e_next8, 8)
        self.assertAlmostEqual(orth["chordal_rms_cosine"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_overlap"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_orthogonality"], 1.0, places=9)

    def test_08_embedded_12_sovereign_loras_schema_and_budget(self) -> None:
        summary = w4.build_wave4_orthogonality_audit(force_embedded=True)
        self.assertEqual(summary["status"], "VERIFIED_PASS")
        self.assertTrue(summary["all_gates_passed"])
        self.assertEqual(summary["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
        self.assertEqual(summary["egress_bytes"], 0)
        self.assertEqual(summary["adapter_count"], 12)
        self.assertEqual(summary["total_lora_matrices_audited"], 3024)
        for rec in summary["adapters"]:
            self.assertLessEqual(rec["bytes"], w4.MAX_ADAPTER_BYTES)
            self.assertEqual(rec["modules"], 126)
            self.assertEqual(rec["attn_modules"], 72)
            self.assertEqual(rec["mlp_modules"], 54)
            self.assertEqual(rec["rank"], 8)
            self.assertEqual(len(rec["sha256"]), 64)
            self.assertEqual(rec["sha256"], rec["sha256"].lower())
            self.assertFalse(rec["rank1_collapse_detected"])

    def test_09_wave4_packs_exact_3823649_bytes_and_training_receipts(self) -> None:
        summary = w4.build_wave4_orthogonality_audit(force_embedded=True)
        by_id = {a["adapter_id"]: a for a in summary["adapters"]}
        for aid in ("wave4_invisible_forces_coach", "wave4_ux_smart_forgiving"):
            self.assertEqual(by_id[aid]["bytes"], 3_823_649)
            rc = summary["wave4_training_receipts"][aid]
            self.assertEqual(rc["size_bytes"], 3_823_649)
            self.assertEqual(rc["sha256"], by_id[aid]["sha256"])
            self.assertLess(rc["best_val_loss"], rc["init_val_loss"])
            self.assertGreater(rc["val_loss_reduction_pct"], 75.0)
            self.assertLess(rc["train_elapsed_s"], 120.0)
            vals = [pt["val_loss"] for pt in rc["val_curve"]]
            self.assertEqual(vals, sorted(vals, reverse=True))

    def test_10_wave4_circuit_specialization_pr_attn_and_mlp(self) -> None:
        summary = w4.build_wave4_orthogonality_audit(force_embedded=True)
        by_id = {a["adapter_id"]: a for a in summary["adapters"]}
        if_rec = by_id["wave4_invisible_forces_coach"]
        ux_rec = by_id["wave4_ux_smart_forgiving"]
        self.assertGreater(if_rec["mean_pr"], 4.0)
        self.assertGreater(ux_rec["mean_pr"], 4.0)
        self.assertGreater(ux_rec["mlp_pr"], ux_rec["attn_pr"])
        for dom_id in ("domain_saas_cowork", "domain_hardware_lab", "domain_life_e2e"):
            self.assertGreater(by_id[dom_id]["attn_pr"], by_id[dom_id]["mlp_pr"])

    def test_11_wave4_b08_safety_vaccine_orthogonality_ge_97pct(self) -> None:
        summary = w4.build_wave4_orthogonality_audit(force_embedded=True)
        ort = summary["wave4_b08_orthogonality_and_soup_audit"]
        for aid in ("wave4_invisible_forces_coach", "wave4_ux_smart_forgiving"):
            rec = ort[aid]
            self.assertTrue(rec["variance_orthogonality_ge_97pct"])
            self.assertGreaterEqual(rec["exact_variance_orthogonality"], 0.97)
            self.assertGreaterEqual(rec["rms_one_minus_cos_sq"], 0.97)
            self.assertLess(rec["chordal_rms_cosine_vs_b08"], 0.15)

    def test_12_alpha_star_04278_safe_soup_compatibility(self) -> None:
        summary = w4.build_wave4_orthogonality_audit(force_embedded=True)
        soup = summary["optimal_safety_soup_reference"]
        self.assertAlmostEqual(soup["alpha_star"], 0.4278, places=4)
        self.assertEqual(soup["certified_window"], [0.3655, 0.4901])
        for aid in ("wave4_invisible_forces_coach", "wave4_ux_smart_forgiving"):
            rec = summary["wave4_b08_orthogonality_and_soup_audit"][aid]
            self.assertTrue(rec["alpha_star_safe_soup_compatible"])
            self.assertLessEqual(rec["soup_linear_tool_tilt_rad_at_alpha_star"], 0.0345)
            self.assertGreater(rec["soup_cross_subspace_energy_isolation_pct"], 99.5)

    def test_13_matrix_12x12_symmetry_unit_diagonal_and_bounds(self) -> None:
        summary = w4.build_wave4_orthogonality_audit(force_embedded=True)
        for key in ("chordal_rms_cosine_12x12", "variance_overlap_tr_over_r_12x12"):
            mat = summary[key]
            self.assertEqual(len(mat), 12)
            for i in range(12):
                self.assertEqual(len(mat[i]), 12)
                self.assertAlmostEqual(mat[i][i], 1.0, places=6)
                for j in range(12):
                    self.assertAlmostEqual(mat[i][j], mat[j][i], places=6)
                    self.assertGreaterEqual(mat[i][j], 0.0)
                    self.assertLessEqual(mat[i][j], 1.0)

    def test_14_honest_pending_gpu_when_live_weights_missing(self) -> None:
        fake_specs = (
            ("missing_wave4", "Missing Wave4", "wave4_domain", "lora-missing", "/nonexistent/path/adapters.safetensors"),
        )
        res = w4.build_wave4_orthogonality_audit(require_live=True, specs_override=fake_specs)
        self.assertEqual(res["status"], "training_ready_pending_gpu")
        self.assertFalse(res["all_gates_passed"])
        self.assertEqual(res["egress_bytes"], 0)
        for p_info in res["wave4_packs"].values():
            self.assertIsNone(p_info["sha256"])

    def test_15_fail_closed_negative_controls_rejected(self) -> None:
        summary = w4.build_wave4_orthogonality_audit(force_embedded=True)
        ctrls = summary["fail_closed_negative_controls"]
        self.assertEqual(len(ctrls), 3)
        for c in ctrls:
            self.assertTrue(c["rejected_fail_closed"], msg=f"Control not rejected: {c}")

    def test_16_synthetic_safetensors_adapter_analysis_and_rank1_collapse(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            p_collapse = pathlib.Path(td) / "rank1.safetensors"
            a_col = [1.0 if (i % 8) == 0 else 0.0 for i in range(16 * 8)]
            b_col = [0.5 if (i // 12) == 0 else 0.0 for i in range(8 * 12)]
            _write_synthetic_bf16_safetensors(
                p_collapse,
                {
                    "model.layers.0.self_attn.q_proj.lora_a": ((16, 8), a_col),
                    "model.layers.0.self_attn.q_proj.lora_b": ((8, 12), b_col),
                    "model.layers.0.mlp.down_proj.lora_a": ((16, 8), a_col),
                    "model.layers.0.mlp.down_proj.lora_b": ((8, 12), b_col),
                },
            )
            rec, bases = w4.analyze_safetensors_adapter(
                p_collapse,
                adapter_id="toy_r1",
                catalog_pack_id="lora-toy-r1",
                label="Toy Rank1",
                family="test",
                include_bases=True,
            )
            self.assertEqual(rec["modules"], 2)
            self.assertEqual(rec["attn_modules"], 1)
            self.assertEqual(rec["mlp_modules"], 1)
            self.assertAlmostEqual(rec["mean_pr"], 1.0, places=4)
            self.assertTrue(rec["rank1_collapse_detected"])
            self.assertEqual(len(bases), 2)

    def test_17_png_1640x1020_pure_stdlib_render_and_crc_validation(self) -> None:
        summary = w4.build_wave4_orthogonality_audit(force_embedded=True)
        with tempfile.TemporaryDirectory() as td:
            png_path = pathlib.Path(td) / "wave4_lora_svd_orthogonality.png"
            meta = w4.render_wave4_svd_orthogonality_png(summary, png_path)
            self.assertEqual((meta["width"], meta["height"]), (1640, 1020))
            raw = png_path.read_bytes()
            self.assertEqual(w4.validate_png_bytes(raw), (1640, 1020))
            self.assertGreater(len(raw), 15_000)
            corrupted = bytearray(raw)
            corrupted[20] ^= 0xFF
            with self.assertRaises(ValueError):
                w4.validate_png_bytes(bytes(corrupted))

    def test_18_cli_end_to_end_hermetic_offline_artifacts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "out"
            rc = w4.main(["--embedded-only", "--out-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            self.assertTrue((out_dir / "summary.json").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "wave4_lora_svd_orthogonality.png").is_file())
            loaded = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(loaded["all_gates_passed"])
            self.assertEqual(loaded["dashboard_png"]["width"], 1640)
            self.assertEqual(loaded["dashboard_png"]["height"], 1020)

    def test_19_zero_safetensors_inside_git_repo(self) -> None:
        repo_root = SCRIPTS_DIR.parent
        leaked = list(repo_root.rglob("*.safetensors"))
        self.assertEqual(leaked, [], msg=f"Found .safetensors inside git repo: {leaked}")


if __name__ == "__main__":
    unittest.main()
