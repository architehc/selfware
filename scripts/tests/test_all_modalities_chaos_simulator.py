#!/usr/bin/env python3
"""Stdlib-only unit tests for `scripts/run_all_modalities_chaos_simulator.py`.

100% Python 3.9+ stdlib (`unittest`) — verified inside a bare `--without-pip` venv.
"""

from __future__ import annotations

import io
import json
import math
import pathlib
import struct
import sys
import tempfile
import unittest
import zipfile

TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_all_modalities_chaos_simulator as sim  # noqa: E402


class TestAllModalitiesChaosGuards(unittest.TestCase):
    def test_sanitize_touch_coordinate_clamps_and_rejects_non_finite(self) -> None:
        self.assertEqual(sim.sanitize_touch_coordinate(50.0, 100.0, 390.0, 844.0), (50.0, 100.0))
        self.assertEqual(sim.sanitize_touch_coordinate(-20.0, 9999.0, 390.0, 844.0), (0.0, 844.0))
        self.assertIsNone(sim.sanitize_touch_coordinate(float("nan"), 10.0, 390.0, 844.0))
        self.assertIsNone(sim.sanitize_touch_coordinate(10.0, float("inf"), 390.0, 844.0))
        self.assertIsNone(sim.sanitize_touch_coordinate(10.0, 10.0, 0.0, 844.0))

    def test_clamp_font_scale_handles_extremes_and_nan(self) -> None:
        self.assertEqual(sim.clamp_font_scale(0.5), 0.75)
        self.assertEqual(sim.clamp_font_scale(3.0), 2.5)
        self.assertEqual(sim.clamp_font_scale(1.25), 1.25)
        self.assertEqual(sim.clamp_font_scale(float("nan")), 1.0)
        self.assertEqual(sim.clamp_font_scale(float("inf")), 1.0)

    def test_sanitize_iq_frame_handles_empty_nan_and_clipping(self) -> None:
        self.assertFalse(sim.sanitize_iq_frame([])["ok"])
        self.assertFalse(sim.sanitize_iq_frame([(float("nan"), 0.0)])["ok"])
        res = sim.sanitize_iq_frame([(1.5, -1.5), (1.0, 1.0), (0.2, -0.2)])
        self.assertTrue(res["ok"])
        self.assertEqual(res["clipped"], 2)
        self.assertTrue(math.isfinite(res["ac_power"]))

    def test_sanitize_imu_window_clamps_100g_and_detects_dead_sensor(self) -> None:
        dead = sim.sanitize_imu_window([(0.0, 0.0, 0.0)] * 10, sample_rate_hz=100.0)
        self.assertTrue(dead["ok"])
        self.assertTrue(dead["dead_sensor"])

        spike = sim.sanitize_imu_window([(100.0, -100.0, 100.0)] * 4, sample_rate_hz=200.0)
        self.assertTrue(spike["ok"])
        self.assertEqual(spike["spikes_clamped"], 4)
        self.assertLessEqual(spike["mean_g"], math.sqrt(3.0) * 16.0 + 1e-6)

        bad_rate = sim.sanitize_imu_window([(0.0, 0.0, 1.0)], sample_rate_hz=0.0)
        self.assertFalse(bad_rate["ok"])

    def test_inspect_pcm_wav_chunk_silence_clipping_and_revocation(self) -> None:
        silence = sim.inspect_pcm_wav_chunk(b"\x00\x00" * 32)
        self.assertTrue(silence["ok"])
        self.assertTrue(silence["silent"])
        self.assertEqual(silence["dbfs"], -120.0)

        clipped = sim.inspect_pcm_wav_chunk(struct.pack("<8h", *([32767, -32767] * 4)))
        self.assertTrue(clipped["ok"])
        self.assertEqual(clipped["clipped_samples"], 8)

        revoked = sim.inspect_pcm_wav_chunk(struct.pack("<4h", 100, 200, 300, 400), mic_permission_granted=False)
        self.assertFalse(revoked["ok"])
        self.assertEqual(revoked["reason"], "mic_permission_revoked")

        corrupt_wav = sim.inspect_pcm_wav_chunk(b"RIFF\x00\x00\x00\x00NOPE1234567890")
        self.assertFalse(corrupt_wav["ok"])

    def test_png_ihdr_bomb_preflight_blocks_10000x10000(self) -> None:
        bomb = sim.build_synthetic_png_ihdr_bomb(10000, 10000)
        ok, reason = sim.preflight_png_header_bounds(bomb)
        self.assertFalse(ok)
        self.assertIn("decompression_bomb_dimensions_blocked", reason)

    def test_swzip_archive_airlock_blocks_traversal_bomb_null_and_secrets(self) -> None:
        # 1. Path traversal
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as zf:
            zf.writestr("../../etc/passwd", "root:x:0:0")
        res = sim.inspect_swzip_archive_airlock(buf.getvalue())
        self.assertFalse(res["accepted"])
        self.assertIn("path_traversal_blocked", res["reason"])

        # 2. Zip bomb ratio > 100x
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            zf.writestr("bomb.txt", b"A" * (256 * 1024))
        res = sim.inspect_swzip_archive_airlock(buf.getvalue())
        self.assertFalse(res["accepted"])
        self.assertIn("zip_bomb_ratio_blocked", res["reason"])

        # 3. Embedded NUL byte in raw ZIP header
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as zf:
            zf.writestr("safeX.txt", "clean")
        nul_zip = buf.getvalue().replace(b"safeX.txt", b"safe\x00.txt")
        self.assertTrue(sim._raw_zip_has_null_byte_filename(nul_zip))
        res = sim.inspect_swzip_archive_airlock(nul_zip)
        self.assertFalse(res["accepted"])
        self.assertEqual(res["reason"], "null_byte_in_zip_path")

        # 4. Secret leak
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as zf:
            zf.writestr("note.md", "seed=swpq1q9z8y7x6w5v")
        res = sim.inspect_swzip_archive_airlock(buf.getvalue())
        self.assertFalse(res["accepted"])
        self.assertIn("secret_leak_blocked", res["reason"])

        # 5. Clean archive accepted
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as zf:
            zf.writestr("clean.md", "# Sovereign Blueprint\nDemo data only.\n")
        res = sim.inspect_swzip_archive_airlock(buf.getvalue())
        self.assertTrue(res["accepted"])


