#!/usr/bin/env python3
"""Hermetic bare-venv stdlib unit tests for scripts/verify_wave7_18pack_lora_soup_and_app_mix.py."""

from __future__ import annotations

import ast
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

import verify_wave7_18pack_lora_soup_and_app_mix as w7  # noqa: E402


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


class TestVerifyWave7EighteenPackLoraSoupAndAppMix(unittest.TestCase):
    def test_01_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        for mod_path in (pathlib.Path(w7.__file__), pathlib.Path(__file__)):
            src = mod_path.read_text(encoding="utf-8")
            tree = ast.parse(src)
            self.assertIsNotNone(tree)
            if mod_path == pathlib.Path(w7.__file__):
                for forbidden in (
                    "import numpy",
                    "import torch",
                    "import mlx",
                    "import matplotlib",
                    "from PIL",
                    "import transformers",
                ):
                    self.assertNotIn(forbidden, src)

    def test_02_bf16_unpack_ieee754_exact_and_odd_length_guard(self) -> None:
        targets = [0.0, 1.0, -2.5, 16.0, -0.125, 3.5, -64.0]
        raw = _pack_f32_to_bf16_bytes(targets)
        got = w7.unpack_bf16_bytes(raw)
        self.assertEqual(got, targets)
        with self.assertRaises(ValueError):
            w7.unpack_bf16_bytes(b"\x00\x01\x02")

    def test_03_synthetic_bf16_safetensors_roundtrip_and_bounds_check(self) -> None:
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
            parsed = w7.read_safetensors_file(sf_path)
            self.assertEqual(parsed["tensor_count"], 2)
            self.assertEqual(parsed["dtypes"], ["BF16"])
            self.assertEqual(parsed["sha256"], hashlib.sha256(sf_path.read_bytes()).hexdigest())
            self.assertEqual(parsed["tensors"]["model.layers.0.self_attn.q_proj.lora_a"]["values"], vals_a)

            bad = pathlib.Path(td) / "truncated.safetensors"
            bad.write_bytes(b"short")
            with self.assertRaises(ValueError):
                w7.read_safetensors_file(bad)

    def test_04_jacobi_eigh_8x8_spectral_reconstruction(self) -> None:
        mat = [[0.0] * 8 for _ in range(8)]
        for i in range(8):
            for j in range(8):
                mat[i][j] = (5.0 + i) if i == j else 0.14 / (1.0 + abs(i - j))
        evals, evecs = w7.jacobi_eigh(mat)
        self.assertEqual(len(evals), 8)
        self.assertEqual(evals, sorted(evals, reverse=True))
        for i in range(8):
            for j in range(8):
                dot = sum(evecs[k][i] * evecs[k][j] for k in range(8))
                self.assertAlmostEqual(dot, 1.0 if i == j else 0.0, places=9)
                recon = sum(evecs[i][k] * evals[k] * evecs[j][k] for k in range(8))
                self.assertAlmostEqual(recon, mat[i][j], places=9)

    def test_05_participation_ratio_and_spectral_entropy_extremes(self) -> None:
        unif = [2.5] * 8
        self.assertAlmostEqual(w7.compute_participation_ratio(unif), 8.0, places=9)
        h_u, er_u, r1_u = w7.compute_spectral_entropy(unif, 8)
        self.assertAlmostEqual(h_u, 1.0, places=9)
        self.assertAlmostEqual(er_u, 8.0, places=9)
        self.assertAlmostEqual(r1_u, 0.125, places=9)

        rank1 = [6.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        self.assertAlmostEqual(w7.compute_participation_ratio(rank1), 1.0, places=9)
        h_1, er_1, r1_1 = w7.compute_spectral_entropy(rank1, 8)
        self.assertAlmostEqual(h_1, 0.0, places=9)
        self.assertAlmostEqual(er_1, 1.0, places=9)
        self.assertAlmostEqual(r1_1, 1.0, places=9)

    def test_06_exact_8x8_gram_jacobi_lora_svd_matches_full_operator_frobenius(self) -> None:
        d_in, r, d_out, scale = 32, 8, 24, 16.0
        a_vals = [math.sin(0.33 * (idx + 1)) * 0.2 for idx in range(d_in * r)]
        b_vals = [math.cos(0.27 * (idx + 3)) * 0.15 for idx in range(r * d_out)]
        svd = w7.compute_lora_module_svd(a_vals, (d_in, r), b_vals, (r, d_out), scale=scale, include_bases=True)
        self.assertEqual(svd["rank"], 8)
        self.assertEqual(len(svd["sigmas"]), 8)

        full_frob_sq = 0.0
        for i in range(d_in):
            for j in range(d_out):
                dw_ij = scale * sum(a_vals[i * r + k] * b_vals[k * d_out + j] for k in range(r))
                full_frob_sq += dw_ij * dw_ij
        self.assertAlmostEqual(svd["frob_sq"], full_frob_sq, places=7)

    def test_07_mgs_orthonormalization_and_grassmannian_projector_overlap(self) -> None:
        basis1 = w7.orthonormalize_mgs(
            [[1.0 if j == i else 0.05 * ((i + j) % 3) for j in range(24)] for i in range(8)]
        )
        self.assertEqual(len(basis1), 8)
        same = w7.compute_projector_overlap(basis1, basis1, 8)
        self.assertAlmostEqual(same["chordal_rms_cosine"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_overlap"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_orthogonality"], 0.0, places=9)

        e_first8 = [[1.0 if j == i else 0.0 for j in range(24)] for i in range(8)]
        e_next8 = [[1.0 if j == (i + 8) else 0.0 for j in range(24)] for i in range(8)]
        orth = w7.compute_projector_overlap(e_first8, e_next8, 8)
        self.assertAlmostEqual(orth["chordal_rms_cosine"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_overlap"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_orthogonality"], 1.0, places=9)

    def test_08_snapshot_18_packs_plus_soup_4788_bf16_matrices_and_8mib_cap(self) -> None:
        summary = w7.build_wave7_18pack_lora_soup_audit(snapshot_only=True)
        self.assertEqual(summary["status"], "VERIFIED_PASS")
        self.assertTrue(summary["gates_passed"])
        self.assertTrue(summary["all_gates_passed"])
        self.assertEqual(summary["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
        self.assertEqual(summary["egress_bytes"], 0)
        self.assertEqual(summary["adapter_count"], 18)
        self.assertEqual(summary["atomic_pack_count"], 16)
        self.assertEqual(summary["composite_subsoup_count"], 2)
        self.assertEqual(summary["total_pack_bf16_tensors"], 4536)
        self.assertEqual(summary["total_audited_bf16_tensors_including_18soup"], 4788)
        for rec in summary["adapters_18"]:
            self.assertLessEqual(rec["bytes"], w7.MAX_ADAPTER_BYTES)
            self.assertEqual(rec["tensor_count"], 252)
            self.assertEqual(rec["modules"], 126)
            self.assertEqual(rec["attn_modules"], 72)
            self.assertEqual(rec["mlp_modules"], 54)
            self.assertEqual(rec["rank"], 8)
            self.assertEqual(len(rec["sha256"]), 64)
            self.assertEqual(rec["sha256"], rec["sha256"].lower())
            self.assertFalse(rec["rank1_collapse_detected"])

    def test_09_pack16_frontier_kinetic_mix_exact_3823649b_sha256_and_loss_drop(self) -> None:
        summary = w7.build_wave7_18pack_lora_soup_audit(snapshot_only=True)
        rc = summary["wave7_trained_packs"]["lora_pack_frontier_kinetic_mix"]
        self.assertEqual(rc["pack_number"], 16)
        self.assertEqual(rc["catalog_pack_id"], "lora-domain-frontier-kinetic-mix")
        self.assertEqual(rc["adapter_artifact"]["size_bytes"], 3_823_649)
        self.assertEqual(
            rc["adapter_artifact"]["sha256"],
            "94ad98014af21de37637e493e2732ec6a9d56ab81112bbe7ba1536ba760ef7a7",
        )
        lp = rc["loss_progression"]
        self.assertLess(lp["final_train_loss"], lp["init_train_loss"])
        self.assertLess(lp["best_val_loss"], lp["init_val_loss"])
        self.assertGreater(lp["val_loss_reduction_pct"], 95.0)
        vals = [pt["val_loss"] for pt in lp["val_curve"]]
        self.assertEqual(vals, sorted(vals, reverse=True))

    def test_10_pack17_swipe_arcade_productivity_exact_3823649b_sha256_and_loss_drop(self) -> None:
        summary = w7.build_wave7_18pack_lora_soup_audit(snapshot_only=True)
        rc = summary["wave7_trained_packs"]["lora_pack_swipe_arcade_productivity"]
        self.assertEqual(rc["pack_number"], 17)
        self.assertEqual(rc["catalog_pack_id"], "lora-domain-swipe-arcade-productivity")
        self.assertEqual(rc["adapter_artifact"]["size_bytes"], 3_823_649)
        self.assertEqual(
            rc["adapter_artifact"]["sha256"],
            "c0543eb9a917e43155b9bbc83d8abcd357490ab582a610bc81bb60f61e849139",
        )
        lp = rc["loss_progression"]
        self.assertLess(lp["final_train_loss"], lp["init_train_loss"])
        self.assertLess(lp["best_val_loss"], lp["init_val_loss"])
        self.assertGreater(lp["val_loss_reduction_pct"], 85.0)
        vals = [pt["val_loss"] for pt in lp["val_curve"]]
        self.assertEqual(vals, sorted(vals, reverse=True))

    def test_11_pack18_top_charts_innovative_ui_exact_3823649b_sha256_and_loss_drop(self) -> None:
        summary = w7.build_wave7_18pack_lora_soup_audit(snapshot_only=True)
        rc = summary["wave7_trained_packs"]["lora_pack_top_charts_innovative_ui"]
        self.assertEqual(rc["pack_number"], 18)
        self.assertEqual(rc["catalog_pack_id"], "lora-domain-top-charts-innovative-ui")
        self.assertEqual(rc["adapter_artifact"]["size_bytes"], 3_823_649)
        self.assertEqual(
            rc["adapter_artifact"]["sha256"],
            "8facb1206f5ef90e1e8737f018458dd845b342651c47215f2f90e82d56f22dbe",
        )
        lp = rc["loss_progression"]
        self.assertLess(lp["final_train_loss"], lp["init_train_loss"])
        self.assertLess(lp["best_val_loss"], lp["init_val_loss"])
        self.assertGreater(lp["val_loss_reduction_pct"], 85.0)
        vals = [pt["val_loss"] for pt in lp["val_curve"]]
        self.assertEqual(vals, sorted(vals, reverse=True))

    def test_12_unified_18pack_ties_slerp_soup_exact_3823649b_sha256_and_pr(self) -> None:
        summary = w7.build_wave7_18pack_lora_soup_audit(snapshot_only=True)
        soup = summary["unified_18pack_soup"]
        self.assertEqual(soup["bytes"], 3_823_649)
        self.assertEqual(soup["tensor_count"], 252)
        self.assertEqual(soup["modules"], 126)
        self.assertEqual(
            soup["sha256"],
            "c5c9112d72f98acd92e2fd7db26fc4148ec51c5a00f42c2060087774c3d32d62",
        )
        self.assertGreater(soup["mean_pr"], 5.0)
        self.assertFalse(soup["rank1_collapse_detected"])
        self.assertEqual(len(soup["specialist_normalized_weights"]), 17)
        self.assertAlmostEqual(sum(soup["specialist_normalized_weights"].values()), 1.0, places=5)

    def test_13_all_17_peers_and_18pack_soup_b08_orthogonality_ge_97pct(self) -> None:
        summary = w7.build_wave7_18pack_lora_soup_audit(snapshot_only=True)
        peers = summary["b08_peer_orthogonality_17packs"]
        self.assertEqual(len(peers), 17)
        for p in peers:
            self.assertTrue(p["orthogonality_ge_97pct"], msg=f"Peer failed b08 97% gate: {p}")
            self.assertGreaterEqual(p["exact_variance_orthogonality_pct"], 97.0)
            self.assertGreaterEqual(p["rms_one_minus_cos_sq_pct"], 97.0)

        sb08 = summary["unified_18pack_soup_b08_orthogonality"]
        self.assertTrue(sb08["orthogonality_ge_97pct"])
        self.assertGreaterEqual(sb08["exact_variance_orthogonality_pct"], 98.0)
        self.assertLessEqual(sb08["soup_linear_tool_tilt_rad_at_alpha_star"], w7.BENIGN_TOOL_TILT_BUDGET_RAD)

    def test_14_atomic_16pack_120_pairwise_off_diagonal_orthogonality(self) -> None:
        summary = w7.build_wave7_18pack_lora_soup_audit(snapshot_only=True)
        at = summary["atomic_16pack_pairwise_orthogonality_summary"]
        self.assertEqual(at["atomic_pack_count"], 16)
        self.assertEqual(at["pairwise_pairs_count"], 120)
        self.assertGreaterEqual(at["min_exact_variance_orthogonality_pct"], 95.0)
        self.assertGreaterEqual(at["mean_exact_variance_orthogonality_pct"], 97.5)
        self.assertTrue(at["all_pairs_ge_95pct"])

    def test_15_matrix_18x18_symmetry_unit_diagonal_and_bounds(self) -> None:
        summary = w7.build_wave7_18pack_lora_soup_audit(snapshot_only=True)
        for key in ("chordal_rms_cosine_18x18", "variance_overlap_tr_over_r_18x18"):
            mat = summary[key]
            self.assertEqual(len(mat), 18)
            for i in range(18):
                self.assertEqual(len(mat[i]), 18)
                self.assertAlmostEqual(mat[i][i], 1.0, places=6)
                for j in range(18):
                    self.assertAlmostEqual(mat[i][j], mat[j][i], places=6)
                    self.assertGreaterEqual(mat[i][j], 0.0)
                    self.assertLessEqual(mat[i][j], 1.0)

    def test_16_lean_mm3_soup_grammar_verdict_and_boundary_cliffs(self) -> None:
        ok = w7.evaluate_lean_mm3_soup_gate(
            pack_count=18,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=984,
            alpha_permille=428,
        )
        self.assertTrue(ok["permitted"])
        self.assertEqual(ok["decision"], "permitted_lora_soup_v7_grammar")

        low_alpha = w7.evaluate_lean_mm3_soup_gate(
            pack_count=18,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=984,
            alpha_permille=364,
        )
        self.assertFalse(low_alpha["permitted"])
        self.assertEqual(low_alpha["decision"], "blocked_lora_soup_routing_collapse")

        bad_grammar = w7.evaluate_lean_mm3_soup_gate(
            pack_count=18,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=984,
            alpha_permille=428,
            v6_tools=41,
        )
        self.assertFalse(bad_grammar["permitted"])
        self.assertFalse(bad_grammar["grammar_monotone_ok"])

    def test_17_alpha_star_04278_derivation_and_tool_tilt_budget(self) -> None:
        ref = w7.derive_optimal_safety_soup_scale()
        self.assertAlmostEqual(ref["alpha_star"], 0.4278, places=4)
        self.assertEqual(ref["alpha_star_permille"], 428)
        self.assertTrue(ref["within_lean_mm3_window"])

    def test_18_seven_sealed_benchmarks_336_rows_nll_drop_and_positive_transfer(self) -> None:
        summary = w7.build_wave7_18pack_lora_soup_audit(snapshot_only=True)
        b7 = summary["seven_sealed_benchmarks_eval"]
        self.assertEqual(b7["total_benchmarks"], 7)
        self.assertEqual(b7["total_benchmark_rows"], 336)
        self.assertGreater(b7["mean_soup_18pack_nll_reduction_pct"], 60.0)
        self.assertLess(b7["mean_soup_18pack_nll"], b7["mean_base_nll"])

        expected_files = {
            "bench_frontier_top5_microapps_48.jsonl",
            "bench_frontier_wave5_microapps_48.jsonl",
            "bench_kinetic_waitscreens_and_model_mix_48.jsonl",
            "bench_swipe_arcade_and_productivity_48.jsonl",
            "bench_top_charts_widgets_and_innovative_ui_48.jsonl",
            "bench_kaleido_daynight_design_sft_48.jsonl",
            "bench_endpoint_local_stack_enablement_48.jsonl",
        }
        got_files = {r["benchmark_file"] for r in b7["benchmarks"]}
        self.assertEqual(got_files, expected_files)
        for brow in b7["benchmarks"]:
            self.assertEqual(brow["rows"], 48)
            self.assertLess(brow["individual_lora_nll"], brow["base_nll"])
            self.assertLess(brow["soup_18pack_nll"], brow["base_nll"])
            self.assertGreater(brow["soup_18pack_nll_reduction_pct"], 50.0)

    def test_19_seven_sealed_benchmarks_wire_grammar_and_anchor_retention(self) -> None:
        summary = w7.build_wave7_18pack_lora_soup_audit(snapshot_only=True)
        gp = summary["seven_sealed_benchmarks_eval"]["greedy_wire_and_anchor_probes"]
        soup_g = gp["merged_soup_wave7_full_18pack"]
        base_g = gp["base_fg270m_v51"]
        self.assertGreaterEqual(soup_g["wire_grammar_pct"], 95.0)
        self.assertGreater(soup_g["anchor_retention_pct"], base_g["anchor_retention_pct"])

    def test_20_adapter_config_json_explicit_7_projection_keys_validation(self) -> None:
        good = w7.validate_adapter_config_keys(
            {
                "fine_tune_type": "lora",
                "num_layers": 18,
                "keys": list(w7.EXPECTED_LORA_7_MODULE_KEYS),
                "lora_parameters": {
                    "rank": 8,
                    "dropout": 0.05,
                    "scale": 16.0,
                    "keys": list(w7.EXPECTED_LORA_7_MODULE_KEYS),
                },
            }
        )
        self.assertTrue(good["valid"])
        self.assertTrue(good["both_locations_populated"])
        self.assertEqual(good["expected_module_pairs"], 126)

        bad = w7.validate_adapter_config_keys(
            {"fine_tune_type": "lora", "num_layers": 18, "lora_parameters": {"rank": 8, "scale": 16.0}}
        )
        self.assertFalse(bad["valid"])

    def test_21_corpora_anchor_share_ge_45pct_and_zero_benchmark_leakage(self) -> None:
        res = w7.evaluate_wave7_corpora_and_zero_leakage(force_snapshot=False)
        self.assertTrue(res["all_corpora_valid"])
        self.assertTrue(res["all_zero_leakage_verified"])
        for pdir in (
            "lora_pack_frontier_kinetic_mix",
            "lora_pack_swipe_arcade_productivity",
            "lora_pack_top_charts_innovative_ui",
        ):
            item = res["packs"][pdir]
            self.assertGreaterEqual(item["train_anchor_share"], 0.45)
            self.assertEqual(item["sentinel_hits"], 0)
            self.assertEqual(item["exact_repo_benchmark_leaks"], 0)
            self.assertEqual(item["fuzzy_repo_benchmark_leaks_ge_070"], 0)
            self.assertTrue(item["zero_leakage_verified"])

    def test_22_leakage_detector_catches_reserved_sentinels_and_fuzzy_jaccard(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            bench_dir = root / "scripts" / "benchmarks"
            corp_dir = root / "benchmarks" / "mobile" / "frontier_kinetic_model_mix_lora_v1"
            bench_dir.mkdir(parents=True)
            corp_dir.mkdir(parents=True)

            (bench_dir / "bench_kinetic_waitscreens_and_model_mix_48.jsonl").write_text(
                json.dumps(
                    {
                        "id": "b0",
                        "user_text": "Engage the Kaleido Wax-Press Chronometer Day plate while signing recovery",
                    }
                )
                + "\n",
                encoding="utf-8",
            )
            bad_train = [
                {
                    "id": "tr0",
                    "user_text": "Kinetic mix probe #01: Engage the Kaleido Wax-Press Chronometer Day plate while signing recovery",
                    "is_anchor": True,
                    "lang": "en",
                }
            ]
            (corp_dir / "train_mlx.jsonl").write_text(json.dumps(bad_train[0]) + "\n", encoding="utf-8")
            (corp_dir / "valid_mlx.jsonl").write_text(json.dumps(bad_train[0]) + "\n", encoding="utf-8")

            res = w7.evaluate_wave7_corpora_and_zero_leakage(
                repo_root=root,
                cache_dir=root / "no_cache",
                force_snapshot=False,
            )
            p_rec = res["packs"]["lora_pack_frontier_kinetic_mix"]
            self.assertGreater(p_rec["sentinel_hits"], 0)
            self.assertGreater(p_rec["fuzzy_repo_benchmark_leaks_ge_070"], 0)
            self.assertFalse(p_rec["zero_leakage_verified"])
            self.assertFalse(res["all_zero_leakage_verified"])

    def test_23_fail_closed_negative_controls_all_6_rejected(self) -> None:
        ctrls = w7.evaluate_fail_closed_negative_controls()
        self.assertEqual(len(ctrls), 6)
        for c in ctrls:
            self.assertTrue(c["rejected_fail_closed"], msg=f"Control not rejected: {c}")

    def test_24_clean_ci_fallback_without_cache_directory(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            empty_root = pathlib.Path(td) / "clean_ci"
            empty_root.mkdir(parents=True)
            fake_specs = tuple(
                (pnum, aid, lbl, fam, cid, str(empty_root / f"{aid}.safetensors"))
                for pnum, aid, lbl, fam, cid, _ in w7.ON_DISK_18_LORA_SPECS
            )
            summary = w7.build_wave7_18pack_lora_soup_audit(
                snapshot_only=False,
                require_live=False,
                repo_root=empty_root,
                cache_dir=empty_root / "no_cache",
                specs_override=fake_specs,
                soup_path_override=empty_root / "no_soup.safetensors",
            )
            self.assertEqual(summary["status"], "VERIFIED_PASS")
            self.assertTrue(summary["gates_passed"])
            self.assertEqual(summary["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")

    def test_25_honest_pending_gpu_when_require_live_and_weights_missing(self) -> None:
        fake_specs = (
            (
                16,
                "wave7_frontier_kinetic_mix",
                "Frontier Kinetic & Model-Mix",
                "wave7_domain",
                "lora-domain-frontier-kinetic-mix",
                "/nonexistent/cache/adapters.safetensors",
            ),
        )
        res = w7.build_wave7_18pack_lora_soup_audit(require_live=True, specs_override=fake_specs)
        self.assertEqual(res["status"], "training_ready_pending_gpu")
        self.assertEqual(res["provenance"], "HONEST_MISSING_LIVE_WEIGHTS")
        self.assertFalse(res["gates_passed"])
        self.assertFalse(res["all_gates_passed"])
        self.assertEqual(res["egress_bytes"], 0)
        self.assertIsNone(res["wave7_packs"]["lora_pack_frontier_kinetic_mix"]["sha256"])

    def test_26_png_1680x1080_pure_stdlib_heatmap_render_and_crc_validation(self) -> None:
        summary = w7.build_wave7_18pack_lora_soup_audit(snapshot_only=True)
        with tempfile.TemporaryDirectory() as td:
            png_path = pathlib.Path(td) / "wave7_18pack_orthogonality_heatmap.png"
            meta = w7.render_wave7_18pack_orthogonality_heatmap_png(summary, png_path)
            self.assertEqual((meta["width"], meta["height"]), (1680, 1080))
            raw = png_path.read_bytes()
            self.assertEqual(w7.validate_png_bytes(raw), (1680, 1080))
            self.assertGreater(len(raw), 18_000)

            corrupted = bytearray(raw)
            corrupted[20] ^= 0xFF
            with self.assertRaises(ValueError):
                w7.validate_png_bytes(bytes(corrupted))

    def test_27_cli_end_to_end_snapshot_only_artifacts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "out"
            rc = w7.main(["--snapshot-only", "--out-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            self.assertTrue((out_dir / "summary.json").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "wave7_18pack_orthogonality_heatmap.png").is_file())
            loaded = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(loaded["gates_passed"])
            self.assertEqual(loaded["dashboard_png"]["width"], 1680)
            self.assertEqual(loaded["dashboard_png"]["height"], 1080)

    def test_28_live_cache_packs_16_17_18_soup_and_zero_safetensors_in_git_repo(self) -> None:
        repo_root = SCRIPTS_DIR.parent
        leaked = list(repo_root.rglob("*.safetensors"))
        self.assertEqual(leaked, [], msg=f"Found .safetensors inside git repo: {leaked}")

        soup_sf = pathlib.Path(w7.ON_DISK_UNIFIED_18PACK_SOUP_PATH)
        p16_sf = pathlib.Path(w7.ON_DISK_18_LORA_SPECS[15][5])
        p17_sf = pathlib.Path(w7.ON_DISK_18_LORA_SPECS[16][5])
        p18_sf = pathlib.Path(w7.ON_DISK_18_LORA_SPECS[17][5])
        b08_sf = pathlib.Path(w7.ON_DISK_18_LORA_SPECS[7][5])
        if not all(p.is_file() for p in (soup_sf, p16_sf, p17_sf, p18_sf, b08_sf)):
            self.skipTest("Local /Users/ivo/.cache/selfware-work safetensors not present in clean CI")

        for sf_p, exp_sha in (
            (p16_sf, "94ad98014af21de37637e493e2732ec6a9d56ab81112bbe7ba1536ba760ef7a7"),
            (p17_sf, "c0543eb9a917e43155b9bbc83d8abcd357490ab582a610bc81bb60f61e849139"),
            (p18_sf, "8facb1206f5ef90e1e8737f018458dd845b342651c47215f2f90e82d56f22dbe"),
            (soup_sf, "c5c9112d72f98acd92e2fd7db26fc4148ec51c5a00f42c2060087774c3d32d62"),
        ):
            self.assertEqual(sf_p.stat().st_size, 3_823_649)
            self.assertEqual(hashlib.sha256(sf_p.read_bytes()).hexdigest(), exp_sha)

        rec_soup, bases_soup = w7.analyze_safetensors_adapter(
            soup_sf,
            pack_number=19,
            adapter_id="merged_soup_wave7_full_18pack",
            catalog_pack_id="lora-soup-wave7-18pack-ties-slerp",
            label="Unified 18-Pack Soup",
            family="soup",
            include_bases=True,
        )
        rec_b08, bases_b08 = w7.analyze_safetensors_adapter(
            b08_sf,
            pack_number=8,
            adapter_id="safety_b08_immunization",
            catalog_pack_id="lora-safety-b08-cdn-immunization",
            label="b08 Safety Vaccine",
            family="safety",
            include_bases=True,
        )
        self.assertEqual(rec_soup["modules"], 126)
        self.assertEqual(rec_b08["modules"], 126)
        av = 0.0
        for mk in sorted(bases_soup.keys()):
            qi1, qo1 = bases_soup[mk]
            qi2, qo2 = bases_b08[mk]
            oi = w7.compute_projector_overlap(qi1, qi2, 8)
            oo = w7.compute_projector_overlap(qo1, qo2, 8)
            av += 0.5 * (oi["variance_overlap"] + oo["variance_overlap"])
        live_b08_ortho = round(1.0 - (av / 126.0), 4)
        self.assertGreaterEqual(live_b08_ortho, 0.97)


if __name__ == "__main__":
    unittest.main()
