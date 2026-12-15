#!/usr/bin/env python3
"""Hermetic unit tests for scripts/benchmark_qwen4_35b_a3b_moe_offload.py.

100% Python 3.9+ standard-library only (bare `--without-pip` venv safe).
ZERO network calls, ZERO Metal GPU usage, fast temp mmap test with strict cleanup.
"""

from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import benchmark_qwen4_35b_a3b_moe_offload as bench  # noqa: E402


EXPECTED_QUANT_HISTOGRAM = {
    "BF16": 78,
    "F32": 335,
    "IQ1_M": 6,
    "IQ1_S": 6,
    "IQ2_S": 15,
    "IQ2_XS": 28,
    "IQ2_XXS": 33,
    "IQ3_S": 30,
    "IQ3_XXS": 2,
    "IQ4_XS": 36,
    "Q4_K": 36,
    "Q5_K": 24,
    "Q6_K": 2,
    "Q8_0": 280,
}


class TestRcoPartitionAnalyzer(unittest.TestCase):
    def setUp(self) -> None:
        self.rco_text = bench.build_canonical_iq2s_rco_text()
        self.analysis = bench.analyze_rco_partitions(self.rco_text, source_label="unit_test")

    def test_exact_911_tensors_and_quant_histogram(self) -> None:
        self.assertEqual(self.analysis["tensor_count"], 911)
        self.assertEqual(self.analysis["quant_histogram"], EXPECTED_QUANT_HISTOGRAM)
        self.assertEqual(len(self.analysis["sparse_attn_layers"]), 10)
        self.assertEqual(len(self.analysis["deltanet_layers"]), 30)
        self.assertEqual(
            self.analysis["sparse_attn_layers"],
            [3, 7, 11, 15, 19, 23, 27, 31, 35, 39],
        )

    def test_exact_byte_reconstruction_and_bpw(self) -> None:
        self.assertTrue(self.analysis["exact_byte_match"])
        self.assertEqual(
            self.analysis["reconstructed_core_gguf_bytes"],
            bench.CORE_IQ2S_GGUF_BYTES,
        )
        self.assertAlmostEqual(self.analysis["computed_bpw"], 2.7505, places=4)
        self.assertEqual(
            self.analysis["partitions"]["pinned_shared_core"]["bytes"],
            1_792_561_664,
        )
        self.assertEqual(
            self.analysis["partitions"]["routed_expert_pool"]["bytes"],
            10_078_912_512,
        )
        self.assertEqual(
            self.analysis["partitions"]["ssd_resident_tables"]["bytes"],
            1_503_910_912,
        )

    def test_active_footprint_and_external_ssd_bundles(self) -> None:
        self.assertEqual(self.analysis["active_routed_bytes_per_token"], 314_966_016)
        self.assertEqual(
            self.analysis["active_total_bytes_per_token"],
            1_792_561_664 + 314_966_016,
        )
        ext = self.analysis["external_ssd_shards"]
        self.assertEqual(
            ext["total_flash_bytes_with_ngram_q8_0"],
            bench.CORE_IQ2S_GGUF_BYTES + bench.NGRAM_Q8_0_GGUF_BYTES,
        )
        self.assertEqual(
            ext["total_flash_bytes_with_ngram_bf16"],
            bench.CORE_IQ2S_GGUF_BYTES + bench.NGRAM_BF16_GGUF_BYTES,
        )
        self.assertEqual(ext["ngram_row_bytes_q8_0"], 136)
        self.assertEqual(ext["ngram_row_bytes_bf16"], 256)

    def test_parser_rejects_malformed_and_unknown_quant(self) -> None:
        with self.assertRaises(ValueError):
            bench.parse_rco_allocation_text("broken_row_without_colon\n")
        with self.assertRaises(ValueError):
            bench.parse_rco_allocation_text("output.weight: UNKNOWN_Q99\n")


class TestHybridKvAndDeltaNetState(unittest.TestCase):
    def test_constant_deltanet_and_dh2_4bit_kv_scaling(self) -> None:
        state = bench.compute_hybrid_kv_and_deltanet_state()
        self.assertEqual(state["deltanet_layers"], 30)
        self.assertEqual(state["sparse_attn_layers"], 10)
        self.assertEqual(state["constant_recurrent_total_bytes"], 65_961_984)
        self.assertAlmostEqual(state["constant_recurrent_total_mib"], 62.91, places=2)
        self.assertEqual(state["bytes_per_token"]["dh2_4bit_kv_plus_q8_indexer"], 7120)

        profiles = {p["context_tokens"]: p for p in state["context_profiles"]}
        self.assertAlmostEqual(profiles[8192]["dh2_4bit_total_mib"], 118.53, places=1)
        self.assertAlmostEqual(profiles[32_768]["dh2_4bit_total_mib"], 285.41, places=1)
        self.assertGreater(profiles[32_768]["dh2_savings_vs_naive_x"], 30.0)
        self.assertLess(
            profiles[131_072]["turboquant_k3v2_total_bytes"],
            profiles[131_072]["dh2_4bit_total_bytes"],
        )


