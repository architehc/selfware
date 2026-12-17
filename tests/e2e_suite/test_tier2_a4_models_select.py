"""Tier 2 Boundary, Negative & Guardrail Tests — Area A4: Verified-Catalog GSQ/TurboQuant Search & Selection (F3)."""

from __future__ import annotations

import json
import unittest

from tests.e2e_suite.harness import IsolatedEnv, e2e_meta, run_cli


class TestTier2A4ModelsSelect(unittest.TestCase):
    @e2e_meta(tier=2, feature="F3", area="A4", milestone="M3", test_id="T2-A4-01")
    def test_models_select_rejects_arbitrary_external_url(self) -> None:
        with IsolatedEnv("t2_a4_01") as env:
            res = run_cli(
                ["models", "select", "--source", "https://huggingface.co/evil/arbitrary-model.gguf", "--json"],
                env=env,
            )
            self.assertNotEqual(res.returncode, 2, f"models select subcommand missing: {res.stderr}")
            if res.returncode == 0:
                data = res.json()
                self.assertIs(data.get("ok"), False, f"External URL must be refused: {data}")
                self.assertTrue(
                    any(bool(data.get(k)) for k in ("guardrails_triggered", "error", "message", "remediation")),
                    f"Expected diagnostic field on refusal: {data}",
                )
            else:
                self.assertIn("catalog", (res.stdout + res.stderr).lower())

    @e2e_meta(tier=2, feature="F3", area="A4", milestone="M3", test_id="T2-A4-02")
    def test_models_select_rejects_unknown_model_id(self) -> None:
        with IsolatedEnv("t2_a4_02") as env:
            res = run_cli(
                ["models", "select", "--source", "unverified-llama3-8b-q4", "--json"],
                env=env,
            )
            self.assertNotEqual(res.returncode, 2, f"models select subcommand missing: {res.stderr}")
            if res.returncode == 0:
                data = res.json()
                self.assertIs(data.get("ok"), False, f"Unknown model id must be refused: {data}")
                self.assertTrue(
                    any(bool(data.get(k)) for k in ("guardrails_triggered", "error", "message", "remediation")),
                    f"Expected diagnostic field on refusal: {data}",
                )

    @e2e_meta(tier=2, feature="F3", area="A4", milestone="M3", test_id="T2-A4-03")
    def test_models_select_fails_honestly_on_unmeasured_or_insufficient_ram(self) -> None:
        tiny_ram = json.dumps({
            "os": "linux",
            "arch": "x86_64",
            "cpu_brand": "x",
            "cpu_cores": 2,
            "cpu_isa": "Scalar",
            "ram_total_mb": 256,
            "ram_available_mb": 128,
            "ram_available_measured": True,
            "disk_available_mb": 20000,
            "gpus": [],
        })
        unmeasured_ram = json.dumps({
            "os": "linux",
            "arch": "x86_64",
            "cpu_brand": "x",
            "cpu_cores": 2,
            "cpu_isa": "Scalar",
            "ram_total_mb": 65536,
            "ram_available_mb": 48000,
            "ram_available_measured": False,
            "disk_available_mb": 20000,
            "gpus": [],
        })
        with IsolatedEnv("t2_a4_03") as env:
            for hw in (tiny_ram, unmeasured_ram):
                res = run_cli(["models", "select", "--simulate-hardware-json", hw, "--json"], env=env)
                self.assertNotEqual(res.returncode, 2, f"models select subcommand missing: {res.stderr}")
                if res.returncode == 0:
                    data = res.json()
                    self.assertTrue(
                        data.get("feasible") is False or data.get("ok") is False,
                        f"Tiny/unmeasured RAM must explicitly report feasible=False or ok=False: {data}",
                    )
                    self.assertTrue(
                        any(
                            bool(data.get(k))
                            for k in (
                                "guardrails_triggered",
                                "error",
                                "message",
                                "reason",
                                "rationale",
                                "remediation",
                                "status",
                            )
                        ),
                        f"Tiny/unmeasured RAM must include a non-empty diagnostic/reason/error field: {data}",
                    )

    @e2e_meta(tier=2, feature="F3", area="A4", milestone="M3", test_id="T2-A4-04")
    def test_models_search_invalid_quant_or_kv_enum(self) -> None:
        with IsolatedEnv("t2_a4_04") as env:
            # First ensure `models search` subcommand actually exists
            help_res = run_cli(["models", "search", "--help"], env=env)
            self.assertEqual(help_res.returncode, 0, f"models search subcommand missing: {help_res.stderr}")

            bad_q = run_cli(["models", "search", "--quant", "bogus_quant"], env=env)
            self.assertEqual(bad_q.returncode, 2)
            bad_kv = run_cli(["models", "search", "--kv", "fp4_unverified"], env=env)
            self.assertEqual(bad_kv.returncode, 2)

    @e2e_meta(tier=2, feature="F3", area="A4", milestone="M3", test_id="T2-A4-05")
    def test_models_search_impossible_constraints_returns_empty(self) -> None:
        with IsolatedEnv("t2_a4_05") as env:
            res = run_cli(
                ["models", "search", "--max-ram-mb", "10", "--min-ctx", "1000000", "--json"],
                env=env,
            ).assert_ok().json()
            self.assertTrue(
                isinstance(res, list)
                or (isinstance(res, dict) and any(k in res for k in ("models", "results"))),
                f"Unexpected models search JSON schema: {res}",
            )
            items = res if isinstance(res, list) else (res["models"] if "models" in res else res["results"])
            self.assertEqual(items, [])

    @e2e_meta(tier=2, feature="F3", area="A4", milestone="M0_BASELINE", test_id="T2-A4-06")
    def test_models_inspect_missing_or_corrupt_gguf_fails_cleanly(self) -> None:
        with IsolatedEnv("t2_a4_06") as env:
            missing = run_cli(["models", "inspect", str(env.workdir / "nonexistent.gguf"), "--json"], env=env)
            self.assertNotEqual(missing.returncode, 0)

            corrupt = env.workdir / "corrupt.gguf"
            corrupt.write_bytes(b"NOT_A_GGUF_FILE!")
            bad = run_cli(["models", "inspect", str(corrupt), "--json"], env=env)
            self.assertNotEqual(bad.returncode, 0)
            self.assertNotIn("panicked at", bad.stderr.lower())
