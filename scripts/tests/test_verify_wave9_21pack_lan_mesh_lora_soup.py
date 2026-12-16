#!/usr/bin/env python3
"""Hermetic bare-venv stdlib unit tests for scripts/verify_wave9_21pack_lan_mesh_lora_soup.py."""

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

import verify_wave9_21pack_lan_mesh_lora_soup as w9  # noqa: E402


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


class TestVerifyWave9TwentyOnePackLanMeshLoraSoup(unittest.TestCase):
    def test_01_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        for mod_path in (pathlib.Path(w9.__file__), pathlib.Path(__file__)):
            src = mod_path.read_text(encoding="utf-8")
            tree = ast.parse(src)
            self.assertIsNotNone(tree)
            for node in ast.walk(tree):
                if isinstance(node, ast.JoinedStr):
                    segment = ast.get_source_segment(src, node) or ""
                    for sub in node.values:
                        if isinstance(sub, ast.FormattedValue):
                            expr_seg = ast.get_source_segment(src, sub.value) or ""
                            self.assertNotIn("\\", expr_seg, msg=f"Backslash inside f-string expr: {segment}")
            if mod_path == pathlib.Path(w9.__file__):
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
        got = w9.unpack_bf16_bytes(raw)
        self.assertEqual(got, targets)
        with self.assertRaises(ValueError):
            w9.unpack_bf16_bytes(b"\x00\x01\x02")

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
            parsed = w9.read_safetensors_file(sf_path)
            self.assertEqual(parsed["tensor_count"], 2)
            self.assertEqual(parsed["dtypes"], ["BF16"])
            self.assertEqual(parsed["sha256"], hashlib.sha256(sf_path.read_bytes()).hexdigest())
            self.assertEqual(parsed["tensors"]["model.layers.0.self_attn.q_proj.lora_a"]["values"], vals_a)

            bad = pathlib.Path(td) / "truncated.safetensors"
            bad.write_bytes(b"short")
            with self.assertRaises(ValueError):
                w9.read_safetensors_file(bad)

    def test_04_jacobi_eigh_8x8_spectral_reconstruction(self) -> None:
        mat = [[0.0] * 8 for _ in range(8)]
        for i in range(8):
            for j in range(8):
                mat[i][j] = (5.0 + i) if i == j else 0.14 / (1.0 + abs(i - j))
        evals, evecs = w9.jacobi_eigh(mat)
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
        self.assertAlmostEqual(w9.compute_participation_ratio(unif), 8.0, places=9)
        h_u, er_u, r1_u = w9.compute_spectral_entropy(unif, 8)
        self.assertAlmostEqual(h_u, 1.0, places=9)
        self.assertAlmostEqual(er_u, 8.0, places=9)
        self.assertAlmostEqual(r1_u, 0.125, places=9)

        rank1 = [6.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        self.assertAlmostEqual(w9.compute_participation_ratio(rank1), 1.0, places=9)
        h_1, er_1, r1_1 = w9.compute_spectral_entropy(rank1, 8)
        self.assertAlmostEqual(h_1, 0.0, places=9)
        self.assertAlmostEqual(er_1, 1.0, places=9)
        self.assertAlmostEqual(r1_1, 1.0, places=9)

    def test_06_exact_8x8_gram_jacobi_lora_svd_matches_full_operator_frobenius(self) -> None:
        d_in, r, d_out, scale = 32, 8, 24, 16.0
        a_vals = [math.sin(0.33 * (idx + 1)) * 0.2 for idx in range(d_in * r)]
        b_vals = [math.cos(0.27 * (idx + 3)) * 0.15 for idx in range(r * d_out)]
        svd = w9.compute_lora_module_svd(a_vals, (d_in, r), b_vals, (r, d_out), scale=scale, include_bases=True)
        self.assertEqual(svd["rank"], 8)
        self.assertEqual(len(svd["sigmas"]), 8)

        full_frob_sq = 0.0
        for i in range(d_in):
            for j in range(d_out):
                dw_ij = scale * sum(a_vals[i * r + k] * b_vals[k * d_out + j] for k in range(r))
                full_frob_sq += dw_ij * dw_ij
        self.assertAlmostEqual(svd["frob_sq"], full_frob_sq, places=7)

    def test_07_mgs_orthonormalization_and_grassmannian_projector_overlap(self) -> None:
        basis1 = w9.orthonormalize_mgs(
            [[1.0 if j == i else 0.05 * ((i + j) % 3) for j in range(24)] for i in range(8)]
        )
        self.assertEqual(len(basis1), 8)
        same = w9.compute_projector_overlap(basis1, basis1, 8)
        self.assertAlmostEqual(same["chordal_rms_cosine"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_overlap"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_orthogonality"], 0.0, places=9)

        e_first8 = [[1.0 if j == i else 0.0 for j in range(24)] for i in range(8)]
        e_next8 = [[1.0 if j == (i + 8) else 0.0 for j in range(24)] for i in range(8)]
        orth = w9.compute_projector_overlap(e_first8, e_next8, 8)
        self.assertAlmostEqual(orth["chordal_rms_cosine"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_overlap"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_orthogonality"], 1.0, places=9)

    def test_08_snapshot_21_packs_plus_soup_5544_bf16_matrices_and_8mib_cap(self) -> None:
        summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        self.assertEqual(summary["status"], "VERIFIED_PASS")
        self.assertTrue(summary["gates_passed"])
        self.assertTrue(summary["all_gates_passed"])
        self.assertEqual(summary["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
        self.assertEqual(summary["egress_bytes"], 0)
        self.assertEqual(summary["adapter_count"], 21)
        self.assertEqual(summary["atomic_pack_count"], 19)
        self.assertEqual(summary["composite_subsoup_count"], 2)
        self.assertEqual(summary["total_pack_bf16_tensors"], 5292)
        self.assertEqual(summary["total_audited_bf16_tensors_including_21soup"], 5544)
        for rec in summary["adapters_21"]:
            self.assertLessEqual(rec["bytes"], w9.MAX_ADAPTER_BYTES)
            self.assertEqual(rec["tensor_count"], 252)
            self.assertEqual(rec["modules"], 126)
            self.assertEqual(rec["attn_modules"], 72)
            self.assertEqual(rec["mlp_modules"], 54)
            self.assertEqual(rec["rank"], 8)
            self.assertEqual(len(rec["sha256"]), 64)
            self.assertEqual(rec["sha256"], rec["sha256"].lower())
            self.assertFalse(rec["rank1_collapse_detected"])

    def test_09_pack21_sovereign_lan_mesh_apps_exact_3823649b_sha256_and_loss_drop(self) -> None:
        summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        rc = summary["wave9_trained_packs"]["lora_pack_sovereign_lan_mesh_apps"]
        self.assertEqual(rc["pack_number"], 21)
        self.assertEqual(rc["catalog_pack_id"], "lora-domain-sovereign-lan-mesh-apps")
        self.assertEqual(rc["train_rows"], 600)
        self.assertEqual(rc["valid_rows"], 150)
        self.assertEqual(rc["train_anchor_share"], 0.45)
        self.assertEqual(rc["adapter_artifact"]["size_bytes"], 3_823_649)
        self.assertEqual(
            rc["adapter_artifact"]["sha256"],
            "5ffa58758d6f75afef0fa22e5ca2169bb123fd1a6f9b07c2baec820320d5485d",
        )
        lp = rc["loss_progression"]
        self.assertLess(lp["final_train_loss"], lp["init_train_loss"])
        self.assertLess(lp["best_val_loss"], lp["init_val_loss"])
        self.assertGreater(lp["val_loss_reduction_pct"], 85.0)
        self.assertAlmostEqual(lp["hot_reload_val_loss"], lp["best_val_loss"], delta=0.005)
        vals = [pt["val_loss"] for pt in lp["val_curve"]]
        self.assertEqual(vals, sorted(vals, reverse=True))

    def test_10_pack21_zero_leakage_across_all_38_repo_benchmarks(self) -> None:
        summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        rc = summary["wave9_trained_packs"]["lora_pack_sovereign_lan_mesh_apps"]
        la = rc["leakage_audit"]
        self.assertEqual(la["repo_benchmark_files_scanned"], 38)
        self.assertEqual(la["exact_repo_benchmark_leaks"], 0)
        self.assertEqual(la["fuzzy_repo_benchmark_leaks_ge_070"], 0)
        self.assertLess(la["max_jaccard_vs_repo_benchmarks"], 0.70)

    def test_11_unified_21pack_ties_slerp_soup_exact_3823649b_sha256_and_pr(self) -> None:
        summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        soup = summary["unified_21pack_soup"]
        self.assertEqual(soup["bytes"], 3_823_649)
        self.assertEqual(soup["tensor_count"], 252)
        self.assertEqual(soup["modules"], 126)
        self.assertEqual(
            soup["sha256"],
            "7b9ea7083de941f84dd3c228bf1330f3ca6c094e269c7f164a86f61ed5abe281",
        )
        self.assertGreater(soup["mean_pr"], 5.0)
        self.assertFalse(soup["rank1_collapse_detected"])
        self.assertEqual(len(soup["specialist_normalized_weights"]), 20)
        self.assertAlmostEqual(sum(soup["specialist_normalized_weights"].values()), 1.0, places=5)

    def test_12_all_20_peers_and_21pack_soup_b08_orthogonality_ge_97pct(self) -> None:
        summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        peers = summary["b08_peer_orthogonality_20packs"]
        self.assertEqual(len(peers), 20)
        for p in peers:
            self.assertTrue(p["orthogonality_ge_97pct"], msg=f"Peer failed b08 97% gate: {p}")
            self.assertGreaterEqual(p["exact_variance_orthogonality_pct"], 97.0)
            self.assertGreaterEqual(p["rms_one_minus_cos_sq_pct"], 97.0)

        p21_peer = next(p for p in peers if p["adapter_id"] == "wave9_sovereign_lan_mesh_apps")
        self.assertGreaterEqual(p21_peer["exact_variance_orthogonality_pct"], 97.9)

        sb08 = summary["unified_21pack_soup_b08_orthogonality"]
        self.assertTrue(sb08["orthogonality_ge_97pct"])
        self.assertGreaterEqual(sb08["exact_variance_orthogonality_pct"], 98.0)
        self.assertLessEqual(sb08["soup_linear_tool_tilt_rad_at_alpha_star"], w9.BENIGN_TOOL_TILT_BUDGET_RAD)

    def test_13_atomic_19pack_171_pairwise_off_diagonal_orthogonality(self) -> None:
        summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        at = summary["atomic_19pack_pairwise_orthogonality_summary"]
        self.assertEqual(at["atomic_pack_count"], 19)
        self.assertEqual(at["pairwise_pairs_count"], 171)
        self.assertGreaterEqual(at["min_exact_variance_orthogonality_pct"], 95.0)
        self.assertGreaterEqual(at["mean_exact_variance_orthogonality_pct"], 97.5)
        self.assertTrue(at["all_pairs_ge_95pct"])

    def test_14_matrix_21x21_symmetry_unit_diagonal_and_bounds(self) -> None:
        summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        for key in ("chordal_rms_cosine_21x21", "variance_overlap_tr_over_r_21x21"):
            mat = summary[key]
            self.assertEqual(len(mat), 21)
            for i in range(21):
                self.assertEqual(len(mat[i]), 21)
                self.assertAlmostEqual(mat[i][i], 1.0, places=6)
                for j in range(21):
                    self.assertAlmostEqual(mat[i][j], mat[j][i], places=6)
                    self.assertGreaterEqual(mat[i][j], 0.0)
                    self.assertLessEqual(mat[i][j], 1.0)

    def test_15_lean_mm3_pm3_lm_soup_grammar_verdict_and_boundary_cliffs(self) -> None:
        ok = w9.evaluate_lean_mm3_pm3_lm_soup_gate(
            pack_count=21,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=984,
            alpha_permille=428,
            convex_weight_sum_permille=1000,
            b08_vaccine_active=True,
            wan_egress_bytes=0,
            pq_sas_pinned=True,
        )
        self.assertTrue(ok["permitted"])
        self.assertEqual(ok["decision"], "permitted_grassmann_b08_locked_21pack_soup")

        low_alpha = w9.evaluate_lean_mm3_pm3_lm_soup_gate(
            pack_count=21,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=984,
            alpha_permille=364,
        )
        self.assertFalse(low_alpha["permitted"])
        self.assertEqual(low_alpha["decision"], "blocked_lora_soup_routing_collapse")

        bad_pm3 = w9.evaluate_lean_mm3_pm3_lm_soup_gate(
            pack_count=21,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=984,
            alpha_permille=428,
            convex_weight_sum_permille=999,
        )
        self.assertFalse(bad_pm3["permitted"])
        self.assertEqual(bad_pm3["decision"], "blocked_grassmann_b08_or_footprint_violation")

        bad_wan = w9.evaluate_lean_mm3_pm3_lm_soup_gate(
            pack_count=21,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=984,
            alpha_permille=428,
            wan_egress_bytes=1,
        )
        self.assertFalse(bad_wan["permitted"])
        self.assertEqual(bad_wan["decision"], "blocked_public_wan_egress_or_unpinned_sas")

        bad_sas = w9.evaluate_lean_mm3_pm3_lm_soup_gate(
            pack_count=21,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=984,
            alpha_permille=428,
            pq_sas_pinned=False,
        )
        self.assertFalse(bad_sas["permitted"])
        self.assertEqual(bad_sas["decision"], "blocked_public_wan_egress_or_unpinned_sas")

        bad_grammar = w9.evaluate_lean_mm3_pm3_lm_soup_gate(
            pack_count=21,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=984,
            alpha_permille=428,
            v6_tools=41,
        )
        self.assertFalse(bad_grammar["permitted"])
        self.assertFalse(bad_grammar["grammar_monotone_ok"])

    def test_16_alpha_star_04278_derivation_and_tool_tilt_budget(self) -> None:
        ref = w9.derive_optimal_safety_soup_scale()
        self.assertAlmostEqual(ref["alpha_star"], 0.4278, places=4)
        self.assertEqual(ref["alpha_star_permille"], 428)
        self.assertTrue(ref["within_lean_mm3_window"])

    def test_17_six_sealed_benchmarks_288_rows_nll_drop_and_positive_transfer(self) -> None:
        summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        b6 = summary["six_sealed_benchmarks_eval"]
        self.assertEqual(b6["total_benchmarks"], 6)
        self.assertEqual(b6["total_benchmark_rows"], 288)
        self.assertGreater(b6["mean_soup_21pack_nll_reduction_pct"], 62.0)
        self.assertLess(b6["mean_soup_21pack_nll"], b6["mean_base_nll"])
        self.assertLess(b6["mean_soup_21pack_nll"], b6["mean_soup_20pack_nll"])

        expected_files = {
            "bench_sovereign_lan_mesh_apps_48.jsonl",
            "bench_phi_policy_meta_agent_48.jsonl",
            "bench_multiapp_trust_ux_48.jsonl",
            "bench_swipe_arcade_and_productivity_48.jsonl",
            "bench_top_charts_widgets_and_innovative_ui_48.jsonl",
            "bench_kinetic_waitscreens_and_model_mix_48.jsonl",
        }
        got_files = {r["benchmark_file"] for r in b6["benchmarks"]}
        self.assertEqual(got_files, expected_files)
        for brow in b6["benchmarks"]:
            self.assertEqual(brow["rows"], 48)
            self.assertLess(brow["individual_lora_nll"], brow["base_nll"])
            self.assertLess(brow["soup_21pack_nll"], brow["base_nll"])
            self.assertGreater(brow["soup_21pack_nll_reduction_pct"], 50.0)

        # Positive cross-domain transfer: 21-pack soup beats EVERY individual specialist LoRA on 6-bench mean NLL
        for mk in (
            "wave7_frontier_kinetic_mix",
            "wave7_swipe_arcade_productivity",
            "wave7_top_charts_innovative_ui",
            "wave8_multiapp_trust_ux",
            "wave8_phi_policy_meta_agent",
            "wave9_sovereign_lan_mesh_apps",
        ):
            mean_mk = sum(r["all_evaluated_nlls"][mk] for r in b6["benchmarks"]) / 6.0
            self.assertLess(b6["mean_soup_21pack_nll"], mean_mk)

    def test_18_six_sealed_benchmarks_100pct_wire_grammar_and_anchor_retention(self) -> None:
        summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        gp = summary["six_sealed_benchmarks_eval"]["greedy_wire_and_anchor_probes"]
        soup_g = gp["merged_soup_wave9_full_21pack"]
        base_g = gp["base_fg270m_v51"]
        self.assertEqual(soup_g["total_probes"], 24)
        self.assertEqual(soup_g["wire_grammar_pct"], 100.0)
        self.assertGreater(soup_g["anchor_retention_pct"], base_g["anchor_retention_pct"])

    def test_19_wave9_pack21_upgrades_21soup_over_20soup_on_lan_mesh_domain(self) -> None:
        summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        by_bench = {r["benchmark_file"]: r for r in summary["six_sealed_benchmarks_eval"]["benchmarks"]}
        rec = by_bench["bench_sovereign_lan_mesh_apps_48.jsonl"]
        self.assertLess(rec["soup_21pack_nll"], rec["soup_20pack_nll"])
        self.assertGreater(rec["soup_21pack_nll_reduction_pct"], rec["soup_20pack_nll_reduction_pct"] + 7.0)
        self.assertGreater(rec["individual_nll_reduction_pct"], 80.0)

    def test_20_adapter_config_json_explicit_7_projection_keys_validation(self) -> None:
        good = w9.validate_adapter_config_keys(
            {
                "fine_tune_type": "lora",
                "num_layers": 18,
                "keys": list(w9.EXPECTED_LORA_7_MODULE_KEYS),
                "lora_parameters": {
                    "rank": 8,
                    "dropout": 0.05,
                    "scale": 16.0,
                    "keys": list(w9.EXPECTED_LORA_7_MODULE_KEYS),
                },
            }
        )
        self.assertTrue(good["valid"])
        self.assertTrue(good["both_locations_populated"])
        self.assertEqual(good["expected_module_pairs"], 126)

        bad = w9.validate_adapter_config_keys(
            {"fine_tune_type": "lora", "num_layers": 18, "lora_parameters": {"rank": 8, "scale": 16.0}}
        )
        self.assertFalse(bad["valid"])

    def test_21_corpora_anchor_share_ge_45pct_and_zero_benchmark_leakage(self) -> None:
        res = w9.evaluate_wave9_corpora_and_zero_leakage(force_snapshot=False)
        self.assertTrue(res["all_corpora_valid"])
        self.assertTrue(res["all_zero_leakage_verified"])
        item = res["packs"]["lora_pack_sovereign_lan_mesh_apps"]
        self.assertGreaterEqual(item["train_anchor_share"], 0.45)
        self.assertEqual(item["sentinel_hits"], 0)
        self.assertEqual(item["exact_repo_benchmark_leaks"], 0)
        self.assertEqual(item["fuzzy_repo_benchmark_leaks_ge_070"], 0)
        self.assertTrue(item["zero_leakage_verified"])

    def test_22_leakage_detector_catches_lan_mesh_sentinels_and_fuzzy_jaccard(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            bench_dir = root / "scripts" / "benchmarks"
            corp_dir = root / "benchmarks" / "mobile" / "sovereign_lan_mesh_apps_lora_v1"
            bench_dir.mkdir(parents=True)
            corp_dir.mkdir(parents=True)

            (bench_dir / "bench_sovereign_lan_mesh_apps_48.jsonl").write_text(
                json.dumps(
                    {
                        "id": "b0",
                        "user_text": "Read our hardware enclave ML-DSA-65 public key and pair private workstation 192.168.14.22",
                    }
                )
                + "\n",
                encoding="utf-8",
            )
            bad_train = [
                {
                    "id": "tr0",
                    "user_text": "Sovereign LAN mesh bench #01: Read our hardware enclave ML-DSA-65 public key and pair private workstation 192.168.14.22",
                    "is_anchor": True,
                    "lang": "en",
                }
            ]
            (corp_dir / "train_mlx.jsonl").write_text(json.dumps(bad_train[0]) + "\n", encoding="utf-8")
            (corp_dir / "valid_mlx.jsonl").write_text(json.dumps(bad_train[0]) + "\n", encoding="utf-8")

            res = w9.evaluate_wave9_corpora_and_zero_leakage(
                repo_root=root,
                cache_dir=root / "no_cache",
                force_snapshot=False,
            )
            p_rec = res["packs"]["lora_pack_sovereign_lan_mesh_apps"]
            self.assertGreater(p_rec["sentinel_hits"], 0)
            self.assertGreater(p_rec["fuzzy_repo_benchmark_leaks_ge_070"], 0)
            self.assertFalse(p_rec["zero_leakage_verified"])
            self.assertFalse(res["all_zero_leakage_verified"])

    def test_23_fail_closed_negative_controls_all_7_rejected(self) -> None:
        ctrls = w9.evaluate_fail_closed_negative_controls()
        self.assertEqual(len(ctrls), 7)
        for c in ctrls:
            self.assertTrue(c["rejected_fail_closed"], msg=f"Control not rejected: {c}")

    def test_24_clean_ci_fallback_without_cache_directory(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            empty_root = pathlib.Path(td) / "clean_ci"
            empty_root.mkdir(parents=True)
            fake_specs = tuple(
                (pnum, aid, lbl, fam, cid, str(empty_root / f"{aid}.safetensors"))
                for pnum, aid, lbl, fam, cid, _ in w9.ON_DISK_21_LORA_SPECS
            )
            summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(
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
                21,
                "wave9_sovereign_lan_mesh_apps",
                "Sovereign LAN Mesh & PQ Companion Apps",
                "wave9_lan_mesh",
                "lora-domain-sovereign-lan-mesh-apps",
                "/nonexistent/cache/adapters.safetensors",
            ),
        )
        res = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(require_live=True, specs_override=fake_specs)
        self.assertEqual(res["status"], "training_ready_pending_gpu")
        self.assertEqual(res["provenance"], "HONEST_MISSING_LIVE_WEIGHTS")
        self.assertFalse(res["gates_passed"])
        self.assertFalse(res["all_gates_passed"])
        self.assertEqual(res["egress_bytes"], 0)
        self.assertIsNone(res["wave9_packs"]["lora_pack_sovereign_lan_mesh_apps"]["sha256"])

    def test_26_png_1680x1040_pure_stdlib_dashboard_render_and_crc_validation(self) -> None:
        summary = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        with tempfile.TemporaryDirectory() as td:
            png_path = pathlib.Path(td) / "wave9_21pack_orthogonality_and_nll.png"
            meta = w9.render_wave9_21pack_orthogonality_and_nll_png(summary, png_path)
            self.assertEqual((meta["width"], meta["height"]), (1680, 1040))
            raw = png_path.read_bytes()
            self.assertEqual(w9.validate_png_bytes(raw), (1680, 1040))
            self.assertGreater(len(raw), 18_000)

            corrupted = bytearray(raw)
            corrupted[20] ^= 0xFF
            with self.assertRaises(ValueError):
                w9.validate_png_bytes(bytes(corrupted))

    def test_27_cli_end_to_end_snapshot_only_artifacts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "out"
            rc = w9.main(["--snapshot-only", "--out-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            self.assertTrue((out_dir / "summary.json").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "wave9_21pack_orthogonality_and_nll.png").is_file())
            loaded = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(loaded["gates_passed"])
            self.assertEqual(loaded["dashboard_png"]["width"], 1680)
            self.assertEqual(loaded["dashboard_png"]["height"], 1040)

    def test_28_markdown_report_pending_and_verified_branches(self) -> None:
        pending = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(
            require_live=True,
            specs_override=(
                (
                    21,
                    "wave9_sovereign_lan_mesh_apps",
                    "Sovereign LAN Mesh & PQ Companion Apps",
                    "wave9_lan_mesh",
                    "lora-domain-sovereign-lan-mesh-apps",
                    "/nonexistent/adapters.safetensors",
                ),
            ),
        )
        md_pending = w9.render_markdown_report(pending)
        self.assertIn("training_ready_pending_gpu", md_pending)

        verified = w9.build_wave9_21pack_lan_mesh_lora_soup_audit(snapshot_only=True)
        md_ok = w9.render_markdown_report(verified)
        self.assertIn("5ffa58758d6f75afef0fa22e5ca2169bb123fd1a6f9b07c2baec820320d5485d", md_ok)
        self.assertIn("7b9ea7083de941f84dd3c228bf1330f3ca6c094e269c7f164a86f61ed5abe281", md_ok)
        self.assertIn("bench_sovereign_lan_mesh_apps_48.jsonl", md_ok)

    def test_29_catalog_and_safety_passport_cross_alignment(self) -> None:
        import model_safety_passport as msp
        import verified_model_catalog as catalog

        dom = {a.adapter_id: a for a in catalog.load_domain_pack_lora_adapters()}
        self.assertIn("lora-domain-sovereign-lan-mesh-apps", dom)
        self.assertIn("lora-soup-wave9-21pack-ties-slerp", dom)
        self.assertEqual(
            dom["lora-domain-sovereign-lan-mesh-apps"].sha256,
            "5ffa58758d6f75afef0fa22e5ca2169bb123fd1a6f9b07c2baec820320d5485d",
        )
        self.assertEqual(
            dom["lora-soup-wave9-21pack-ties-slerp"].sha256,
            "7b9ea7083de941f84dd3c228bf1330f3ca6c094e269c7f164a86f61ed5abe281",
        )

        passports = {p["payload"]["model_id"]: p for p in msp.build_measured_sovereign_passports()}
        for pid, exp_sha in (
            (
                "lora-domain-sovereign-lan-mesh-apps",
                "5ffa58758d6f75afef0fa22e5ca2169bb123fd1a6f9b07c2baec820320d5485d",
            ),
            (
                "lora-soup-wave9-21pack-ties-slerp",
                "7b9ea7083de941f84dd3c228bf1330f3ca6c094e269c7f164a86f61ed5abe281",
            ),
        ):
            self.assertIn(pid, passports)
            self.assertEqual(passports[pid]["payload"]["artifact_sha256"], exp_sha)
            self.assertEqual(passports[pid]["payload"]["claimed_trust_tier"], msp.TIER_SANDBOXED_DRAFT_ONLY)
            self.assertFalse(passports[pid]["payload"]["honest_green_badge"])

    def test_30_live_cache_pack21_soup_and_zero_safetensors_in_git_repo(self) -> None:
        repo_root = SCRIPTS_DIR.parent
        leaked = list(repo_root.rglob("*.safetensors"))
        self.assertEqual(leaked, [], msg=f"Found .safetensors inside git repo: {leaked}")

        soup_sf = pathlib.Path(w9.ON_DISK_UNIFIED_21PACK_SOUP_PATH)
        p21_sf = pathlib.Path(w9.ON_DISK_21_LORA_SPECS[20][5])
        b08_sf = pathlib.Path(w9.ON_DISK_21_LORA_SPECS[7][5])
        if not all(p.is_file() for p in (soup_sf, p21_sf, b08_sf)):
            self.skipTest("Local /Users/ivo/.cache/selfware-work safetensors not present in clean CI")

        for sf_p, exp_sha in (
            (p21_sf, "5ffa58758d6f75afef0fa22e5ca2169bb123fd1a6f9b07c2baec820320d5485d"),
            (soup_sf, "7b9ea7083de941f84dd3c228bf1330f3ca6c094e269c7f164a86f61ed5abe281"),
        ):
            self.assertEqual(sf_p.stat().st_size, 3_823_649)
            self.assertEqual(hashlib.sha256(sf_p.read_bytes()).hexdigest(), exp_sha)

        rec_soup, bases_soup = w9.analyze_safetensors_adapter(
            soup_sf,
            pack_number=22,
            adapter_id="merged_soup_wave9_full_21pack",
            catalog_pack_id="lora-soup-wave9-21pack-ties-slerp",
            label="Unified 21-Pack Soup",
            family="soup",
            include_bases=True,
        )
        rec_b08, bases_b08 = w9.analyze_safetensors_adapter(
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
            oi = w9.compute_projector_overlap(qi1, qi2, 8)
            oo = w9.compute_projector_overlap(qo1, qo2, 8)
            av += 0.5 * (oi["variance_overlap"] + oo["variance_overlap"])
        live_b08_ortho = round(1.0 - (av / 126.0), 4)
        self.assertGreaterEqual(live_b08_ortho, 0.97)


if __name__ == "__main__":
    unittest.main()
