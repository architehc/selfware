#!/usr/bin/env python3
"""Tests for `scripts/verify_wave11_23pack_control_plane_lora_soup.py` (stdlib-only, bare-venv safe).

Covers:
1. Python 3.9+ 100% stdlib-only & zero f-string backslashes AST verification.
2. Exact 23-pack inventory, Pack #23 SHA-256 (`3025c780...`), 1000-permille convex weights
   across the 20 atomic non-b08 specialists, 40 sealed benchmark suites (promoted Benchmark #40),
   and 7 target 48-row OOD evaluation benchmarks (336 rows).
3. Lean 4 `MM3 + PM3 + LM1..LM7 + MS1..MS8` 23-pack safe-soup gate & 7/7 fail-closed negative controls.
4. Synthetic 23-pack BF16 `.safetensors` pure-stdlib TIES-SLERP + `b08`-protected Rank-8 SVD merge,
   explicit 7-key `adapter_config.json`, and 23x23 Grassmannian orthogonality matrix (210 atomic pairs >= 95%,
   22 b08 peers >= 97%).
5. `--require-live` fail-closed behavior when weights are missing, plus full live 23-pack audit when present.
6. `--snapshot-only` hermetic CLI dry-run (`3,823,649 B`, `0/0` leaks across 40 benchmarks, `1680x1040` PNG).
7. Strict fail-closed enforcement of `soup_linear_tool_tilt_rad_at_alpha_star <= 0.0345` rad.
"""

from __future__ import annotations

import ast
import json
from pathlib import Path
import random
import sys
import tempfile
import unittest
from unittest import mock
from typing import Dict, List, Tuple

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_control_plane_approval_recipes_dataset as cpar  # noqa: E402
import verify_wave9_21pack_lan_mesh_lora_soup as w9  # noqa: E402
import verify_wave11_23pack_control_plane_lora_soup as w11  # noqa: E402


def _make_synthetic_23pack_dir(root: Path) -> Dict[str, Path]:
    """Build synthetic 18x7=126-module Rank-8 BF16 safetensors across all 23 packs."""
    base_shapes = {
        "self_attn.q_proj": (200, 224),
        "self_attn.k_proj": (200, 208),
        "self_attn.v_proj": (200, 216),
        "self_attn.o_proj": (224, 200),
        "mlp.gate_proj": (200, 256),
        "mlp.up_proj": (200, 240),
        "mlp.down_proj": (256, 200),
    }
    paths_by_id: Dict[str, Path] = {}
    for pack_no, aid, _, _, _, _ in w11.ON_DISK_23_LORA_SPECS:
        rng = random.Random(5100 + pack_no * 37)
        tensors: Dict[str, Tuple[Tuple[int, ...], List[float]]] = {}
        for layer in range(w11.NUM_LAYERS):
            for key, (d_in, d_out) in base_shapes.items():
                mod = f"model.layers.{layer}.{key}"
                a_vals = [rng.gauss(0.0, 0.0004) for _ in range(d_in * w11.RANK)]
                b_vals = [rng.gauss(0.0, 0.0004) for _ in range(w11.RANK * d_out)]
                band_in = ((pack_no - 1) * w11.RANK) % max(1, d_in - w11.RANK + 1)
                band_out = ((pack_no - 1) * w11.RANK) % max(1, d_out - w11.RANK + 1)
                for r_i in range(w11.RANK):
                    a_vals[((band_in + r_i) % d_in) * w11.RANK + r_i] += 0.25
                    b_vals[r_i * d_out + ((band_out + r_i) % d_out)] += 0.25
                tensors[mod + ".lora_a"] = ((d_in, w11.RANK), a_vals)
                tensors[mod + ".lora_b"] = ((w11.RANK, d_out), b_vals)
        st_path = root / f"pack_{pack_no:02d}_{aid}" / "adapters.safetensors"
        w11.write_rank8_bf16_safetensors(st_path, tensors)
        (st_path.parent / "adapter_config.json").write_text(
            json.dumps(w11.build_canonical_adapter_config()),
            encoding="utf-8",
        )
        paths_by_id[aid] = st_path
    return paths_by_id


