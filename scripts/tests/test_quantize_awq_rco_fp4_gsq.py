from __future__ import annotations

import ast
import math
from pathlib import Path
import struct
import sys
import tempfile
import unittest

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import quantize_awq_rco_fp4_gsq as qmod  # noqa: E402


def _pack_gguf_str(s: str) -> bytes:
    raw = s.encode("utf-8")
    return struct.pack("<Q", len(raw)) + raw


def _write_minimal_gemma3_template_gguf(path: Path, *, d_model: int = 32, d_ff: int = 32) -> None:
    """Create a valid minimal 1-layer GGUF v3 template matching Gemma 3 tensor naming."""
    kv_bytes = (
        _pack_gguf_str("general.architecture")
        + struct.pack("<I", 8)
        + _pack_gguf_str("gemma3")
    )
    tensors = [
        ("token_embd.weight", (d_model, 64), 2),
        ("blk.0.attn_norm.weight", (d_model,), 0),
        ("blk.0.attn_q.weight", (d_model, 64), 2),
        ("blk.0.attn_k.weight", (d_model, 32), 2),
        ("blk.0.attn_v.weight", (d_model, 32), 2),
        ("blk.0.attn_output.weight", (64, d_model), 2),
        ("blk.0.ffn_norm.weight", (d_model,), 0),
        ("blk.0.ffn_gate.weight", (d_model, d_ff), 2),
        ("blk.0.ffn_up.weight", (d_model, d_ff), 2),
        ("blk.0.ffn_down.weight", (d_ff, d_model), 2),
        ("output_norm.weight", (d_model,), 0),
    ]
    t_entries = []
    for name, dims, ttype in tensors:
        t_entries.append(
            _pack_gguf_str(name)
            + struct.pack("<I", len(dims))
            + struct.pack(f"<{len(dims)}Q", *dims)
            + struct.pack("<IQ", ttype, 0)
        )
    header = b"GGUF" + struct.pack("<IQQ", 3, len(tensors), 1)
    path.write_bytes(header + kv_bytes + b"".join(t_entries) + b"\x00" * 64)


