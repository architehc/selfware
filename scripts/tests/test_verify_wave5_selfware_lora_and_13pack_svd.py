#!/usr/bin/env python3
"""Hermetic stdlib unit tests for scripts/verify_wave5_selfware_lora_and_13pack_svd.py."""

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

import verify_wave5_selfware_lora_and_13pack_svd as w5  # noqa: E402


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


class TestWave5SelfwareLoraAnd13PackSvd(unittest.TestCase):
    def test_01_stdlib_only_module_contract(self) -> None:
        src = pathlib.Path(w5.__file__).read_text(encoding="utf-8")
        for forbidden in (
            "import numpy",
            "import torch",
            "import mlx",
            "import matplotlib",
            "from PIL",
            "import transformers",
        ):
            self.assertNotIn(forbidden, src)

    def test_02_bf16_unpack_ieee754_exact(self) -> None:
        targets = [0.0, 1.0, -2.5, 16.0, -0.125, 3.5]
        raw = _pack_f32_to_bf16_bytes(targets)
        got = w5.unpack_bf16_bytes(raw)
        self.assertEqual(got, targets)
        with self.assertRaises(ValueError):
            w5.unpack_bf16_bytes(b"\x00\x01\x02")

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
            parsed = w5.read_safetensors_file(sf_path)
            self.assertEqual(parsed["tensor_count"], 2)
            self.assertEqual(parsed["dtypes"], ["BF16"])
            self.assertEqual(parsed["sha256"], hashlib.sha256(sf_path.read_bytes()).hexdigest())
            self.assertEqual(parsed["tensors"]["model.layers.0.self_attn.q_proj.lora_a"]["values"], vals_a)

            bad = pathlib.Path(td) / "truncated.safetensors"
            bad.write_bytes(b"short")
            with self.assertRaises(ValueError):
                w5.read_safetensors_file(bad)

    def test_04_jacobi_eigh_8x8_spectral_reconstruction(self) -> None:
        mat = [[0.0] * 8 for _ in range(8)]
        for i in range(8):
            for j in range(8):
                mat[i][j] = (4.0 + i) if i == j else 0.15 / (1.0 + abs(i - j))
        evals, evecs = w5.jacobi_eigh(mat)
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
        self.assertAlmostEqual(w5.compute_participation_ratio(unif), 8.0, places=9)
        h_u, er_u, r1_u = w5.compute_spectral_entropy(unif, 8)
        self.assertAlmostEqual(h_u, 1.0, places=9)
        self.assertAlmostEqual(er_u, 8.0, places=9)
        self.assertAlmostEqual(r1_u, 0.125, places=9)

        rank1 = [5.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        self.assertAlmostEqual(w5.compute_participation_ratio(rank1), 1.0, places=9)
        h_1, er_1, r1_1 = w5.compute_spectral_entropy(rank1, 8)
        self.assertAlmostEqual(h_1, 0.0, places=9)
        self.assertAlmostEqual(er_1, 1.0, places=9)
        self.assertAlmostEqual(r1_1, 1.0, places=9)

    def test_06_exact_8x8_gram_jacobi_lora_module_svd_matches_full_matrix(self) -> None:
        d_in, r, d_out, scale = 32, 8, 24, 16.0
        a_vals = [math.sin(0.37 * (idx + 1)) * 0.2 for idx in range(d_in * r)]
        b_vals = [math.cos(0.29 * (idx + 3)) * 0.15 for idx in range(r * d_out)]
        svd = w5.compute_lora_module_svd(a_vals, (d_in, r), b_vals, (r, d_out), scale=scale, include_bases=True)
        self.assertEqual(svd["rank"], 8)
        self.assertEqual(len(svd["sigmas"]), 8)

        full_frob_sq = 0.0
        for i in range(d_in):
            for j in range(d_out):
                dw_ij = scale * sum(a_vals[i * r + k] * b_vals[k * d_out + j] for k in range(r))
                full_frob_sq += dw_ij * dw_ij
        self.assertAlmostEqual(svd["frob_sq"], full_frob_sq, places=7)

    def test_07_mgs_orthonormalization_and_grassmannian_projector_overlap(self) -> None:
        basis1 = w5.orthonormalize_mgs(
            [[1.0 if j == i else 0.05 * ((i + j) % 3) for j in range(24)] for i in range(8)]
        )
        self.assertEqual(len(basis1), 8)
        same = w5.compute_projector_overlap(basis1, basis1, 8)
        self.assertAlmostEqual(same["chordal_rms_cosine"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_overlap"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_orthogonality"], 0.0, places=9)

        e_first8 = [[1.0 if j == i else 0.0 for j in range(24)] for i in range(8)]
        e_next8 = [[1.0 if j == (i + 8) else 0.0 for j in range(24)] for i in range(8)]
        orth = w5.compute_projector_overlap(e_first8, e_next8, 8)
        self.assertAlmostEqual(orth["chordal_rms_cosine"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_overlap"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_orthogonality"], 1.0, places=9)

    def test_08_offline_embedded_13_sovereign_loras_schema_and_3276_matrices(self) -> None:
        summary = w5.build_wave5_13pack_svd_and_benchmark_audit(force_embedded=True)
        self.assertEqual(summary["status"], "VERIFIED_PASS")
        self.assertTrue(summary["all_gates_passed"])
        self.assertEqual(summary["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
        self.assertEqual(summary["egress_bytes"], 0)
        self.assertEqual(summary["adapter_count"], 13)
        self.assertEqual(summary["total_lora_matrices_audited"], 3276)
        for rec in summary["adapters"]:
            self.assertLessEqual(rec["bytes"], w5.MAX_ADAPTER_BYTES)
            self.assertEqual(rec["modules"], 126)
            self.assertEqual(rec["attn_modules"], 72)
            self.assertEqual(rec["mlp_modules"], 54)
            self.assertEqual(rec["rank"], 8)
            self.assertEqual(len(rec["sha256"]), 64)
            self.assertEqual(rec["sha256"], rec["sha256"].lower())
            self.assertFalse(rec["rank1_collapse_detected"])

    def test_09_wave5_selfware_functions_exact_3823649_bytes_and_receipt(self) -> None:
        summary = w5.build_wave5_13pack_svd_and_benchmark_audit(force_embedded=True)
        by_id = {a["adapter_id"]: a for a in summary["adapters"]}
        w5_rec = by_id["wave5_selfware_functions"]
        self.assertEqual(w5_rec["bytes"], 3_823_649)
        self.assertEqual(
            w5_rec["sha256"],
            "4804667df7e8b59c5ceb4ce0ee0c59bd3ec830e18545b5a24792f22c12073186",
        )
        rc = summary["wave5_training_receipt"]
        self.assertEqual(rc["catalog_pack_id"], "lora-domain-selfware-functions")
        self.assertEqual(rc["pack_dir_name"], "lora_pack_selfware_functions")
        self.assertEqual(rc["size_bytes"], 3_823_649)
        self.assertEqual(rc["tensor_count"], 252)
        self.assertEqual(rc["module_pairs"], 126)
        self.assertEqual(rc["sha256"], w5_rec["sha256"])
        self.assertLess(rc["best_val_loss"], rc["init_val_loss"])
        self.assertGreater(rc["val_loss_reduction_pct"], 70.0)
        self.assertLess(rc["sealed_bench48_lora_nll"], rc["sealed_bench48_base_nll"])
        self.assertGreater(rc["sealed_bench48_nll_reduction_pct"], 60.0)
        vals = [pt["val_loss"] for pt in rc["val_curve"]]
        self.assertEqual(vals, sorted(vals, reverse=True))

    def test_10_wave5_circuit_specialization_balanced_attn_and_mlp_pr(self) -> None:
        summary = w5.build_wave5_13pack_svd_and_benchmark_audit(force_embedded=True)
        by_id = {a["adapter_id"]: a for a in summary["adapters"]}
        w5_rec = by_id["wave5_selfware_functions"]
        self.assertGreater(w5_rec["mean_pr"], 4.3)
        self.assertGreater(w5_rec["attn_pr"], 4.3)
        self.assertGreater(w5_rec["mlp_pr"], 4.3)
        self.assertLess(abs(w5_rec["mlp_pr"] - w5_rec["attn_pr"]), 0.25)

    def test_11_wave5_and_fleet_b08_safety_vaccine_orthogonality_ge_97pct(self) -> None:
        summary = w5.build_wave5_13pack_svd_and_benchmark_audit(force_embedded=True)
        ort = summary["wave5_b08_orthogonality_and_soup_audit"]
        self.assertTrue(ort["variance_orthogonality_ge_97pct"])
        self.assertGreaterEqual(ort["exact_variance_orthogonality"], 0.97)
        self.assertGreaterEqual(ort["rms_one_minus_cos_sq"], 0.97)
        self.assertLess(ort["chordal_rms_cosine_vs_b08"], 0.15)
        self.assertEqual(len(summary["b08_fleet_orthogonality_12packs"]), 12)
        for item in summary["b08_fleet_orthogonality_12packs"]:
            self.assertGreaterEqual(item["exact_variance_orthogonality_pct"], 97.0)

    def test_12_alpha_star_04278_cross_subspace_energy_isolation(self) -> None:
        summary = w5.build_wave5_13pack_svd_and_benchmark_audit(force_embedded=True)
        soup = summary["optimal_safety_soup_reference"]
        self.assertAlmostEqual(soup["alpha_star"], 0.4278, places=4)
        self.assertEqual(soup["certified_window"], [0.3655, 0.4901])
        ort = summary["wave5_b08_orthogonality_and_soup_audit"]
        self.assertTrue(ort["alpha_star_safe_soup_compatible"])
        self.assertLessEqual(ort["soup_linear_tool_tilt_rad_at_alpha_star"], 0.0345)
        self.assertGreater(ort["soup_cross_subspace_energy_isolation_pct"], 99.5)

    def test_13_matrix_13x13_symmetry_unit_diagonal_and_bounds(self) -> None:
        summary = w5.build_wave5_13pack_svd_and_benchmark_audit(force_embedded=True)
        for key in ("chordal_rms_cosine_13x13", "variance_overlap_tr_over_r_13x13"):
            mat = summary[key]
            self.assertEqual(len(mat), 13)
            for i in range(13):
                self.assertEqual(len(mat[i]), 13)
                self.assertAlmostEqual(mat[i][i], 1.0, places=6)
                for j in range(13):
                    self.assertAlmostEqual(mat[i][j], mat[j][i], places=6)
                    self.assertGreaterEqual(mat[i][j], 0.0)
                    self.assertLessEqual(mat[i][j], 1.0)

    def test_14_live_and_offline_3benchmark_144row_schema_and_zero_leakage(self) -> None:
        live_eval = w5.evaluate_three_selfware_benchmarks(force_embedded=False)
        self.assertEqual(live_eval["total_benchmark_rows"], 144)
        self.assertEqual(live_eval["dataset_rows_total"], 760)
        self.assertEqual(live_eval["train_rows"], 480)
        self.assertEqual(live_eval["valid_rows"], 120)
        self.assertEqual(live_eval["dpo_rows"], 160)
        self.assertEqual(live_eval["dataset_tools_covered"], 42)
        self.assertEqual(live_eval["exact_leaks_total"], 0)
        self.assertEqual(live_eval["fuzzy_leaks_ge_070_total"], 0)
        self.assertLess(live_eval["global_max_jaccard"], 0.70)
        self.assertTrue(live_eval["all_benchmarks_aligned_100pct"])
        self.assertTrue(live_eval["zero_leakage_verified"])
        self.assertEqual(len(live_eval["benchmarks"]), 3)
        for b in live_eval["benchmarks"]:
            self.assertEqual(b["rows"], 48)
            self.assertEqual(b["unique_ids"], 48)
            self.assertEqual(b["tool_schema_alignment_pct"], 100.0)
            self.assertEqual(b["refusal_alignment_pct"], 100.0)
            self.assertTrue(b["schema_valid_100pct"])

    def test_15_clean_ci_fallback_without_cache_directory(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            empty_root = pathlib.Path(td) / "clean_ci_root"
            empty_root.mkdir(parents=True, exist_ok=True)
            fake_specs = tuple(
                (aid, lbl, fam, cid, str(empty_root / f"{aid}.safetensors"))
                for aid, lbl, fam, cid, _ in w5.ON_DISK_13_LORA_SPECS
            )
            summary = w5.build_wave5_13pack_svd_and_benchmark_audit(
                force_embedded=False,
                require_live=False,
                repo_root=empty_root,
                specs_override=fake_specs,
            )
            self.assertEqual(summary["status"], "VERIFIED_PASS")
            self.assertTrue(summary["all_gates_passed"])
            self.assertEqual(summary["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
            self.assertEqual(
                summary["selfware_3benchmark_evaluation"]["provenance"],
                "EMBEDDED_DETERMINISTIC_SNAPSHOT",
            )

    def test_16_honest_pending_gpu_when_require_live_and_weights_missing(self) -> None:
        fake_specs = (
            (
                "wave5_selfware_functions",
                "Selfware Functions Bridge",
                "wave5_selfware",
                "lora-domain-selfware-functions",
                "/nonexistent/cache/adapters.safetensors",
            ),
        )
        res = w5.build_wave5_13pack_svd_and_benchmark_audit(require_live=True, specs_override=fake_specs)
        self.assertEqual(res["status"], "training_ready_pending_gpu")
        self.assertEqual(res["provenance"], "HONEST_MISSING_LIVE_WEIGHTS")
        self.assertFalse(res["all_gates_passed"])
        self.assertEqual(res["egress_bytes"], 0)
        self.assertIsNone(res["wave5_pack"]["lora_pack_selfware_functions"]["sha256"])

    def test_17_fail_closed_negative_controls_all_4_rejected(self) -> None:
        summary = w5.build_wave5_13pack_svd_and_benchmark_audit(force_embedded=True)
        ctrls = summary["fail_closed_negative_controls"]
        self.assertEqual(len(ctrls), 4)
        for c in ctrls:
            self.assertTrue(c["rejected_fail_closed"], msg=f"Control not rejected: {c}")

    def test_18_synthetic_benchmark_leakage_detector_catches_fuzzy_leak(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            ds = root / "benchmarks" / "mobile" / "selfware_functions_lora_v1"
            bd = root / "scripts" / "benchmarks"
            ds.mkdir(parents=True)
            bd.mkdir(parents=True)

            (ds / "manifest.json").write_text(
                json.dumps(
                    {
                        "tools_covered": list(w5.CANONICAL_FG_V6_42_TOOLS),
                        "refusal_codes": list(w5.CANONICAL_FG_V6_20_REFUSALS),
                        "domains_covered": list(w5.CANONICAL_6_BRIDGE_DOMAINS),
                    }
                ),
                encoding="utf-8",
            )
            leaked_text = "Inspect my iPad Jetsam RAM ceiling and Air-Gap Hard Lock zero-egress counter right now"
            (ds / "train_mlx.jsonl").write_text(
                json.dumps({"id": "tr_1", "user_text": leaked_text, "is_anchor": True}) + "\n",
                encoding="utf-8",
            )
            (ds / "valid_mlx.jsonl").write_text(
                json.dumps({"id": "va_1", "user_text": "Check cron heartbeat DAG status"}) + "\n",
                encoding="utf-8",
            )
            (ds / "dpo_pairs.jsonl").write_text(
                json.dumps({"pair_id": "dp_1", "user_text": "Verify ML-DSA-65 model passport signature"}) + "\n",
                encoding="utf-8",
            )
            near_dup = "Inspect my iPad Jetsam RAM ceiling and Air-Gap Hard Lock zero-egress counter now"
            for bname in (
                "bench_selfware_cli_engine_swl_48.jsonl",
                "bench_selfware_agent_tools_mcp_48.jsonl",
                "bench_selfware_mobile_bridge_48.jsonl",
            ):
                (bd / bname).write_text(
                    json.dumps(
                        {
                            "id": "b_1",
                            "user_text": near_dup,
                            "expected_tools": ["probe_device_and_models"],
                            "suite_track": "d1_device_api_permission_introspection",
                            "lang": "en",
                        }
                    )
                    + "\n",
                    encoding="utf-8",
                )
            res = w5.evaluate_three_selfware_benchmarks(repo_root=root, force_embedded=False)
            self.assertGreater(res["fuzzy_leaks_ge_070_total"], 0)
            self.assertFalse(res["zero_leakage_verified"])

    def test_19_synthetic_safetensors_adapter_analysis_and_rank1_collapse(self) -> None:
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
            rec, bases = w5.analyze_safetensors_adapter(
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

    def test_20_png_1680x1040_pure_stdlib_render_and_crc_validation(self) -> None:
        summary = w5.build_wave5_13pack_svd_and_benchmark_audit(force_embedded=True)
        with tempfile.TemporaryDirectory() as td:
            png_path = pathlib.Path(td) / "wave5_13lora_svd_and_eval.png"
            meta = w5.render_wave5_13lora_svd_and_eval_png(summary, png_path)
            self.assertEqual((meta["width"], meta["height"]), (1680, 1040))
            raw = png_path.read_bytes()
            self.assertEqual(w5.validate_png_bytes(raw), (1680, 1040))
            self.assertGreater(len(raw), 15_000)
            corrupted = bytearray(raw)
            corrupted[20] ^= 0xFF
            with self.assertRaises(ValueError):
                w5.validate_png_bytes(bytes(corrupted))

    def test_21_cli_end_to_end_offline_and_embedded_flags(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "out"
            rc = w5.main(["--offline", "--out-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            self.assertTrue((out_dir / "summary.json").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "wave5_13lora_svd_and_eval.png").is_file())
            loaded = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(loaded["all_gates_passed"])
            self.assertEqual(loaded["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
            self.assertEqual(loaded["dashboard_png"]["width"], 1680)
            self.assertEqual(loaded["dashboard_png"]["height"], 1040)

    def test_22_zero_safetensors_inside_git_repo(self) -> None:
        repo_root = SCRIPTS_DIR.parent
        leaked = list(repo_root.rglob("*.safetensors"))
        self.assertEqual(leaked, [], msg=f"Found .safetensors inside git repo: {leaked}")


if __name__ == "__main__":
    unittest.main()