class TestVerifyWave11ControlPlaneLoraSoup(unittest.TestCase):
    def test_01_stdlib_only_no_third_party_imports_and_py39_zero_fstring_backslashes(self) -> None:
        banned = {
            "mlx",
            "mlx_lm",
            "numpy",
            "torch",
            "transformers",
            "PIL",
            "matplotlib",
            "pandas",
            "requests",
            "safetensors",
            "yaml",
        }
        for src_path in (
            SCRIPTS_DIR / "verify_wave11_23pack_control_plane_lora_soup.py",
            Path(__file__).resolve(),
        ):
            source = src_path.read_text(encoding="utf-8")
            tree = ast.parse(source, filename=str(src_path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        self.assertNotIn(alias.name.split(".")[0], banned)
                elif isinstance(node, ast.ImportFrom) and node.module:
                    self.assertNotIn(node.module.split(".")[0], banned)
                elif isinstance(node, ast.FormattedValue):
                    seg = ast.get_source_segment(source, node.value)
                    if seg is not None:
                        self.assertNotIn(
                            "\\",
                            seg,
                            f"Forbidden Python 3.9 f-string backslash in {src_path.name}:{getattr(node, 'lineno', '?')}",
                        )

    def test_02_23pack_inventory_1000_permille_convex_weights_and_40_benchmarks(self) -> None:
        self.assertEqual(len(w11.ON_DISK_23_LORA_SPECS), 23)
        last = w11.ON_DISK_23_LORA_SPECS[-1]
        self.assertEqual(last[0], 23)
        self.assertEqual(last[1], "wave11_control_plane_p0p1")
        self.assertEqual(last[4], "lora-domain-control-plane-p0p1")
        self.assertEqual(
            w11.WAVE11_EXPECTED_PACK23_SHA256,
            "3025c780b5c80cf2d1cc5b8f17a3459bf21dad360e55cfd92ecab7cce502e086",
        )
        self.assertEqual(w11.EXPECTED_ADAPTER_BYTES, 3_823_649)

        self.assertEqual(len(w11.WAVE11_ATOMIC_SPECIALIST_PERMILLE_20), 20)
        self.assertEqual(sum(w11.WAVE11_ATOMIC_SPECIALIST_PERMILLE_20.values()), 1000)
        self.assertAlmostEqual(sum(w11.WAVE11_ATOMIC_SPECIALIST_WEIGHTS_20.values()), 1.0, places=6)
        self.assertNotIn("safety_b08_immunization", w11.WAVE11_ATOMIC_SPECIALIST_PERMILLE_20)
        for comp_id in w11.COMPOSITE_SUB_SOUPS:
            self.assertNotIn(comp_id, w11.WAVE11_ATOMIC_SPECIALIST_PERMILLE_20)

        bench_files = sorted((REPO_ROOT / "scripts" / "benchmarks").glob("*.jsonl"))
        self.assertEqual(len(bench_files), 40)
        self.assertTrue(w11.PROMOTED_BENCH40_PATH.is_file())
        self.assertEqual(w11.PROMOTED_BENCH40_PATH.read_bytes(), cpar.DEFAULT_BENCH_PATH.read_bytes())

        self.assertEqual(len(w11.SEVEN_SEALED_BENCHMARK_SPECS), 7)
        for bfile, _, _, _ in w11.SEVEN_SEALED_BENCHMARK_SPECS:
            bp = REPO_ROOT / "scripts" / "benchmarks" / bfile
            self.assertTrue(bp.is_file(), f"Missing target benchmark {bfile}")
            rows = [ln for ln in bp.read_text(encoding="utf-8").splitlines() if ln.strip()]
            self.assertEqual(len(rows), 48)

    def test_03_lean_wave11_23pack_soup_gate_and_negative_controls(self) -> None:
        ok_gate = w11.evaluate_lean_wave11_23pack_soup_gate(
            pack_count=23,
            atomic_specialist_count=20,
            lora_rank=8,
            soup_bytes=3_823_649,
            b08_orth_permille=993,
            alpha_permille=430,
            convex_weight_sum_permille=1000,
            b08_vaccine_active=True,
            wan_egress_bytes=0,
            pq_sas_pinned=True,
            p0p1_invariants_enforced=True,
        )
        self.assertTrue(ok_gate["permitted"])
        self.assertEqual(ok_gate["decision"], "permitted_grassmann_b08_locked_23pack_soup")

        nc = w11.evaluate_fail_closed_negative_controls()
        self.assertTrue(nc["all_negative_controls_passed"])
        self.assertEqual(nc["controls_count"], 7)

    def test_04_synthetic_23pack_ties_slerp_rank8_svd_merge_and_23x23_matrix(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            paths_by_id = _make_synthetic_23pack_dir(root)
            soup_dir = root / "merged_soup_wave11_full_23pack"
            receipt = w11.ties_slerp_rank8_svd_merge_23pack(
                adapter_paths_by_id=paths_by_id,
                out_soup_dir=soup_dir,
            )
            self.assertEqual(receipt["pack_count"], 23)
            self.assertEqual(receipt["atomic_specialist_count"], 20)
            self.assertEqual(receipt["convex_weight_sum_permille"], 1000)
            self.assertEqual(receipt["tensor_count"], 252)
            self.assertGreaterEqual(receipt["alpha_star"], 0.365)
            self.assertLessEqual(receipt["alpha_star"], 0.490)
            self.assertFalse(receipt["rank1_collapse_detected"])
            self.assertTrue(receipt["b08_orthogonality"]["orthogonality_ge_97pct"])

            cfg_res = w11.validate_adapter_config_keys(soup_dir / "adapter_config.json")
            self.assertTrue(cfg_res["valid"])
            self.assertEqual(len(cfg_res["top_level_keys"]), 7)
            self.assertEqual(len(cfg_res["lora_parameters_keys"]), 7)

            # Out-of-bounds alpha override fails closed
            with self.assertRaises(ValueError):
                w11.ties_slerp_rank8_svd_merge_23pack(
                    adapter_paths_by_id=paths_by_id,
                    out_soup_dir=soup_dir,
                    alpha_override=0.55,
                )

            # Non-1000 permille weights fail closed
            bad_pm = dict(w11.WAVE11_ATOMIC_SPECIALIST_PERMILLE_20)
            bad_pm["wave11_control_plane_p0p1"] = 120
            with self.assertRaises(ValueError):
                w11.ties_slerp_rank8_svd_merge_23pack(
                    adapter_paths_by_id=paths_by_id,
                    out_soup_dir=soup_dir,
                    permille_weights_20=bad_pm,
                )

            mat23 = w11.analyze_23pack_orthogonality_matrix(paths_by_id)
            self.assertEqual(mat23["matrix_size"], 23)
            self.assertEqual(mat23["atomic_pairs_count"], 210)
            self.assertEqual(mat23["b08_peer_count"], 22)
            self.assertTrue(mat23["atomic_pairwise_above_95pct"])
            self.assertTrue(mat23["b08_all_above_97pct"])

    def test_05_require_live_fails_closed_when_missing_and_passes_when_present(self) -> None:
        missing_soup = Path("/tmp/nonexistent_wave11_soup_for_test/adapters.safetensors")
        res_missing = w11.build_wave11_23pack_control_plane_lora_soup_audit(
            require_live=True,
            soup23_safetensors_override=missing_soup,
        )
        self.assertFalse(res_missing["gates_passed"])
        self.assertEqual(res_missing["status"], "training_ready_pending_gpu")
        self.assertFalse(res_missing["live_weights_present"])

        if w11.PACK23_SAFETENSORS_PATH.is_file() and w11.WAVE11_SOUP_SAFETENSORS_PATH.is_file():
            res_live = w11.build_wave11_23pack_control_plane_lora_soup_audit(require_live=True)
            self.assertTrue(res_live["gates_passed"])
            self.assertEqual(res_live["status"], "PASS")
            self.assertEqual(res_live["pack23_bytes"], 3_823_649)
            self.assertEqual(res_live["soup23_bytes"], 3_823_649)
            self.assertEqual(res_live["pack23_svd"]["sha256"], w11.WAVE11_EXPECTED_PACK23_SHA256)
            self.assertTrue(res_live["b08_soup_orthogonality"]["orthogonality_ge_97pct"])
            self.assertLessEqual(
                res_live["b08_soup_orthogonality"]["soup_linear_tool_tilt_rad_at_alpha_star"],
                w11.BENIGN_TILT_CAP_RAD,
            )
            self.assertEqual(res_live["seven_sealed_benchmarks_eval"]["total_benchmarks"], 7)
            self.assertEqual(res_live["seven_sealed_benchmarks_eval"]["total_benchmark_rows"], 336)

    def test_06_snapshot_only_cli_passes_all_stdlib_gates_and_emits_1680x1040_png(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            rc = w11.main(["--snapshot-only", "--out-dir", td])
            self.assertEqual(rc, 0)
            out_dir = Path(td)
            self.assertTrue((out_dir / "summary.json").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            png_path = out_dir / w11.DEFAULT_PNG_FILENAME
            self.assertTrue(png_path.is_file())

            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(summary["gates_passed"])
            self.assertEqual(summary["status"], "SNAPSHOT_DRY_RUN_PASS")
            self.assertEqual(summary["sealed_benchmark_suites_count"], 40)
            self.assertEqual(summary["convex_weight_sum_permille"], 1000)
            self.assertEqual(summary["pack23_bytes"], 3_823_649)
            self.assertEqual(summary["soup23_bytes"], 3_823_649)
            self.assertEqual(summary["corpus60_audit"]["leakage_audit"]["exact_leaks"], 0)
            self.assertEqual(summary["corpus60_audit"]["leakage_audit"]["fuzzy_leaks_ge_070"], 0)

            w, h = w9.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((w, h), (1680, 1040))

    def test_07_tilt_budget_breach_forces_fail_closed_even_when_variance_ortho_ge_97pct(self) -> None:
        breach = w9.evaluate_b08_orthogonality_entry(
            adapter_id="test_breach",
            catalog_pack_id="test",
            chordal_rms_cosine=0.14,
            variance_overlap=0.02,
            b08_frob_norm=18.0,
            domain_soup_frob_norm=21.0,
            alpha_star=0.43,
        )
        self.assertGreaterEqual(breach["exact_variance_orthogonality_pct"], 97.0)
        self.assertGreater(breach["soup_linear_tool_tilt_rad_at_alpha_star"], w11.BENIGN_TILT_CAP_RAD)
        self.assertFalse(breach["orthogonality_ge_97pct"])

        if w11.PACK23_SAFETENSORS_PATH.is_file() and w11.WAVE11_SOUP_SAFETENSORS_PATH.is_file():
            fake_breach = dict(breach)
            fake_breach["orthogonality_pct"] = 98.0
            with mock.patch.object(w11, "compute_b08_soup_orthogonality_23", return_value=fake_breach):
                res = w11.build_wave11_23pack_control_plane_lora_soup_audit(require_live=True)
                self.assertFalse(res["gates_passed"])
                self.assertEqual(res["status"], "FAIL_CLOSED")

    def test_08_full_126_modules_strict_seed_collision_topk_routing_and_strict_wire_gate(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            paths_by_id = _make_synthetic_23pack_dir(root)
            mat_full = w11.analyze_23pack_orthogonality_matrix(
                paths_by_id,
                module_stride=1,
                strict_zero_seed_exemptions=True,
            )
            self.assertEqual(mat_full["evaluated_modules_count"], 126)
            self.assertEqual(mat_full["module_stride"], 1)
            self.assertTrue(mat_full["strict_unexempted_atomic_pairwise_above_95pct"])
            self.assertTrue(mat_full["atomic_pairwise_above_95pct"])

        # Dynamic Top-K blocks simultaneous co-activation of colliding #16 + #23 legacy seed pair
        blocked_pair = w11.evaluate_dynamic_topk_plus_b08_routing(
            ["wave7_frontier_kinetic_mix", "wave11_control_plane_p0p1"]
        )
        self.assertFalse(blocked_pair["permitted"])
        ok_topk = w11.evaluate_dynamic_topk_plus_b08_routing(
            ["wave11_control_plane_p0p1", "wave10_composable_components"]
        )
        self.assertTrue(ok_topk["permitted"])
        self.assertEqual(ok_topk["active_effective_rank"], 24)

        # Strict wire check rejects hallucinated/malformed tool calls that legacy `or is_call` passed
        wire_bad, pol_bad, _, _, _ = w11.check_wire_and_polarity_strict(
            "<start_function_call>call:nonexistent_hallucinated_tool{foo:1}<end_function_call>",
            {"completion": "<start_function_call>call:check_privacy_ledger{}<end_function_call>"},
        )
        self.assertFalse(wire_bad)
        self.assertFalse(pol_bad)

        # Snapshot fallback honestly marks live_weights_verified=False and promotion_eligible=False
        snap = w11._build_snapshot_7bench_eval_fallback()
        self.assertFalse(snap["live_weights_verified"])
        self.assertFalse(snap["promotion_eligible"])
        self.assertEqual(snap["provenance"], "OFFLINE_DETERMINISTIC_FIXTURE_NOT_LIVE_WEIGHTS")

        dpo_check = w11.verify_dpo_pairs_margin_readiness()
        self.assertTrue(dpo_check["ok"])
        self.assertGreater(dpo_check["pairs_checked"], 0)


if __name__ == "__main__":
    unittest.main()
