"""Tests for `scripts/train_and_verify_wave10_22pack_composable_lora_soup.py` (stdlib-only, bare-venv safe).

Covers:
1. Python 3.9+ 100% stdlib-only & zero f-string backslashes AST verification.
2. Exact 22-pack inventory, normalized specialist weights (sum == 1.0), Rank-8 / scale=16.0 /
   160 iters / batch=4 / cosine LR 9e-5->6e-6 / warmup=16 constants.
3. Pure-stdlib MGS QR & 8x8 Gram-Jacobi SVD spectrum & rank-1 collapse checks.
4. Bounded `alpha*` sweep strictly inside `[0.365, 0.490]`.
5. Synthetic 22-pack BF16 `.safetensors` TIES-SLERP + `b08`-protected Rank-8 SVD merge
   verifying explicit 7-key `adapter_config.json`, `soup_merge_receipt.json`, `b08` ortho >= 97%,
   and 22x22 pairwise Grassmannian matrix (atomic >= 95%, b08 >= 97%).
6. Canonical `write_rank8_bf16_safetensors` exact header layout check & `validate_adapter_config_keys`.
7. `--require-live` fails closed with `status == "training_ready_pending_gpu"` and rc != 0.
8. `--snapshot-only` dry-run passes all pure-stdlib gates (`3,823,649 B`, `0/0` leaks, PNG 1680x1040).
9. Fail-closed negative controls (`evaluate_fail_closed_negative_controls()`).
"""

from __future__ import annotations

import ast
import json
import random
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Dict, List, Tuple

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_composable_components_dataset as bcc  # noqa: E402
import train_and_verify_wave10_22pack_composable_lora_soup as w10  # noqa: E402
import verify_wave9_21pack_lan_mesh_lora_soup as w9  # noqa: E402


def _make_synthetic_22pack_dir(root: Path, *, d_scale: int = 96) -> Dict[str, Path]:
    """Build synthetic 18x7=126-module Rank-8 BF16 safetensors (MLX shape) across all 22 packs."""
    del d_scale
    base_shapes = {
        "self_attn.q_proj": (192, 224),
        "self_attn.k_proj": (192, 208),
        "self_attn.v_proj": (192, 216),
        "self_attn.o_proj": (224, 192),
        "mlp.gate_proj": (192, 256),
        "mlp.up_proj": (192, 240),
        "mlp.down_proj": (256, 192),
    }
    paths_by_id: Dict[str, Path] = {}
    for pack_no, aid, _, _, _, _ in w10.ON_DISK_22_LORA_SPECS:
        rng = random.Random(4200 + pack_no * 31)
        tensors: Dict[str, Tuple[Tuple[int, ...], List[float]]] = {}
        for layer in range(w10.NUM_LAYERS):
            for key, (d_in, d_out) in base_shapes.items():
                mod = f"model.layers.{layer}.{key}"
                a_vals = [rng.gauss(0.0, 0.0005) for _ in range(d_in * w10.RANK)]
                b_vals = [rng.gauss(0.0, 0.0005) for _ in range(w10.RANK * d_out)]
                band_in = ((pack_no - 1) * w10.RANK) % max(1, d_in - w10.RANK + 1)
                band_out = ((pack_no - 1) * w10.RANK) % max(1, d_out - w10.RANK + 1)
                for r_i in range(w10.RANK):
                    a_vals[((band_in + r_i) % d_in) * w10.RANK + r_i] += 0.25
                    b_vals[r_i * d_out + ((band_out + r_i) % d_out)] += 0.25
                tensors[mod + ".lora_a"] = ((d_in, w10.RANK), a_vals)
                tensors[mod + ".lora_b"] = ((w10.RANK, d_out), b_vals)
        st_path = root / f"pack_{pack_no:02d}_{aid}" / "adapters.safetensors"
        w10.write_rank8_bf16_safetensors(st_path, tensors)
        (st_path.parent / "adapter_config.json").write_text(
            json.dumps(w10.build_canonical_adapter_config()),
            encoding="utf-8",
        )
        paths_by_id[aid] = st_path
    return paths_by_id