class TestQuantizeAwqRcoMxfp4(unittest.TestCase):
    def test_script_is_100pct_hermetic_zero_external_brain_or_scratch_paths(self) -> None:
        src_path = SCRIPTS_DIR / "quantize_awq_rco_fp4_gsq.py"
        src_text = src_path.read_text(encoding="utf-8")
        for forbidden in (
            "/Users/ivo",
            ".gemini",
            "antigravity-cli",
            "90e50ec0",
            "spec_from_file_location",
            "export_fg270m_safetensors_to_gguf",
        ):
            self.assertNotIn(forbidden, src_text, f"Non-hermetic reference found: {forbidden}")

        tree = ast.parse(src_text)
        allowed_top_level = {
            "__future__",
            "argparse",
            "hashlib",
            "json",
            "math",
            "pathlib",
            "struct",
            "sys",
            "time",
            "typing",
        }
        for node in tree.body:
            if isinstance(node, ast.Import):
                for alias in node.names:
                    self.assertIn(alias.name.split(".")[0], allowed_top_level)
            elif isinstance(node, ast.ImportFrom) and node.module:
                self.assertIn(node.module.split(".")[0], allowed_top_level)

    def test_e8m0_to_f32_half_matches_ocp_and_ggml_exact(self) -> None:
        self.assertAlmostEqual(qmod.e8m0_to_f32_half_scalar(127), 0.5, places=7)
        self.assertAlmostEqual(qmod.e8m0_to_f32_half_scalar(128), 1.0, places=7)
        self.assertAlmostEqual(qmod.e8m0_to_f32_half_scalar(126), 0.25, places=7)
        self.assertEqual(qmod.e8m0_to_f32_half_scalar(255), 0.0)

    def test_mxfp4_q8_0_and_q4_0_block_roundtrip_high_cosine_and_zero_blocks(self) -> None:
        zeros_mx = qmod.quantize_mxfp4_block_py([0.0] * 32)
        self.assertEqual(len(zeros_mx), 17)
        self.assertEqual(qmod.dequantize_mxfp4_block_py(zeros_mx), [0.0] * 32)

        zeros_q8 = qmod.quantize_q8_0_block_py([0.0] * 32)
        self.assertEqual(len(zeros_q8), 34)
        self.assertEqual(qmod.dequantize_q8_0_block_py(zeros_q8), [0.0] * 32)

        zeros_q4 = qmod.quantize_q4_0_block_py([0.0] * 32)
        self.assertEqual(len(zeros_q4), 18)
        self.assertEqual(qmod.dequantize_q4_0_block_py(zeros_q4), [0.0] * 32)

        vec = [math.sin(i * 0.31) * 2.1 for i in range(32)]
        raw_mx = qmod.quantize_mxfp4_block_py(vec)
        deq_mx = qmod.dequantize_mxfp4_block_py(raw_mx)
        self.assertGreaterEqual(qmod.weighted_cosine_py([vec], [deq_mx]), 0.985)

        raw_q8 = qmod.quantize_q8_0_block_py(vec)
        deq_q8 = qmod.dequantize_q8_0_block_py(raw_q8)
        self.assertGreaterEqual(qmod.weighted_cosine_py([vec], [deq_q8]), 0.9995)

        raw_q4 = qmod.quantize_q4_0_block_py(vec)
        deq_q4 = qmod.dequantize_q4_0_block_py(raw_q4)
        self.assertGreaterEqual(qmod.weighted_cosine_py([vec], [deq_q4]), 0.985)

    def test_sylvester_hadamard_is_orthogonal(self) -> None:
        h16 = qmod.sylvester_hadamard_py(16)
        self.assertEqual(len(h16), 16)
        for i in range(16):
            for j in range(16):
                ip = sum(h16[i][k] * h16[j][k] for k in range(16))
                self.assertAlmostEqual(ip, 1.0 if i == j else 0.0, places=6)

    def test_gguf_to_hf_name_inlined_mapping(self) -> None:
        self.assertEqual(qmod.gguf_to_hf_name("token_embd.weight"), ("model.embed_tokens.weight", False))
        self.assertEqual(qmod.gguf_to_hf_name("output_norm.weight"), ("model.norm.weight", True))
        self.assertEqual(
            qmod.gguf_to_hf_name("blk.5.attn_norm.weight"),
            ("model.layers.5.input_layernorm.weight", True),
        )
        self.assertEqual(
            qmod.gguf_to_hf_name("blk.5.attn_output.weight"),
            ("model.layers.5.self_attn.o_proj.weight", False),
        )
        self.assertEqual(
            qmod.gguf_to_hf_name("blk.17.ffn_down.weight"),
            ("model.layers.17.mlp.down_proj.weight", False),
        )

    def test_zero_cost_awq_rco_folds_preserve_exact_linear_and_mqa_outputs(self) -> None:
        d_model = 32
        d_ff = 32
        weights = {
            "model.layers.0.input_layernorm.weight": [0.05 * ((i % 5) - 2) for i in range(d_model)],
            "model.layers.0.self_attn.q_proj.weight": [
                [math.sin((r + 1) * (c + 1) * 0.11) for c in range(d_model)] for r in range(64)
            ],
            "model.layers.0.self_attn.k_proj.weight": [
                [math.cos((r + 1) * (c + 1) * 0.13) for c in range(d_model)] for r in range(32)
            ],
            "model.layers.0.self_attn.v_proj.weight": [
                [math.sin((r + 2) * (c + 1) * 0.09) for c in range(d_model)] for r in range(32)
            ],
            "model.layers.0.self_attn.o_proj.weight": [
                [math.cos((r + 1) * (c + 2) * 0.07) for c in range(64)] for r in range(d_model)
            ],
            "model.layers.0.pre_feedforward_layernorm.weight": [0.03 * ((i % 7) - 3) for i in range(d_model)],
            "model.layers.0.mlp.gate_proj.weight": [
                [math.sin((r + 1) * (c + 3) * 0.05) for c in range(d_model)] for r in range(d_ff)
            ],
            "model.layers.0.mlp.up_proj.weight": [
                [math.cos((r + 3) * (c + 1) * 0.06) for c in range(d_model)] for r in range(d_ff)
            ],
            "model.layers.0.mlp.down_proj.weight": [
                [math.sin((r + 2) * (c + 2) * 0.08) for c in range(d_ff)] for r in range(d_model)
            ],
        }
        orig = {k: ([list(r) for r in v] if isinstance(v[0], list) else list(v)) for k, v in weights.items()}
        salience = {
            "L0.attn_in": [1.0 + (8.0 if i == 3 else 0.1 * i) for i in range(d_model)],
            "L0.mlp_in": [1.0 + (6.0 if i == 5 else 0.05 * i) for i in range(d_model)],
            "L0.ffn_mid": [1.0 + (7.0 if i == 2 else 0.08 * i) for i in range(d_ff)],
        }
        qmod.apply_zero_cost_awq_rco_folds_py(
            weights, salience, num_layers=1, head_dim=32, enable_awq=True, enable_rco_vo=True
        )

        # Verify exact Fold 1 + Fold 2 invariance: x -> norm -> v_proj -> MQA broadcast(2 Q heads) -> o_proj
        x = [math.sin(i * 0.19 + 0.4) for i in range(d_model)]

        def eval_vo(w_dict: dict) -> list[float]:
            ln_w = w_dict["model.layers.0.input_layernorm.weight"]
            normed = [xi * (1.0 + wi) for xi, wi in zip(x, ln_w)]
            wv = w_dict["model.layers.0.self_attn.v_proj.weight"]
            v_out = [sum(row[c] * normed[c] for c in range(d_model)) for row in wv]
            # MQA broadcast: 1 KV head (32) repeated across 2 Q heads (64)
            attn_concat = v_out + v_out
            wo = w_dict["model.layers.0.self_attn.o_proj.weight"]
            return [sum(row[c] * attn_concat[c] for c in range(64)) for row in wo]

        y_orig = eval_vo(orig)
        y_fold = eval_vo(weights)
        for a, b in zip(y_orig, y_fold):
            self.assertAlmostEqual(a, b, places=4)

    def test_hermetic_stdlib_gguf_export_and_q8_sensitivity_promotion(self) -> None:
        d_model = 32
        d_ff = 32
        with tempfile.TemporaryDirectory(prefix="test_hermetic_mxfp4_") as tmp:
            tpl = Path(tmp) / "template.gguf"
            out = Path(tmp) / "exported_mxfp4.gguf"
            _write_minimal_gemma3_template_gguf(tpl, d_model=d_model, d_ff=d_ff)

            weights = {
                "model.embed_tokens.weight": [
                    [math.sin((r + 1) * (c + 1) * 0.1) for c in range(d_model)] for r in range(64)
                ],
                "model.norm.weight": [0.01 * i for i in range(d_model)],
                "model.layers.0.input_layernorm.weight": [0.02 * i for i in range(d_model)],
                "model.layers.0.self_attn.q_proj.weight": [
                    [math.sin((r + 1) * (c + 1) * 0.12) for c in range(d_model)] for r in range(64)
                ],
                "model.layers.0.self_attn.k_proj.weight": [
                    [math.cos((r + 1) * (c + 1) * 0.11) for c in range(d_model)] for r in range(32)
                ],
                "model.layers.0.self_attn.v_proj.weight": [
                    [math.sin((r + 2) * (c + 1) * 0.09) for c in range(d_model)] for r in range(32)
                ],
                "model.layers.0.self_attn.o_proj.weight": [
                    [math.cos((r + 1) * (c + 2) * 0.08) for c in range(64)] for r in range(d_model)
                ],
                "model.layers.0.pre_feedforward_layernorm.weight": [0.01 * i for i in range(d_model)],
                "model.layers.0.mlp.gate_proj.weight": [
                    [math.sin((r + 1) * (c + 3) * 0.05) for c in range(d_model)] for r in range(d_ff)
                ],
                "model.layers.0.mlp.up_proj.weight": [
                    [math.cos((r + 3) * (c + 1) * 0.06) for c in range(d_model)] for r in range(d_ff)
                ],
                # Inject a steep dynamic-range outlier into down_proj to trigger Q8_0 sensitivity promotion
                "model.layers.0.mlp.down_proj.weight": [
                    [(50.0 if c == 0 else 0.35 * math.sin(r + c + 1)) for c in range(d_ff)]
                    for r in range(d_model)
                ],
            }
            salience = {
                "L0.attn_in": [1.0] * d_model,
                "L0.mlp_in": [1.0] * d_model,
                "L0.ffn_mid": [1.0] * d_ff,
            }
            rep = qmod.export_awq_rco_mxfp4_gguf_py(
                weights,
                salience,
                tpl,
                out,
                num_layers=1,
                head_dim=32,
                layer_qtype="mxfp4",
                embed_qtype="q4_0",
                min_tensor_cosine=0.999,
            )
            self.assertTrue(out.is_file())
            self.assertEqual(out.read_bytes()[:4], b"GGUF")
            self.assertEqual(len(rep["sha256"]), 64)
            self.assertGreaterEqual(rep["promoted_to_q8_count"], 1)
            self.assertIn("q4_0", rep["qtype_counts"])
            self.assertIn("q8_0", rep["qtype_counts"])

    def test_cli_selftest_exits_zero(self) -> None:
        self.assertEqual(qmod.main(["--selftest"]), 0)


if __name__ == "__main__":
    unittest.main()
