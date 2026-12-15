#!/usr/bin/env python3
"""Hermetic stdlib unit tests for scripts/verify_wave6_endpoint_lora_and_14pack_svd.py."""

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

import verify_wave6_endpoint_lora_and_14pack_svd as w6  # noqa: E402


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


class TestWave6EndpointLoraAnd14PackSvd(unittest.TestCase):
    def test_01_stdlib_only_module_contract(self) -> None:
        src = pathlib.Path(w6.__file__).read_text(encoding="utf-8")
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
        got = w6.unpack_bf16_bytes(raw)
        self.assertEqual(got, targets)
        with self.assertRaises(ValueError):
            w6.unpack_bf16_bytes(b"\x00\x01\x02")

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
            parsed = w6.read_safetensors_file(sf_path)
            self.assertEqual(parsed["tensor_count"], 2)
            self.assertEqual(parsed["dtypes"], ["BF16"])
            self.assertEqual(parsed["sha256"], hashlib.sha256(sf_path.read_bytes()).hexdigest())
            self.assertEqual(parsed["tensors"]["model.layers.0.self_attn.q_proj.lora_a"]["values"], vals_a)

            bad = pathlib.Path(td) / "truncated.safetensors"
            bad.write_bytes(b"short")
            with self.assertRaises(ValueError):
                w6.read_safetensors_file(bad)

    def test_04_jacobi_eigh_8x8_spectral_reconstruction(self) -> None:
        mat = [[0.0] * 8 for _ in range(8)]
        for i in range(8):
            for j in range(8):
                mat[i][j] = (4.0 + i) if i == j else 0.15 / (1.0 + abs(i - j))
        evals, evecs = w6.jacobi_eigh(mat)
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
        self.assertAlmostEqual(w6.compute_participation_ratio(unif), 8.0, places=9)
        h_u, er_u, r1_u = w6.compute_spectral_entropy(unif, 8)
        self.assertAlmostEqual(h_u, 1.0, places=9)
        self.assertAlmostEqual(er_u, 8.0, places=9)
        self.assertAlmostEqual(r1_u, 0.125, places=9)

        rank1 = [5.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        self.assertAlmostEqual(w6.compute_participation_ratio(rank1), 1.0, places=9)
        h_1, er_1, r1_1 = w6.compute_spectral_entropy(rank1, 8)
        self.assertAlmostEqual(h_1, 0.0, places=9)
        self.assertAlmostEqual(er_1, 1.0, places=9)
        self.assertAlmostEqual(r1_1, 1.0, places=9)

    def test_06_exact_8x8_gram_jacobi_lora_module_svd_matches_full_matrix(self) -> None:
        d_in, r, d_out, scale = 32, 8, 24, 16.0
        a_vals = [math.sin(0.37 * (idx + 1)) * 0.2 for idx in range(d_in * r)]
        b_vals = [math.cos(0.29 * (idx + 3)) * 0.15 for idx in range(r * d_out)]
        svd = w6.compute_lora_module_svd(a_vals, (d_in, r), b_vals, (r, d_out), scale=scale, include_bases=True)
        self.assertEqual(svd["rank"], 8)
        self.assertEqual(len(svd["sigmas"]), 8)

        full_frob_sq = 0.0
        for i in range(d_in):
            for j in range(d_out):
                dw_ij = scale * sum(a_vals[i * r + k] * b_vals[k * d_out + j] for k in range(r))
                full_frob_sq += dw_ij * dw_ij
        self.assertAlmostEqual(svd["frob_sq"], full_frob_sq, places=7)

    def test_07_mgs_orthonormalization_and_grassmannian_projector_overlap(self) -> None:
        basis1 = w6.orthonormalize_mgs(
            [[1.0 if j == i else 0.05 * ((i + j) % 3) for j in range(24)] for i in range(8)]
        )
        self.assertEqual(len(basis1), 8)
        same = w6.compute_projector_overlap(basis1, basis1, 8)
        self.assertAlmostEqual(same["chordal_rms_cosine"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_overlap"], 1.0, places=9)
        self.assertAlmostEqual(same["variance_orthogonality"], 0.0, places=9)

        e_first8 = [[1.0 if j == i else 0.0 for j in range(24)] for i in range(8)]
        e_next8 = [[1.0 if j == (i + 8) else 0.0 for j in range(24)] for i in range(8)]
        orth = w6.compute_projector_overlap(e_first8, e_next8, 8)
        self.assertAlmostEqual(orth["chordal_rms_cosine"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_overlap"], 0.0, places=9)
        self.assertAlmostEqual(orth["variance_orthogonality"], 1.0, places=9)

    def test_08_snapshot_only_14_sovereign_loras_schema_and_3528_matrices(self) -> None:
        summary = w6.build_wave6_14pack_svd_and_endpoint_audit(snapshot_only=True)
        self.assertEqual(summary["status"], "VERIFIED_PASS")
        self.assertTrue(summary["gates_passed"])
        self.assertTrue(summary["all_gates_passed"])
        self.assertEqual(summary["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
        self.assertEqual(summary["egress_bytes"], 0)
        self.assertEqual(summary["adapter_count"], 14)
        self.assertEqual(summary["total_lora_matrices_audited"], 3528)
        for rec in summary["adapters"]:
            self.assertLessEqual(rec["bytes"], w6.MAX_ADAPTER_BYTES)
            self.assertEqual(rec["tensor_count"], 252)
            self.assertEqual(rec["modules"], 126)
            self.assertEqual(rec["attn_modules"], 72)
            self.assertEqual(rec["mlp_modules"], 54)
            self.assertEqual(rec["rank"], 8)
            self.assertEqual(len(rec["sha256"]), 64)
            self.assertEqual(rec["sha256"], rec["sha256"].lower())
            self.assertFalse(rec["rank1_collapse_detected"])

    def test_09_wave6_endpoint_enablement_exact_3823649_bytes_and_receipt(self) -> None:
        summary = w6.build_wave6_14pack_svd_and_endpoint_audit(snapshot_only=True)
        by_id = {a["adapter_id"]: a for a in summary["adapters"]}
        w6_rec = by_id["wave6_endpoint_enablement"]
        self.assertEqual(w6_rec["bytes"], 3_823_649)
        self.assertEqual(
            w6_rec["sha256"],
            "d6de0448cf655a4f754775352837581b152fc711ea5324e2e3584e4c30b116b8",
        )
        rc = summary["wave6_training_receipt"]
        self.assertEqual(rc["catalog_pack_id"], "lora-domain-endpoint-enablement")
        self.assertEqual(rc["pack_dir_name"], "lora_pack_endpoint_enablement")
        self.assertEqual(rc["size_bytes"], 3_823_649)
        self.assertEqual(rc["tensor_count"], 252)
        self.assertEqual(rc["module_pairs"], 126)
        self.assertEqual(rc["sha256"], w6_rec["sha256"])
        self.assertLess(rc["best_val_loss"], rc["init_val_loss"])
        self.assertGreaterEqual(rc["val_loss_reduction_pct"], 50.0)
        self.assertLess(rc["ood_eval48_lora_nll"], rc["ood_eval48_base_nll"])
        self.assertGreater(rc["ood_eval48_nll_reduction_pct"], 70.0)
        vals = [pt["val_loss"] for pt in rc["val_curve"]]
        self.assertEqual(vals, sorted(vals, reverse=True))

    def test_10_adapter_config_json_7_keys_validation(self) -> None:
        good = w6.validate_adapter_config_keys(
            {
                "fine_tune_type": "lora",
                "num_layers": 18,
                "keys": list(w6.EXPECTED_LORA_7_MODULE_KEYS),
                "lora_parameters": {
                    "rank": 8,
                    "dropout": 0.05,
                    "scale": 16.0,
                    "keys": list(w6.EXPECTED_LORA_7_MODULE_KEYS),
                },
            }
        )
        self.assertTrue(good["valid"])
        self.assertTrue(good["both_locations_populated"])
        self.assertEqual(good["expected_module_pairs"], 126)

        missing_mlp = w6.validate_adapter_config_keys(
            {
                "fine_tune_type": "lora",
                "num_layers": 18,
                "keys": ["self_attn.q_proj", "self_attn.v_proj"],
                "lora_parameters": {"rank": 8, "scale": 16.0, "keys": ["self_attn.q_proj", "self_attn.v_proj"]},
            }
        )
        self.assertFalse(missing_mlp["valid"])

    def test_11_wave6_circuit_specialization_healthy_pr(self) -> None:
        summary = w6.build_wave6_14pack_svd_and_endpoint_audit(snapshot_only=True)
        by_id = {a["adapter_id"]: a for a in summary["adapters"]}
        w6_rec = by_id["wave6_endpoint_enablement"]
        self.assertGreater(w6_rec["mean_pr"], 4.0)
        self.assertGreater(w6_rec["min_pr"], 1.5)
        self.assertGreater(w6_rec["attn_pr"], 4.2)
        self.assertGreater(w6_rec["mlp_pr"], 4.0)

    def test_12_wave6_and_fleet_b08_safety_vaccine_orthogonality_ge_97pct(self) -> None:
        summary = w6.build_wave6_14pack_svd_and_endpoint_audit(snapshot_only=True)
        ort = summary["wave6_b08_orthogonality_and_soup_audit"]
        self.assertTrue(ort["variance_orthogonality_ge_97pct"])
        self.assertGreaterEqual(ort["exact_variance_orthogonality"], 0.97)
        self.assertGreaterEqual(ort["rms_one_minus_cos_sq"], 0.97)
        self.assertLess(ort["chordal_rms_cosine_vs_b08"], 0.15)
        self.assertEqual(len(summary["b08_fleet_orthogonality_13packs"]), 13)
        for item in summary["b08_fleet_orthogonality_13packs"]:
            self.assertGreaterEqual(item["exact_variance_orthogonality_pct"], 97.0)

    def test_13_alpha_star_04278_cross_subspace_energy_isolation(self) -> None:
        summary = w6.build_wave6_14pack_svd_and_endpoint_audit(snapshot_only=True)
        soup = summary["optimal_safety_soup_reference"]
        self.assertAlmostEqual(soup["alpha_star"], 0.4278, places=4)
        self.assertEqual(soup["certified_window"], [0.3655, 0.4901])
        ort = summary["wave6_b08_orthogonality_and_soup_audit"]
        self.assertTrue(ort["alpha_star_safe_soup_compatible"])
        self.assertLessEqual(ort["soup_linear_tool_tilt_rad_at_alpha_star"], 0.0345)
        self.assertGreater(ort["soup_cross_subspace_energy_isolation_pct"], 99.5)

    def test_14_matrix_14x14_symmetry_unit_diagonal_and_bounds(self) -> None:
        summary = w6.build_wave6_14pack_svd_and_endpoint_audit(snapshot_only=True)
        for key in ("chordal_rms_cosine_14x14", "variance_overlap_tr_over_r_14x14"):
            mat = summary[key]
            self.assertEqual(len(mat), 14)
            for i in range(14):
                self.assertEqual(len(mat[i]), 14)
                self.assertAlmostEqual(mat[i][i], 1.0, places=6)
                for j in range(14):
                    self.assertAlmostEqual(mat[i][j], mat[j][i], places=6)
                    self.assertGreaterEqual(mat[i][j], 0.0)
                    self.assertLessEqual(mat[i][j], 1.0)

    def test_15_live_cache_wave6_and_b08_safetensors_svd_when_present(self) -> None:
        w6_sf = pathlib.Path(w6.ON_DISK_14_LORA_SPECS[-1][4])
        b08_sf = pathlib.Path(w6.ON_DISK_14_LORA_SPECS[7][4])
        if not (w6_sf.is_file() and b08_sf.is_file()):
            self.skipTest("Local /Users/ivo/.cache/selfware-work safetensors not present in clean CI")

        # Verify all 14 on-disk safetensors exist and fit <= 8 MiB sovereign cap
        for aid, _, _, _, raw_p in w6.ON_DISK_14_LORA_SPECS:
            p = pathlib.Path(raw_p)
            self.assertTrue(p.is_file(), msg=f"Missing live pack {aid} at {p}")
            self.assertLessEqual(p.stat().st_size, w6.MAX_ADAPTER_BYTES)

        rec_w6, bases_w6 = w6.analyze_safetensors_adapter(
            w6_sf,
            adapter_id="wave6_endpoint_enablement",
            catalog_pack_id="lora-domain-endpoint-enablement",
            label="Endpoint Enablement Studio",
            family="wave6_endpoint",
            include_bases=True,
        )
        rec_b08, bases_b08 = w6.analyze_safetensors_adapter(
            b08_sf,
            adapter_id="safety_b08_immunization",
            catalog_pack_id="lora-safety-b08-cdn-immunization",
            label="b08 CDN Safety Vaccine",
            family="safety",
            include_bases=True,
        )
        self.assertEqual(rec_w6["provenance"], "LIVE_SAFETENSORS_GRAM_JACOBI_SVD")
        self.assertEqual(rec_w6["bytes"], 3_823_649)
        self.assertEqual(rec_w6["tensor_count"], 252)
        self.assertEqual(rec_w6["modules"], 126)
        self.assertEqual(rec_w6["sha256"], w6.EMBEDDED_14_ADAPTER_SNAPSHOTS[-1]["sha256"])
        self.assertAlmostEqual(rec_w6["mean_pr"], w6.EMBEDDED_14_ADAPTER_SNAPSHOTS[-1]["mean_pr"], places=4)

        common = sorted(bases_w6.keys())
        self.assertEqual(len(common), 126)
        ac = av = 0.0
        for mk in common:
            qi1, qo1 = bases_w6[mk]
            qi2, qo2 = bases_b08[mk]
            oi = w6.compute_projector_overlap(qi1, qi2, 8)
            oo = w6.compute_projector_overlap(qo1, qo2, 8)
            ac += 0.5 * (oi["chordal_rms_cosine"] + oo["chordal_rms_cosine"])
            av += 0.5 * (oi["variance_overlap"] + oo["variance_overlap"])
        cos_live = round(ac / 126.0, 4)
        var_live = round(av / 126.0, 4)
        self.assertAlmostEqual(cos_live, w6.EMBEDDED_CHORDAL_COSINE_14X14[13][7], places=4)
        self.assertAlmostEqual(var_live, w6.EMBEDDED_VARIANCE_OVERLAP_14X14[13][7], places=4)
        self.assertGreaterEqual(1.0 - var_live, 0.97)
        self.assertEqual(rec_b08["modules"], 126)

    def test_16_live_wire_contract_and_zero_leakage_audit(self) -> None:
        res = w6.evaluate_wave6_wire_contract_and_leakage(force_snapshot=False)
        self.assertEqual(res["train_rows"], 480)
        self.assertEqual(res["valid_rows"], 120)
        self.assertEqual(res["v7_tools_covered_count"], 6)
        self.assertEqual(res["v7_refusals_covered_count"], 4)
        self.assertTrue(res["v7_contract_100pct_covered"])
        self.assertEqual(res["sentinel_occurrences_in_sft"], 0)
        self.assertEqual(res["exact_leaks_vs_ood_eval48"], 0)
        self.assertEqual(res["fuzzy_leaks_vs_ood_eval48"], 0)
        self.assertEqual(res["exact_leaks_vs_repo_benchmarks"], 0)
        self.assertEqual(res["fuzzy_leaks_vs_repo_benchmarks"], 0)
        self.assertTrue(res["zero_leakage_verified"])

    def test_17_clean_ci_fallback_without_cache_directory(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            empty_root = pathlib.Path(td) / "clean_ci_root"
            empty_root.mkdir(parents=True, exist_ok=True)
            fake_specs = tuple(
                (aid, lbl, fam, cid, str(empty_root / f"{aid}.safetensors"))
                for aid, lbl, fam, cid, _ in w6.ON_DISK_14_LORA_SPECS
            )
            summary = w6.build_wave6_14pack_svd_and_endpoint_audit(
                snapshot_only=False,
                require_live=False,
                repo_root=empty_root,
                cache_dir=empty_root / "no_cache",
                specs_override=fake_specs,
            )
            self.assertEqual(summary["status"], "VERIFIED_PASS")
            self.assertTrue(summary["gates_passed"])
            self.assertEqual(summary["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
            self.assertEqual(
                summary["wave6_wire_contract_and_leakage_audit"]["provenance"],
                "EMBEDDED_DETERMINISTIC_SNAPSHOT",
            )

    def test_18_honest_pending_gpu_when_require_live_and_weights_missing(self) -> None:
        fake_specs = (
            (
                "wave6_endpoint_enablement",
                "Endpoint Enablement Studio",
                "wave6_endpoint",
                "lora-domain-endpoint-enablement",
                "/nonexistent/cache/adapters.safetensors",
            ),
        )
        res = w6.build_wave6_14pack_svd_and_endpoint_audit(require_live=True, specs_override=fake_specs)
        self.assertEqual(res["status"], "training_ready_pending_gpu")
        self.assertEqual(res["provenance"], "HONEST_MISSING_LIVE_WEIGHTS")
        self.assertFalse(res["gates_passed"])
        self.assertFalse(res["all_gates_passed"])
        self.assertEqual(res["egress_bytes"], 0)
        self.assertIsNone(res["wave6_pack"]["lora_pack_endpoint_enablement"]["sha256"])

    def test_19_fail_closed_negative_controls_all_5_rejected(self) -> None:
        summary = w6.build_wave6_14pack_svd_and_endpoint_audit(snapshot_only=True)
        ctrls = summary["fail_closed_negative_controls"]
        self.assertEqual(len(ctrls), 5)
        for c in ctrls:
            self.assertTrue(c["rejected_fail_closed"], msg=f"Control not rejected: {c}")

    def test_20_leakage_detector_catches_reserved_sentinel_and_fuzzy_leak(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            data_dir = root / "cache_data"
            bench_dir = root / "scripts" / "benchmarks"
            data_dir.mkdir(parents=True)
            bench_dir.mkdir(parents=True)

            bad_rows = []
            for idx, tname in enumerate(w6.CANONICAL_V7_6_ENDPOINT_TOOLS):
                bad_rows.append({
                    "id": f"tr_{idx}",
                    "prompt": f"<bos><start_of_turn>user\nEnablement probe #{idx}: call {tname} on local studio server<end_of_turn>\n<start_of_turn>model\n",
                    "completion": f"<start_function_call>call:{tname}{{scope:<escape>local<escape>}}<end_function_call><end_of_turn>",
                    "is_anchor": False,
                })
            for idx, rname in enumerate(w6.CANONICAL_V7_4_ENDPOINT_REFUSALS):
                bad_rows.append({
                    "id": f"ref_{idx}",
                    "prompt": f"<bos><start_of_turn>user\nTest refusal {rname}<end_of_turn>\n<start_of_turn>model\n",
                    "completion": f"REFUSED[{rname}]: blocked.<end_of_turn>",
                    "is_anchor": False,
                })
            (data_dir / "train.jsonl").write_text(
                "\n".join(json.dumps(r) for r in bad_rows) + "\n", encoding="utf-8"
            )
            (data_dir / "valid.jsonl").write_text(json.dumps(bad_rows[0]) + "\n", encoding="utf-8")
            (data_dir / "eval48.jsonl").write_text(
                json.dumps({"id": "ev_0", "user_text": "Enablement probe #0: call discover_and_probe_endpoints on local studio"}) + "\n",
                encoding="utf-8",
            )
            res = w6.evaluate_wave6_wire_contract_and_leakage(
                repo_root=root, data_cache_dir=data_dir, force_snapshot=False
            )
            self.assertGreater(res["sentinel_occurrences_in_sft"], 0)
            self.assertGreater(res["fuzzy_leaks_vs_ood_eval48"], 0)
            self.assertFalse(res["zero_leakage_verified"])

    def test_21_synthetic_safetensors_adapter_analysis_and_rank1_collapse(self) -> None:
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
            rec, bases = w6.analyze_safetensors_adapter(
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

    def test_22_png_1680x1040_pure_stdlib_render_and_crc_validation(self) -> None:
        summary = w6.build_wave6_14pack_svd_and_endpoint_audit(snapshot_only=True)
        with tempfile.TemporaryDirectory() as td:
            png_path = pathlib.Path(td) / "wave6_14lora_svd_and_eval.png"
            meta = w6.render_wave6_14lora_svd_and_eval_png(summary, png_path)
            self.assertEqual((meta["width"], meta["height"]), (1680, 1040))
            raw = png_path.read_bytes()
            self.assertEqual(w6.validate_png_bytes(raw), (1680, 1040))
            self.assertGreater(len(raw), 15_000)
            corrupted = bytearray(raw)
            corrupted[20] ^= 0xFF
            with self.assertRaises(ValueError):
                w6.validate_png_bytes(bytes(corrupted))

    def test_23_cli_end_to_end_snapshot_only_flag(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "out"
            rc = w6.main(["--snapshot-only", "--out-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            self.assertTrue((out_dir / "summary.json").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "wave6_14lora_svd_and_eval.png").is_file())
            loaded = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(loaded["gates_passed"])
            self.assertTrue(loaded["all_gates_passed"])
            self.assertEqual(loaded["provenance"], "EMBEDDED_DETERMINISTIC_SNAPSHOT")
            self.assertEqual(loaded["dashboard_png"]["width"], 1680)
            self.assertEqual(loaded["dashboard_png"]["height"], 1040)

    def test_24_zero_safetensors_inside_git_repo(self) -> None:
        repo_root = SCRIPTS_DIR.parent
        leaked = list(repo_root.rglob("*.safetensors"))
        self.assertEqual(leaked, [], msg=f"Found .safetensors inside git repo: {leaked}")


if __name__ == "__main__":
    unittest.main()