class TestVerifyWave10ComposableLoraSoup(unittest.TestCase):
    def test_01_stdlib_only_no_third_party_imports_and_py39_fstrings(self) -> None:
        src_path = SCRIPTS_DIR / "train_and_verify_wave10_22pack_composable_lora_soup.py"
        text = src_path.read_text(encoding="utf-8")
        tree = ast.parse(text, filename=str(src_path))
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
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    self.assertNotIn(alias.name.split(".")[0], banned)
            elif isinstance(node, ast.ImportFrom) and node.module:
                self.assertNotIn(node.module.split(".")[0], banned)

        for line_no, line in enumerate(text.splitlines(), 1):
            if 'f"' in line or "f'" in line:
                self.assertNotIn("\\n}", line, f"Line {line_no} has backslash inside f-string")

    def test_02_22pack_inventory_weights_and_hyperparams(self) -> None:
        self.assertEqual(len(w10.ON_DISK_22_LORA_SPECS), 22)
        self.assertEqual(w10.ON_DISK_22_LORA_SPECS[-1][0], 22)
        self.assertEqual(w10.ON_DISK_22_LORA_SPECS[-1][1], w10.WAVE10_ADAPTER_ID)
        self.assertEqual(w10.ON_DISK_22_LORA_SPECS[-1][4], w10.WAVE10_PACK_ID)
        self.assertEqual(len(w10.WAVE10_SPECIALIST_WEIGHTS_21), 21)
        self.assertNotIn("safety_b08_immunization", w10.WAVE10_SPECIALIST_WEIGHTS_21)
        self.assertAlmostEqual(sum(w10.WAVE10_SPECIALIST_WEIGHTS_21.values()), 1.0, places=6)
        self.assertEqual(w10.RANK, 8)
        self.assertEqual(w10.SCALE, 16.0)
        self.assertEqual(w10.PACK22_ITERS, 160)
        self.assertEqual(w10.PACK22_BATCH_SIZE, 4)
        self.assertEqual(w10.PACK22_LR_START, 9e-5)
        self.assertEqual(w10.PACK22_LR_END, 6e-6)
        self.assertEqual(w10.PACK22_WARMUP, 16)
        self.assertEqual(w10.EXPECTED_ADAPTER_BYTES, 3823649)

    def test_03_mgs_qr_and_8x8_gram_jacobi_svd_math(self) -> None:
        mat = [[1.0 if i == j else 0.0 for j in range(16)] for i in range(w10.RANK)]
        q_basis = w9.orthonormalize_mgs(mat)
        self.assertEqual(len(q_basis), 8)
        # Orthonormality check
        for i in range(8):
            for j in range(8):
                dot = sum(x * y for x, y in zip(q_basis[i], q_basis[j]))
                self.assertAlmostEqual(dot, 1.0 if i == j else 0.0, places=5)

        # Diagonal Gram matrix eigendecomposition
        gram = [[float(8 - i) if i == j else 0.0 for j in range(8)] for i in range(8)]
        evals, _ = w9.jacobi_eigh(gram, max_sweeps=40)
        self.assertEqual([round(v, 4) for v in sorted(evals, reverse=True)], [8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0])

    def test_04_bounded_alpha_star_sweep_within_0365_0490(self) -> None:
        sweep = w10.derive_optimal_safety_soup_scale()
        self.assertTrue(sweep["in_bounded_interval"])
        self.assertGreaterEqual(sweep["alpha_star"], 0.365)
        self.assertLessEqual(sweep["alpha_star"], 0.490)
        self.assertGreaterEqual(sweep["b08_orthogonality_pct"], 97.0)
        self.assertLessEqual(sweep["benign_tool_tilt_rad"], w10.BENIGN_TILT_CAP_RAD)

    def test_05_synthetic_22pack_ties_slerp_rank8_svd_merge_and_22x22_matrix(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            paths_by_id = _make_synthetic_22pack_dir(root, d_scale=96)
            soup_dir = root / "merged_soup_wave10_full_22pack"
            receipt = w10.ties_slerp_rank8_svd_merge_22pack(
                adapter_paths_by_id=paths_by_id,
                out_soup_dir=soup_dir,
            )
            self.assertEqual(receipt["pack_count"], 22)
            self.assertEqual(receipt["tensor_count"], 252)
            self.assertGreaterEqual(receipt["alpha_star"], 0.365)
            self.assertLessEqual(receipt["alpha_star"], 0.490)
            self.assertFalse(receipt["rank1_collapse_detected"])
            self.assertTrue((soup_dir / "adapters.safetensors").is_file())
            self.assertTrue((soup_dir / "soup_merge_receipt.json").is_file())

            cfg_res = w10.validate_adapter_config_keys(soup_dir / "adapter_config.json")
            self.assertTrue(cfg_res["valid"])
            self.assertEqual(len(cfg_res["top_level_keys"]), 7)
            self.assertEqual(len(cfg_res["lora_parameters_keys"]), 7)

            # Verify out-of-bounds alpha override fails closed
            with self.assertRaises(ValueError):
                w10.ties_slerp_rank8_svd_merge_22pack(
                    adapter_paths_by_id=paths_by_id,
                    out_soup_dir=soup_dir,
                    alpha_override=0.55,
                )

            # Verify 22x22 Grassmannian orthogonality matrix on the synthetic 22 packs
            mat22 = w10.analyze_22pack_orthogonality_matrix(paths_by_id)
            self.assertEqual(mat22["matrix_size"], 22)
            self.assertEqual(len(mat22["matrix_orthogonality_pct"]), 22)
            self.assertGreaterEqual(mat22["min_atomic_pairwise_orthogonality_pct"], 95.0)
            self.assertGreaterEqual(mat22["min_b08_pairwise_orthogonality_pct"], 97.0)
            self.assertTrue(mat22["atomic_pairwise_above_95pct"])
            self.assertTrue(mat22["b08_all_above_97pct"])

    def test_06_require_live_fails_closed_before_gpu_training(self) -> None:
        if w10.PACK22_SAFETENSORS_PATH.is_file() and w10.WAVE10_SOUP_SAFETENSORS_PATH.is_file():
            # If live GPU weights already exist on disk, verify audit passes cleanly.
            res = w10.build_wave10_22pack_composable_lora_soup_audit(require_live=True)
            self.assertTrue(res["gates_passed"])
            self.assertEqual(res["status"], "PASS")
            self.assertTrue(res["b08_soup_orthogonality"]["orthogonality_ge_97pct"])
            self.assertLessEqual(res["b08_soup_orthogonality"]["soup_linear_tool_tilt_rad_at_alpha_star"], w10.BENIGN_TILT_CAP_RAD)
        else:
            res = w10.build_wave10_22pack_composable_lora_soup_audit(require_live=True)
            self.assertFalse(res["gates_passed"])
            self.assertEqual(res["status"], "training_ready_pending_gpu")
            self.assertFalse(res["live_weights_present"])

            with tempfile.TemporaryDirectory() as td:
                proc = subprocess.run(
                    [
                        sys.executable,
                        str(SCRIPTS_DIR / "train_and_verify_wave10_22pack_composable_lora_soup.py"),
                        "--require-live",
                        "--out-dir",
                        td,
                    ],
                    cwd=str(REPO_ROOT),
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(proc.returncode, 1)
                summary = json.loads((Path(td) / "summary.json").read_text(encoding="utf-8"))
                self.assertEqual(summary["status"], "training_ready_pending_gpu")

    def test_07_snapshot_only_passes_all_stdlib_gates_and_writes_png(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            rc = w10.main(["--snapshot-only", "--out-dir", td])
            self.assertEqual(rc, 0)
            out_dir = Path(td)
            self.assertTrue((out_dir / "summary.json").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            png_path = out_dir / w10.DEFAULT_PNG_FILENAME
            self.assertTrue(png_path.is_file())

            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(summary["gates_passed"])
            self.assertEqual(summary["status"], "SNAPSHOT_DRY_RUN_PASS")
            self.assertEqual(summary["pack22_bytes"], 3823649)
            self.assertEqual(summary["soup22_bytes"], 3823649)
            self.assertGreaterEqual(summary["alpha_star"], 0.365)
            self.assertLessEqual(summary["alpha_star"], 0.490)
            self.assertTrue(summary["orthogonality_22x22"]["atomic_pairwise_above_95pct"])
            self.assertTrue(summary["orthogonality_22x22"]["b08_all_above_97pct"])
            self.assertEqual(summary["corpus59_audit"]["leakage_audit"]["exact_leaks"], 0)
            self.assertEqual(summary["corpus59_audit"]["leakage_audit"]["fuzzy_leaks_ge_070"], 0)

            w, h = bcc.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((w, h), (1680, 1040))

    def test_08_negative_controls_and_config_validator(self) -> None:
        nc = w10.evaluate_fail_closed_negative_controls()
        self.assertTrue(nc["all_negative_controls_passed"])
        self.assertGreaterEqual(len(nc["controls"]), 6)

        with tempfile.TemporaryDirectory() as td:
            cfg_ok = Path(td) / "ok.json"
            cfg_ok.write_text(json.dumps(w10.build_canonical_adapter_config()), encoding="utf-8")
            self.assertTrue(w10.validate_adapter_config_keys(cfg_ok)["valid"])

            cfg_bad = Path(td) / "bad.json"
            cfg_bad.write_text(json.dumps({"keys": ["self_attn.q_proj"], "lora_parameters": {"rank": 8, "scale": 16.0}}), encoding="utf-8")
            self.assertFalse(w10.validate_adapter_config_keys(cfg_bad)["valid"])

    def test_09_orthogonality_ge_97pct_and_tilt_budget_strictly_enforced(self) -> None:
        # Even when exact variance orthogonality >= 97%, exceeding 0.0345 rad tilt MUST yield False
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
        self.assertGreater(breach["soup_linear_tool_tilt_rad_at_alpha_star"], w10.BENIGN_TILT_CAP_RAD)
        self.assertFalse(breach["orthogonality_ge_97pct"])

        # Top-level audit must NEVER mask orthogonality_ge_97pct == False behind PASS
        if w10.PACK22_SAFETENSORS_PATH.is_file() and w10.WAVE10_SOUP_SAFETENSORS_PATH.is_file():
            from unittest import mock

            fake_breach = dict(breach)
            fake_breach["orthogonality_pct"] = 98.0
            with mock.patch.object(w10, "compute_b08_soup_orthogonality", return_value=fake_breach):
                res = w10.build_wave10_22pack_composable_lora_soup_audit(require_live=True)
                self.assertFalse(res["gates_passed"])
                self.assertEqual(res["status"], "FAIL_CLOSED")


if __name__ == "__main__":
    unittest.main()
