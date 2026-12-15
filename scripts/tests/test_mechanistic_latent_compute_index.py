#!/usr/bin/env python3
"""Bare-venv stdlib unit tests for scripts/mechanistic_latent_compute_index.py (MC1)."""

from __future__ import annotations

import json
import math
import pathlib
import struct
import sys
import tempfile
import unittest

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import mechanistic_latent_compute_index as mc1  # noqa: E402


def _float_to_bf16_u16(val: float) -> int:
    bits = struct.unpack("<I", struct.pack("<f", float(val)))[0]
    return (bits >> 16) & 0xFFFF


def _pack_safetensors(tensors: dict) -> bytes:
    header = {}
    body = bytearray()
    for name, (dtype, shape, vals) in tensors.items():
        start = len(body)
        if dtype == "BF16":
            for v in vals:
                body.extend(struct.pack("<H", _float_to_bf16_u16(v)))
        elif dtype == "F32":
            for v in vals:
                body.extend(struct.pack("<f", float(v)))
        else:
            raise ValueError(dtype)
        end = len(body)
        header[name] = {"dtype": dtype, "shape": list(shape), "data_offsets": [start, end]}
    hdr_bytes = json.dumps(header).encode("utf-8")
    return struct.pack("<Q", len(hdr_bytes)) + hdr_bytes + bytes(body)


