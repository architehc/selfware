import math
import unittest
from pathlib import Path
import sys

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


if __name__ == "__main__":
    unittest.main()
