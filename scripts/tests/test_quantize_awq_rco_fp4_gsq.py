import math
from pathlib import Path
import sys
import tempfile
from typing import Any
import unittest
from unittest import mock

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import quantize_awq_rco_fp4_gsq as qmod  # noqa: E402


class TestQuantizeAwqRcoMxfp4(unittest.TestCase):
    def test_e8m0_to_f32_half_matches_ocp_and_ggml_exact(self) -> None:
        self.assertAlmostEqual(qmod.e8m0_to_f32_half_scalar(127), 0.5, places=7)
        self.assertAlmostEqual(qmod.e8m0_to_f32_half_scalar(128), 1.0, places=7)
        self.assertAlmostEqual(qmod.e8m0_to_f32_half_scalar(126), 0.25, places=7)
        self.assertEqual(qmod.e8m0_to_f32_half_scalar(255), 0.0)

    def test_mxfp4_block_roundtrip_high_cosine_and_zero_block(self) -> None:
        zeros = qmod.quantize_mxfp4_block_py([0.0] * 32)
        self.assertEqual(len(zeros), 17)
        self.assertEqual(qmod.dequantize_mxfp4_block_py(zeros), [0.0] * 32)

        vec = [math.sin(i * 0.31) * 2.1 for i in range(32)]
        raw = qmod.quantize_mxfp4_block_py(vec)
        self.assertEqual(len(raw), 17)
        deq = qmod.dequantize_mxfp4_block_py(raw)
        dot = sum(a * b for a, b in zip(vec, deq))
        na = math.sqrt(sum(a * a for a in vec))
        nb = math.sqrt(sum(b * b for b in deq))
        self.assertGreaterEqual(dot / (na * nb), 0.985)

    def test_sylvester_hadamard_is_orthogonal(self) -> None:
        h16 = qmod.sylvester_hadamard_py(16)
        self.assertEqual(len(h16), 16)
        for i in range(16):
            for j in range(16):
                ip = sum(h16[i][k] * h16[j][k] for k in range(16))
                self.assertAlmostEqual(ip, 1.0 if i == j else 0.0, places=6)

    def test_cli_selftest_exits_zero(self) -> None:
        self.assertEqual(qmod.main(["--selftest"]), 0)

    def test_max_4bit_weight_ceiling_forbids_silent_q8_promotion(self) -> None:
        self.assertEqual(qmod.MAX_DEFAULT_WEIGHT_BITS, 4)
        self.assertEqual(qmod.resolve_fallback_qtype("mxfp4", max_weight_bits=4), "q4_0")
        self.assertIsNone(qmod.resolve_fallback_qtype("q4_0", max_weight_bits=4))
        with self.assertRaises(ValueError):
            qmod.resolve_fallback_qtype("q8_0", max_weight_bits=4)
        # Explicit opt-in `--max-weight-bits 8` still permits q8_0 fallback
        self.assertEqual(qmod.resolve_fallback_qtype("mxfp4", max_weight_bits=8), "q8_0")

    def test_rewrite_gguf_kv_header_strips_q8_template_and_stamps_mostly_q4_0(self) -> None:
        import io
        import struct

        template_kvs = [
            ("general.architecture", qmod.GGUF_KV_TYPE_STRING, "gemma3", None),
            ("general.name", qmod.GGUF_KV_TYPE_STRING, "Selfware-FunctionGemma-270M-Q8_0", None),
            ("general.file_type", qmod.GGUF_KV_TYPE_UINT32, qmod.GGUF_FILE_TYPE_MOSTLY_Q8_0, None),
            ("quantize.imatrix.file", qmod.GGUF_KV_TYPE_STRING, "stale.dat", None),
            ("tokenizer.ggml.model", qmod.GGUF_KV_TYPE_STRING, "llama", None),
        ]
        hdr_f32, ft, ft_name = qmod.rewrite_gguf_kv_header(
            template_kvs,
            n_tensors=236,
            layer_qtype="mxfp4",
            embed_qtype="q4_0",
            norm_qtype="f32",
            max_weight_bits=4,
        )
        self.assertEqual(ft, qmod.GGUF_FILE_TYPE_MOSTLY_Q4_0)
        self.assertEqual(ft_name, "MOSTLY_Q4_0")

        buf = io.BytesIO(hdr_f32)
        magic, ver, nt, nkv = struct.unpack("<4sIQQ", buf.read(24))
        self.assertEqual((magic, ver, nt), (b"GGUF", 3, 236))
        parsed = {}
        for _ in range(nkv):
            klen = struct.unpack("<Q", buf.read(8))[0]
            k = buf.read(klen).decode("utf-8")
            vt = struct.unpack("<I", buf.read(4))[0]
            val, _ = qmod._read_gguf_kv_value(buf, vt)
            parsed[k] = val
        self.assertEqual(parsed["general.file_type"], 2)
        self.assertNotIn("quantize.imatrix.file", parsed)
        self.assertNotIn("Q8_0", parsed["general.name"])
        self.assertEqual(parsed["selfware.quant.norm_qtype"], "f32")
        self.assertTrue(parsed["selfware.quant.all_matrix_tensors_le_4bit"])
        self.assertFalse(parsed["selfware.quant.all_tensors_le_4bit"])
        self.assertEqual(parsed["selfware.kv.default_precision"], "gsq_q4_0")
        self.assertEqual(parsed["selfware.kv.max_context_tokens"], 32768)

        # Strict all-tensor <= 4-bit mode (`--norm-qtype q4_0`) marks `all_tensors_le_4bit = True`
        hdr_all4, ft4, _ = qmod.rewrite_gguf_kv_header(
            template_kvs,
            n_tensors=236,
            layer_qtype="mxfp4",
            embed_qtype="q4_0",
            norm_qtype="q4_0",
            max_weight_bits=4,
        )
        self.assertEqual(ft4, qmod.GGUF_FILE_TYPE_MOSTLY_Q4_0)
        buf4 = io.BytesIO(hdr_all4)
        _, _, _, nkv4 = struct.unpack("<4sIQQ", buf4.read(24))
        parsed4 = {}
        for _ in range(nkv4):
            klen = struct.unpack("<Q", buf4.read(8))[0]
            k = buf4.read(klen).decode("utf-8")
            vt = struct.unpack("<I", buf4.read(4))[0]
            val, _ = qmod._read_gguf_kv_value(buf4, vt)
            parsed4[k] = val
        self.assertTrue(parsed4["selfware.quant.all_tensors_le_4bit"])
        self.assertEqual(parsed4["selfware.quant.norm_qtype"], "q4_0")

    def test_main_exits_nonzero_when_cosine_gate_fails(self) -> None:
        import json
        import tempfile
        from unittest import mock

        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            tmpl = td_p / "tmpl.gguf"
            tmpl.write_bytes(b"GGUF")
            out_g = td_p / "out.gguf"
            rep_p = td_p / "rep.json"
            failed_rep = {
                "ok": False,
                "cosine_gate_passed": False,
                "cosine_gate_failure_count": 1,
                "cosine_gate_failures": [
                    {
                        "tensor": "blk.0.ffn_down.weight",
                        "qtype": "q4_0",
                        "raw_cosine": 0.91,
                        "final_cosine": 0.94,
                        "min_tensor_cosine_gate": 0.994,
                        "fallback_attempted": True,
                    }
                ],
                "out_gguf": None,
            }
            with mock.patch.object(qmod, "export_awq_rco_mxfp4_gguf", return_value=failed_rep):
                rc = qmod.main([
                    "--template-gguf", str(tmpl),
                    "--out-gguf", str(out_g),
                    "--report-json", str(rep_p),
                    "--min-tensor-cosine", "0.994",
                ])
            self.assertEqual(rc, 1)
            self.assertFalse(out_g.exists())
            saved = json.loads(rep_p.read_text(encoding="utf-8"))
            self.assertFalse(saved["cosine_gate_passed"])
            self.assertEqual(saved["cosine_gate_failure_count"], 1)

    def test_weighted_cosine_rejects_near_zero_collapse_and_missing_gate_key(self) -> None:
        # All-zero or near-zero quantized output (one-sided OR both-sided OR zero-salience) MUST score 0.0 (never 1.0!)
        self.assertEqual(qmod.weighted_cosine_similarity([1.0, -2.0, 0.5], [0.0, 0.0, 0.0]), 0.0)
        self.assertEqual(qmod.weighted_cosine_similarity([0.0, 0.0, 0.0], [1.0, 0.5, -0.25]), 0.0)
        self.assertEqual(qmod.weighted_cosine_similarity([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]), 0.0)
        self.assertEqual(qmod.weighted_cosine_similarity([1e-13, -2e-13], [0.0, 0.0]), 0.0)
        self.assertEqual(qmod.weighted_cosine_similarity([1.0, 2.0], [0.0, 0.0], sal=[0.0, 0.0]), 0.0)
        self.assertAlmostEqual(qmod.weighted_cosine_similarity([1.0, 2.0], [2.0, 4.0]), 1.0, places=6)

        # Missing or non-bool `cosine_gate_passed` in export report MUST fail closed with exit code 1
        with tempfile.TemporaryDirectory() as td:
            tpl = Path(td) / "tpl.gguf"
            out = Path(td) / "out.gguf"
            tpl.write_bytes(b"GGUF")
            for bad_rep in ({}, {"cosine_gate_passed": None}, {"cosine_gate_passed": "true"}):
                with mock.patch.object(qmod, "export_awq_rco_mxfp4_gguf", return_value=bad_rep):
                    rc = qmod.main(["--template-gguf", str(tpl), "--out-gguf", str(out)])
                self.assertEqual(rc, 1, f"bad report {bad_rep!r} must exit 1")

    def test_quantized_1d_norms_are_cosine_gated_and_failed_fallback_not_promoted(self) -> None:
        import struct

        try:
            import mlx.core as mx  # type: ignore[import-not-found]
            import mlx_lm  # type: ignore[import-not-found]
            import numpy as np  # type: ignore[import-not-found]
        except Exception:
            # Pure-stdlib bare-venv environment: verify source-level invariant on `export_awq_rco_mxfp4_gguf`
            src = (SCRIPTS_DIR / "quantize_awq_rco_fp4_gsq.py").read_text(encoding="utf-8")
            self.assertIn('"tensor_kind": "1d_norm"', src)
            self.assertIn("fallback_missed_gate.append(rec)", src)
            self.assertIn("if cos_fb >= min_tensor_cosine:", src)
            return

        class _FakeModel:
            def __init__(self, params: dict) -> None:
                self._params = params

            def parameters(self) -> dict:
                return self._params

            def named_modules(self) -> list:
                return []

        def _wstr(s: str) -> bytes:
            b = s.encode("utf-8")
            return struct.pack("<Q", len(b)) + b

        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            tmpl = td_p / "tmpl.gguf"
            out_g = td_p / "out.gguf"
            hdr = bytearray(struct.pack("<4sIQQ", b"GGUF", 3, 2, 1))
            hdr += _wstr("general.architecture") + struct.pack("<I", qmod.GGUF_KV_TYPE_STRING) + _wstr("gemma3")
            hdr += _wstr("output_norm.weight") + struct.pack("<I", 1) + struct.pack("<Q", 32) + struct.pack("<IQ", 0, 0)
            hdr += _wstr("blk.0.ffn_down.weight") + struct.pack("<I", 2) + struct.pack("<2Q", 32, 32) + struct.pack("<IQ", 2, 128)
            tmpl.write_bytes(bytes(hdr) + b"\x00" * 1024)

            # Case 1: Constant 2D matrix has exact cosine 1.0 under q4_0, while sine 1D norm has
            # real q4_0 quantization error (< 0.99999) -> MUST fail gate on quantized 1D norm!
            norm_sine = np.sin(np.arange(32, dtype=np.float32) * 0.41) * 3.0
            mat_const = np.ones((32, 32), dtype=np.float32)
            fake_model_1 = _FakeModel({
                "model.norm.weight": mx.array(norm_sine),
                "model.layers.0.mlp.down_proj.weight": mx.array(mat_const),
            })
            with mock.patch.object(mlx_lm, "load", return_value=(fake_model_1, None)):
                rep_norm_fail = qmod.export_awq_rco_mxfp4_gguf(
                    "dummy-base",
                    None,
                    None,
                    tmpl,
                    out_g,
                    layer_qtype="q4_0",
                    embed_qtype="q4_0",
                    norm_qtype="q4_0",
                    max_weight_bits=4,
                    min_tensor_cosine=0.99999,
                    enable_awq=False,
                    enable_rco_vo=False,
                )
            self.assertFalse(rep_norm_fail["ok"])
            self.assertFalse(rep_norm_fail["cosine_gate_passed"])
            self.assertFalse(out_g.exists())
            self.assertTrue(
                any(
                    f["tensor"] == "output_norm.weight" and f.get("tensor_kind") == "1d_norm"
                    for f in rep_norm_fail["cosine_gate_failures"]
                ),
                rep_norm_fail["cosine_gate_failures"],
            )

            # Case 2: Sine 2D matrix under real mxfp4 (~0.995) falls back to real q4_0 (~0.998),
            # which improves cosine yet STILL misses min_tensor_cosine=0.9999 -> MUST NOT be labeled
            # `promoted`; MUST appear in `fallback_missed_gate` and fail gate with no GGUF written!
            mat_sine = np.sin(np.arange(32 * 32, dtype=np.float32).reshape(32, 32) * 0.27) * 1.5
            fake_model_2 = _FakeModel({
                "model.norm.weight": mx.array(np.zeros((32,), dtype=np.float32)),
                "model.layers.0.mlp.down_proj.weight": mx.array(mat_sine),
            })
            with mock.patch.object(mlx_lm, "load", return_value=(fake_model_2, None)):
                rep_fb_miss = qmod.export_awq_rco_mxfp4_gguf(
                    "dummy-base",
                    None,
                    None,
                    tmpl,
                    out_g,
                    layer_qtype="mxfp4",
                    embed_qtype="q4_0",
                    norm_qtype="f32",
                    max_weight_bits=4,
                    min_tensor_cosine=0.9999,
                    enable_awq=False,
                    enable_rco_vo=False,
                )
            self.assertFalse(rep_fb_miss["ok"])
            self.assertFalse(rep_fb_miss["cosine_gate_passed"])
            self.assertFalse(out_g.exists())
            self.assertEqual(rep_fb_miss["promoted_count"], 0)
            self.assertEqual(rep_fb_miss["promoted"], [])
            self.assertGreaterEqual(rep_fb_miss["fallback_missed_gate_count"], 1)
            self.assertFalse(rep_fb_miss["fallback_missed_gate"][0]["met_gate_after_fallback"])


if __name__ == "__main__":
    unittest.main()