class TestLiveMmapBenchmarkAndPlacement(unittest.TestCase):
    def test_fast_temp_mmap_offload_onload_and_cleanup(self) -> None:
        res = bench.run_live_mmap_expert_benchmark(
            slab_mib=8,
            num_experts=64,
            top_k=4,
            layers_per_token=8,
            tokens_per_config=6,
            lru_ratios=(0.10, 0.25, 0.50, 1.00),
            seed=42,
        )
        self.assertTrue(res["executed"])
        self.assertFalse(res["metal_gpu_touched"])
        self.assertTrue(res["temp_file_cleaned"])
        self.assertGreater(res["cold_nvme_bandwidth_mb_per_s"], 0.0)
        self.assertEqual(len(res["sweeps"]), 8)

        zipf = {r["lru_cache_ratio"]: r for r in res["sweeps"] if r["distribution"] == "zipf_s1.15"}
        unif = {r["lru_cache_ratio"]: r for r in res["sweeps"] if r["distribution"] == "uniform"}
        # Zipfian routing must beat Uniform cache hit rate at 25% and 50% LRU ratios.
        self.assertGreater(zipf[0.25]["cache_hit_ratio"], unif[0.25]["cache_hit_ratio"])
        self.assertGreater(zipf[0.50]["cache_hit_ratio"], unif[0.50]["cache_hit_ratio"])
        self.assertGreater(zipf[1.00]["cache_hit_ratio"], zipf[0.10]["cache_hit_ratio"])

    def test_eight_device_plus_lan_host_placement_verdicts(self) -> None:
        rco = bench.analyze_rco_partitions(bench.build_canonical_iq2s_rco_text())
        hyb = bench.compute_hybrid_kv_and_deltanet_state()
        source, profiles = bench.load_browserstack_device_profiles(summary_path=None)
        self.assertEqual(source, "canonical_browserstack_snapshot")
        self.assertEqual(len(profiles), 8)

        matrix = bench.evaluate_device_placement_matrix(rco, hyb, profiles, mmap_bench=None)
        self.assertEqual(len(matrix["devices"]), 9)
        by_slot = {d["slot_id"]: d for d in matrix["devices"]}

        # Honest eligibility tiers verified against measured RAM / JetSam / UFS physics.
        self.assertEqual(
            by_slot["lan_host_mac_m2_max"]["verdict"], "LOCAL_FULL_RESIDENT_LAN_HOST"
        )
        for eligible_slot in (
            "android_google_tensor",
            "android_snapdragon_8_elite",
            "android_mediatek_tablet",
            "ios_apple_m_tablet",
        ):
            self.assertEqual(
                by_slot[eligible_slot]["verdict"], "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE"
            )
            self.assertGreaterEqual(by_slot[eligible_slot]["lru_cache_ratio_pct"], 20.0)
        for tight_slot in ("ios_apple_a18_pro", "ios_apple_a18"):
            self.assertEqual(
                by_slot[tight_slot]["verdict"], "LOCAL_TIGHT_JETSAM_CLEAN_ONLY"
            )
            self.assertFalse(by_slot[tight_slot]["mtp_draft_enabled"])
        for lan_only_slot in ("ios_apple_a16", "android_midtier_snapdragon"):
            self.assertEqual(by_slot[lan_only_slot]["verdict"], "PAIRED_LAN_REQUIRED")
            self.assertFalse(by_slot[lan_only_slot]["mtp_draft_enabled"])

        # Warm Zipfian LRU must beat cold uniform on every mobile device.
        for dev in matrix["devices"]:
            self.assertGreater(dev["projected_warm_zipf_tok_s"], dev["projected_cold_tok_s"])

    def test_end_to_end_offline_cli_zero_network_and_valid_png(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_qwen4_test_") as tmp_dir:
            out_dir = pathlib.Path(tmp_dir)
            with mock.patch("urllib.request.urlopen", side_effect=AssertionError("No network allowed")):
                rc = bench.main(
                    [
                        "--output-dir",
                        str(out_dir),
                        "--run-live-mmap-bench",
                        "--slab-mib",
                        "8",
                        "--tokens-per-config",
                        "4",
                        "--skip-runtime-probe",
                    ]
                )
            self.assertEqual(rc, 0)
            json_path = out_dir / "qwen4_35b_a3b_moe_offload_report.json"
            md_path = out_dir / "qwen4_35b_a3b_moe_offload_report.md"
            png_path = out_dir / "qwen4_35b_a3b_mobile_offload_matrix.png"
            for p in (json_path, md_path, png_path):
                self.assertTrue(p.is_file(), f"Missing artifact: {p}")

            payload = json.loads(json_path.read_text(encoding="utf-8"))
            self.assertEqual(payload["schema_version"], bench.SCHEMA_VERSION)
            self.assertEqual(payload["rco_partition_analysis"]["tensor_count"], 911)
            self.assertTrue(payload["live_mmap_benchmark"]["temp_file_cleaned"])

            png_bytes = png_path.read_bytes()
            w, h = bench.inspect_png_header(png_bytes)
            self.assertEqual((w, h), (1760, 1200))
            self.assertGreater(len(png_bytes), 20_000)

            md_text = md_path.read_text(encoding="utf-8")
            self.assertIn("Qwen4-35B-A3B-GSQ-RCO-IQ2_S", md_text)
            self.assertIn("LOCAL_MMAP_EXPERT_LRU_ELIGIBLE", md_text)
            self.assertIn("LOCAL_TIGHT_JETSAM_CLEAN_ONLY", md_text)
            self.assertIn("PAIRED_LAN_REQUIRED", md_text)


if __name__ == "__main__":
    unittest.main()