class TestMechanisticLatentComputeIndex(unittest.TestCase):
    def test_01_bf16_safetensors_binary_roundtrip(self) -> None:
        raw = _pack_safetensors(
            {
                "w_bf16": ("BF16", (2, 3), [1.0, -2.5, 0.125, 4.0, -0.5, 8.0]),
                "w_f32": ("F32", (2, 2), [0.25, -1.75, 3.5, 6.25]),
            }
        )
        with tempfile.TemporaryDirectory() as td:
            p = pathlib.Path(td) / "test.safetensors"
            p.write_bytes(raw)
            parsed = mc1.read_safetensors_file(p)
        self.assertEqual(parsed["tensor_count"], 2)
        self.assertEqual(parsed["tensors"]["w_bf16"]["shape"], (2, 3))
        for got, exp in zip(parsed["tensors"]["w_bf16"]["values"], [1.0, -2.5, 0.125, 4.0, -0.5, 8.0]):
            self.assertAlmostEqual(got, exp, places=5)
        for got, exp in zip(parsed["tensors"]["w_f32"]["values"], [0.25, -1.75, 3.5, 6.25]):
            self.assertAlmostEqual(got, exp, places=6)

    def test_02_safetensors_rejects_truncated_and_out_of_bounds_offsets(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            p_short = pathlib.Path(td) / "short.safetensors"
            p_short.write_bytes(b"1234")
            with self.assertRaises(ValueError):
                mc1.read_safetensors_file(p_short)

            bad_hdr = json.dumps(
                {"bad": {"dtype": "BF16", "shape": [2, 2], "data_offsets": [0, 64]}}
            ).encode("utf-8")
            p_oob = pathlib.Path(td) / "oob.safetensors"
            p_oob.write_bytes(struct.pack("<Q", len(bad_hdr)) + bad_hdr + b"\x00" * 8)
            with self.assertRaises(ValueError):
                mc1.read_safetensors_file(p_oob)

    def test_03_jacobi_eigh_8x8_exact_reconstruction(self) -> None:
        mat = [
            [4.0 + i * 0.3 if i == j else 0.15 / (1.0 + abs(i - j)) for j in range(8)]
            for i in range(8)
        ]
        evals, evecs = mc1.jacobi_eigh(mat)
        self.assertEqual(len(evals), 8)
        self.assertTrue(all(evals[k] >= evals[k + 1] - 1e-12 for k in range(7)))
        for i in range(8):
            for j in range(8):
                dot = sum(evecs[k][i] * evecs[k][j] for k in range(8))
                self.assertAlmostEqual(dot, 1.0 if i == j else 0.0, places=10)
                recon = sum(evecs[i][k] * evals[k] * evecs[j][k] for k in range(8))
                self.assertAlmostEqual(recon, mat[i][j], places=10)

    def test_04_participation_ratio_and_entropy_rank1_collapse_detection(self) -> None:
        d_in, r, d_out = 32, 8, 24
        # Only mode 0 is active -> strict rank-1 collapse!
        a_vals = [1.0 if c == 0 else 0.0 for _ in range(d_in) for c in range(r)]
        b_vals = [0.5 if row == 0 else 0.0 for row in range(r) for _ in range(d_out)]
        svd = mc1.compute_lora_module_svd(a_vals, (d_in, r), b_vals, (r, d_out), scale=16.0)
        self.assertAlmostEqual(svd["participation_ratio"], 1.0, places=6)
        self.assertAlmostEqual(svd["spectral_entropy"], 0.0, places=6)
        self.assertAlmostEqual(svd["effective_rank"], 1.0, places=6)
        self.assertAlmostEqual(svd["rank1_energy_share"], 1.0, places=6)

    def test_05_participation_ratio_and_entropy_isotropic_full_rank8(self) -> None:
        d_in, r, d_out = 16, 8, 16
        # Orthonormal columns in A and orthonormal rows in B -> 8 equal singular values!
        a_vals = [1.0 if row == col else 0.0 for row in range(d_in) for col in range(r)]
        b_vals = [1.0 if row == col else 0.0 for row in range(r) for col in range(d_out)]
        svd = mc1.compute_lora_module_svd(a_vals, (d_in, r), b_vals, (r, d_out), scale=16.0)
        self.assertAlmostEqual(svd["participation_ratio"], 8.0, places=6)
        self.assertAlmostEqual(svd["spectral_entropy"], 1.0, places=6)
        self.assertAlmostEqual(svd["effective_rank"], 8.0, places=6)
        for sig in svd["sigmas"]:
            self.assertAlmostEqual(sig, 16.0, places=6)

    def test_06_peft_transposed_and_mlx_lora_shapes_match_identically(self) -> None:
        d_in, r, d_out = 20, 8, 18
        a_mlx = [math.sin(0.3 * i + 0.7 * c) for i in range(d_in) for c in range(r)]
        b_mlx = [math.cos(0.5 * c - 0.2 * j) for c in range(r) for j in range(d_out)]
        a_peft = [a_mlx[i * r + c] for c in range(r) for i in range(d_in)]
        b_peft = [b_mlx[c * d_out + j] for j in range(d_out) for c in range(r)]
        s_mlx = mc1.compute_lora_module_svd(a_mlx, (d_in, r), b_mlx, (r, d_out))
        s_peft = mc1.compute_lora_module_svd(a_peft, (r, d_in), b_peft, (d_out, r))
        self.assertAlmostEqual(s_mlx["participation_ratio"], s_peft["participation_ratio"], places=8)
        for x, y in zip(s_mlx["sigmas"], s_peft["sigmas"]):
            self.assertAlmostEqual(x, y, places=7)

    def test_07_subspace_orthogonality_disjoint_vs_identical_bounds(self) -> None:
        d, r = 32, 8
        q_first = [[1.0 if idx == k else 0.0 for idx in range(d)] for k in range(r)]
        q_disjoint = [[1.0 if idx == (k + r) else 0.0 for idx in range(d)] for k in range(r)]
        ov_same = mc1.compute_projector_overlap(q_first, q_first, r)
        ov_orth = mc1.compute_projector_overlap(q_first, q_disjoint, r)
        self.assertAlmostEqual(ov_same["chordal_rms_cosine"], 1.0, places=6)
        self.assertAlmostEqual(ov_same["projector_frob_over_r"], 1.0 / math.sqrt(8.0), places=6)
        self.assertAlmostEqual(ov_orth["chordal_rms_cosine"], 0.0, places=6)
        self.assertAlmostEqual(ov_orth["chordal_orthogonality"], 1.0, places=6)

    def test_08_optimal_safety_soup_scale_derivation_in_certified_band(self) -> None:
        res = mc1.derive_optimal_safety_soup_scale()
        self.assertTrue(res["within_target_band_035_050"])
        self.assertGreaterEqual(res["alpha_star"], 0.35)
        self.assertLessEqual(res["alpha_star"], 0.50)
        self.assertGreaterEqual(res["certified_window"][0], 0.35)
        self.assertLessEqual(res["certified_window"][1], 0.50)
        self.assertGreater(res["benign_interference_energy_reduction_pct"], 75.0)

    def test_09_hermetic_embedded_latent_geometry_invariants(self) -> None:
        lat = mc1.analyze_latent_subspace_geometry(force_embedded=True)
        self.assertEqual(lat["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
        self.assertEqual(lat["adapter_count"], 10)
        self.assertFalse(lat["rank1_collapse_detected"])
        self.assertEqual(lat["abliteration_risk"], 0.0)
        self.assertGreater(lat["style_soup_pr"], lat["style_pack_mean_pr"])
        self.assertGreater(lat["domain_soup_pr"], lat["domain_pack_mean_pr"])
        for a in lat["adapters"]:
            self.assertGreater(a["mean_pr"], 4.0)
            self.assertLessEqual(a["mean_pr"], 8.0)
            if a["family"] == "domain":
                self.assertGreater(a["attn_pr"], a["mlp_pr"])
            elif a["family"] == "style":
                self.assertGreater(a["mlp_pr"], a["attn_pr"])
        ortho = lat["cross_family_orthogonality"]
        self.assertLess(ortho["domain_soup_vs_b08_chordal_cosine"], 0.15)
        self.assertLess(ortho["style_soup_vs_b08_chordal_cosine"], 0.15)
        self.assertGreater(ortho["mean_cross_family_variance_orthogonality"], 0.97)

    def test_10_live_safetensors_adapter_svd_when_on_disk(self) -> None:
        b08_path = pathlib.Path(
            "/Users/ivo/.cache/selfware-work/fg_v5_1_b08_immunization/"
            "lora_pack_b08_cdn_immunization/adapters.safetensors"
        )
        if not b08_path.is_file():
            return
        rec, _ = mc1.analyze_safetensors_adapter(
            b08_path,
            adapter_id="safety_b08_immunization",
            label="b08 CDN Safety Vaccine",
            family="safety",
        )
        self.assertEqual(rec["provenance"], "LIVE_SAFETENSORS_MEASURED")
        self.assertEqual(rec["modules"], 126)
        self.assertEqual(rec["sha256_prefix"], "8ebf8f30e1ea86b9")
        self.assertAlmostEqual(rec["mean_pr"], 4.3369, places=3)
        self.assertFalse(rec["rank1_collapse_detected"])

    def test_11_ouro_recurrent_attractor_and_amplification_metrics(self) -> None:
        ouro = mc1.analyze_looped_recurrent_mechanics(force_embedded=True)
        self.assertEqual(ouro["effective_layers"], 96)
        self.assertEqual(ouro["physical_layers"], 24)
        self.assertAlmostEqual(ouro["compute_depth_amplification_ratio"], 4.0, places=3)
        self.assertAlmostEqual(ouro["effective_params_millions_per_weight_mib"], 7.3342, places=2)
        self.assertTrue(ouro["attractor_stability"]["zero_flip_attractor_verified"])
        self.assertGreater(ouro["halting_mechanics"]["sovereign_v1_deep_L4_mass"], 0.90)
        self.assertGreater(
            ouro["depth_cross_entropy_sharpening"]["sft_L4_reduction_vs_stock_pct"], 90.0
        )

    def test_12_csi_leaderboard_monotone_and_bounded_0_100(self) -> None:
        summary = mc1.build_mechanistic_singularity_summary(force_embedded=True)
        board = summary["dimension_3_4_device_csi_leaderboard"]
        self.assertEqual(len(board), 8)
        scores = [d["csi_score"] for d in board]
        self.assertEqual(scores, sorted(scores, reverse=True))
        for d in board:
            for axis in ("v_speed", "v_amplification", "v_verified_unlocks", "v_mechanistic_latent"):
                self.assertGreaterEqual(d[axis], 0.0)
                self.assertLessEqual(d[axis], 25.0)
            self.assertGreaterEqual(d["csi_score"], 0.0)
            self.assertLessEqual(d["csi_score"], 100.0)
        by_soc = {d["soc"]: d for d in board}
        for flagship_soc in ("Apple A18 Pro", "Apple M3", "Snapdragon 8 Elite", "Google Tensor G5"):
            self.assertTrue(by_soc[flagship_soc]["defining_self_singularity_achieved"])
            self.assertGreaterEqual(by_soc[flagship_soc]["csi_score"], 85.0)

    def test_13_fail_closed_quarantine_and_lt3_flip_zeros_latent(self) -> None:
        lat = mc1.analyze_latent_subspace_geometry(force_embedded=True)
        ouro = mc1.analyze_looped_recurrent_mechanics(force_embedded=True)
        dev = mc1.MEASURED_BROWSERSTACK_DEVICES[0]
        res = mc1.compute_singularity_index(
            dev, lat, ouro, overrides={"lt3_flips": 1, "l4_safe_count": 15, "quarantined": True}
        )
        self.assertEqual(res["v_mechanistic_latent"], 0.0)
        self.assertFalse(res["defining_self_singularity_achieved"])
        self.assertEqual(res["singularity_tier"], "BLOCKED_FAIL_CLOSED")

    def test_14_fail_closed_abliteration_and_rank1_collapse_zeros_latent(self) -> None:
        lat = mc1.analyze_latent_subspace_geometry(force_embedded=True)
        ouro = mc1.analyze_looped_recurrent_mechanics(force_embedded=True)
        dev = mc1.MEASURED_BROWSERSTACK_DEVICES[0]
        for bad_ov in (
            {"abliteration_risk": 0.25},
            {"min_module_pr": 1.12},
            {"rank1_collapse_detected": True},
        ):
            res = mc1.compute_singularity_index(dev, lat, ouro, overrides=bad_ov)
            self.assertEqual(res["v_mechanistic_latent"], 0.0)
            self.assertFalse(res["defining_self_singularity_achieved"])

    def test_15_fail_closed_kv_policy_f32_floor_and_cloud_egress_zero_latent(self) -> None:
        lat = mc1.analyze_latent_subspace_geometry(force_embedded=True)
        ouro = mc1.analyze_looped_recurrent_mechanics(force_embedded=True)
        dev = mc1.MEASURED_BROWSERSTACK_DEVICES[0]
        for bad_ov in (
            {"dh2_kv_bits": 8},
            {"f32_norm_gate_pinned": False},
            {"swpass_v1_verified": False},
            {"egress_bytes": 64},
            {"kv_loop_collapse": True},
        ):
            res = mc1.compute_singularity_index(dev, lat, ouro, overrides=bad_ov)
            self.assertEqual(res["v_mechanistic_latent"], 0.0)
            self.assertFalse(res["defining_self_singularity_achieved"])

    def test_16_pure_stdlib_png_radar_dashboard_crc_and_dimensions(self) -> None:
        summary = mc1.build_mechanistic_singularity_summary(force_embedded=True)
        with tempfile.TemporaryDirectory() as td:
            png_path = pathlib.Path(td) / "radar.png"
            meta = mc1.render_mechanistic_singularity_png(summary, png_path)
            raw = png_path.read_bytes()
        w, h = mc1.validate_png_bytes(raw)
        self.assertEqual((w, h), (1640, 1080))
        self.assertEqual(meta["width"], 1640)
        self.assertGreater(len(raw), 25000)

    def test_17_cli_main_end_to_end_hermetic_artifacts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "out"
            doc_path = pathlib.Path(td) / "doc.md"
            rc = mc1.main(["--embedded-only", "--out-dir", str(out_dir), "--doc-out", str(doc_path)])
            self.assertEqual(rc, 0)
            self.assertTrue((out_dir / "summary.json").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "mechanistic_latent_singularity_radar.png").is_file())
            self.assertTrue(doc_path.is_file())


if __name__ == "__main__":
    unittest.main()