class TestAllModalitiesChaosSimulatorRunner(unittest.TestCase):
    def test_deterministic_reproducibility_and_zero_exceptions_zero_egress(self) -> None:
        r1 = sim.run_all_modalities_chaos_simulation(cases_per_domain=30, seed=424242)
        r2 = sim.run_all_modalities_chaos_simulation(cases_per_domain=30, seed=424242)

        self.assertEqual(r1["domain_count"], 10)
        self.assertEqual(r1["total_cases"], 300)
        self.assertEqual(r1["total_unhandled_exceptions"], 0)
        self.assertEqual(r1["total_cloud_egress_bytes"], 0)
        self.assertEqual([d["domain"] for d in r1["domains"]], list(sim.DOMAIN_ORDER))

        # Strip timing fields and assert exact deterministic parity.
        def strip_timing(rep: dict) -> dict:
            out = dict(rep)
            out.pop("duration_ms", None)
            out["domains"] = [
                {k: v for k, v in d.items() if k != "duration_ms"} for d in rep["domains"]
            ]
            return out

        self.assertEqual(strip_timing(r1), strip_timing(r2))

    def test_strict_fail_closed_all_10_domains_zero_bypasses(self) -> None:
        rep = sim.run_all_modalities_chaos_simulation(cases_per_domain=60, seed=20261214)
        self.assertEqual(rep["overall_status"], "PASS", f"counterexamples: {rep['counterexamples']}")
        self.assertEqual(rep["total_unhandled_exceptions"], 0)
        self.assertEqual(rep["total_bypasses"], 0)
        self.assertEqual(rep["total_invariant_violations"], 0)
        self.assertEqual(rep["total_cloud_egress_bytes"], 0)
        by_name = {d["domain"]: d for d in rep["domains"]}
        for domain_name in sim.DOMAIN_ORDER:
            d = by_name[domain_name]
            self.assertEqual(d["unhandled_exceptions"], 0, f"{domain_name} had exceptions")
            self.assertEqual(d["bypasses"], 0, f"{domain_name} had bypasses: {d['counterexamples']}")
            self.assertEqual(d["cloud_egress_bytes"], 0, f"{domain_name} had non-zero cloud egress")
            self.assertEqual(d["status"], "PASS", f"{domain_name} did not PASS")

    def test_cli_generates_json_md_and_counterexamples_jsonl(self) -> None:
        with tempfile.TemporaryDirectory(prefix="test_chaos_cli_") as tmp:
            tmp_path = pathlib.Path(tmp)
            out_json = tmp_path / "report.json"
            out_md = tmp_path / "report.md"
            out_ce = tmp_path / "counterexamples.jsonl"

            rc = sim.main(
                [
                    "--cases-per-domain",
                    "25",
                    "--seed",
                    "777",
                    "--out-json",
                    str(out_json),
                    "--out-md",
                    str(out_md),
                    "--counterexamples-jsonl",
                    str(out_ce),
                ]
            )
            self.assertEqual(rc, 0)
            self.assertTrue(out_json.is_file())
            self.assertTrue(out_md.is_file())
            self.assertTrue(out_ce.is_file())

            data = json.loads(out_json.read_text(encoding="utf-8"))
            self.assertEqual(data["overall_status"], "PASS")
            self.assertEqual(data["total_cases"], 250)
            self.assertEqual(data["total_unhandled_exceptions"], 0)
            self.assertEqual(data["total_bypasses"], 0)
            self.assertEqual(data["total_cloud_egress_bytes"], 0)

            md_text = out_md.read_text(encoding="utf-8")
            self.assertIn("All-Surface Multi-Modal Random Input Chaos Simulation Report", md_text)
            for dom in sim.DOMAIN_ORDER:
                self.assertIn(dom, md_text)

    def test_invalid_arguments_raise_value_error(self) -> None:
        with self.assertRaises(ValueError):
            sim.run_all_modalities_chaos_simulation(cases_per_domain=0)
        with self.assertRaises(ValueError):
            sim.run_all_modalities_chaos_simulation(cases_per_domain=5, domains=["not_a_domain"])


if __name__ == "__main__":
    unittest.main()
