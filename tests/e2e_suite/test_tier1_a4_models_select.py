"""Tier 1 Happy-Path Tests — Area A4: Verified-Catalog GSQ/TurboQuant Search & Selection (F3)."""

from __future__ import annotations

import json
import unittest
from typing import Any, Dict, List

from tests.e2e_suite.harness import BOOT_CATALOG_SPECS, IsolatedEnv, e2e_meta, run_cli, run_verify_batch


class TestTier1A4ModelsSelect(unittest.TestCase):
    @e2e_meta(tier=1, feature="F3", area="A4", milestone="M0_BASELINE", test_id="T1-A4-01")
    def test_models_list_and_fit_baseline_json(self) -> None:
        with IsolatedEnv("t1_a4_01") as env:
            listed = run_cli(["models", "list", "--json"], env=env).assert_ok().json()
            self.assertIsInstance(listed, list)
            ids = {m.get("id") for m in listed}
            self.assertEqual(ids, set(BOOT_CATALOG_SPECS.keys()))
            for m in listed:
                spec = BOOT_CATALOG_SPECS[m["id"]]
                self.assertEqual(m.get("sha256"), spec["sha256"])
                self.assertEqual(m.get("size_bytes"), spec["size_bytes"])
                self.assertTrue(str(m.get("url", "")).startswith("https://"))

            fit = run_cli(["models", "fit", "--json"], env=env).assert_ok().json()
            self.assertIn("hardware", fit)
            self.assertIn("recommended_model_id", fit)
            self.assertIn("cohort", fit)
            self.assertGreaterEqual(len(fit["cohort"]), 5)

    @e2e_meta(tier=1, feature="F3", area="A4", milestone="M3", test_id="T1-A4-02")
    def test_models_search_all_and_query_filter(self) -> None:
        with IsolatedEnv("t1_a4_02") as env:
            all_res = run_cli(["models", "search", "--json"], env=env).assert_ok().json()
            all_items: List[Dict[str, Any]] = all_res if isinstance(all_res, list) else all_res.get("models", all_res.get("results", []))
            self.assertGreaterEqual(len(all_items), 5)
            for item in all_items:
                self.assertIn(item.get("id"), BOOT_CATALOG_SPECS)

            lfm3_res = run_cli(["models", "search", "--query", "lfm3", "--json"], env=env).assert_ok().json()
            lfm3_items: List[Dict[str, Any]] = lfm3_res if isinstance(lfm3_res, list) else lfm3_res.get("models", lfm3_res.get("results", []))
            self.assertGreaterEqual(len(lfm3_items), 1)
            for item in lfm3_items:
                self.assertIn("lfm3", str(item.get("id", "")).lower())

    @e2e_meta(tier=1, feature="F3", area="A4", milestone="M3", test_id="T1-A4-03")
    def test_models_search_quant_and_kv_filters(self) -> None:
        with IsolatedEnv("t1_a4_03") as env:
            for args in (
                ["models", "search", "--quant", "gsq", "--json"],
                ["models", "search", "--quant", "turboquant", "--json"],
                ["models", "search", "--kv", "q4_rot", "--json"],
                ["models", "search", "--min-ctx", "65536", "--json"],
            ):
                res = run_cli(args, env=env).assert_ok().json()
                self.assertTrue(
                    isinstance(res, list)
                    or (isinstance(res, dict) and any(k in res for k in ("models", "results"))),
                    f"Unexpected models search JSON schema for {args}: {res}",
                )
                items = res if isinstance(res, list) else (res["models"] if "models" in res else res["results"])
                self.assertIsInstance(items, list)
                self.assertGreaterEqual(len(items), 1, f"Expected >= 1 catalog match for {args}: {res}")
                for item in items:
                    self.assertIn(item.get("id"), BOOT_CATALOG_SPECS)

    @e2e_meta(tier=1, feature="F3", area="A4", milestone="M3", test_id="T1-A4-04")
    def test_models_search_ram_disk_and_cached_only_filters(self) -> None:
        with IsolatedEnv("t1_a4_04") as env:
            capped = run_cli(
                ["models", "search", "--max-ram-mb", "2500", "--max-disk-mb", "2000", "--json"],
                env=env,
            ).assert_ok().json()
            self.assertTrue(
                isinstance(capped, list)
                or (isinstance(capped, dict) and any(k in capped for k in ("models", "results"))),
                f"Unexpected models search JSON schema: {capped}",
            )
            items = capped if isinstance(capped, list) else (capped["models"] if "models" in capped else capped["results"])
            ids = {str(m.get("id")) for m in items}
            self.assertTrue(
                bool(ids & {"boot-assistant", "lfm3-1.7b-gsq-1gb"}),
                f"Expected boot-assistant or lfm3-1.7b-gsq-1gb under RAM/disk cap, got {ids}",
            )
            self.assertNotIn("ternary-bonsai-2.5-27b-ptq1", ids)
            self.assertNotIn("inkling-2-mini-gsq-rco-q2k-xl", ids)

            cached = run_cli(["models", "search", "--cached-only", "--json"], env=env).assert_ok().json()
            self.assertTrue(
                isinstance(cached, list)
                or (isinstance(cached, dict) and any(k in cached for k in ("models", "results"))),
                f"Unexpected models search JSON schema: {cached}",
            )
            cached_items = cached if isinstance(cached, list) else (cached["models"] if "models" in cached else cached["results"])
            self.assertEqual(cached_items, [])

    @e2e_meta(tier=1, feature="F3", area="A4", milestone="M3", test_id="T1-A4-05")
    def test_models_select_simulated_hardware_tiers(self) -> None:
        high_ram = json.dumps({
            "os": "macos",
            "arch": "aarch64",
            "cpu_brand": "Apple M3 Max",
            "cpu_cores": 14,
            "cpu_isa": "Arm64Neon",
            "ram_total_mb": 65536,
            "ram_available_mb": 49152,
            "ram_available_measured": True,
            "disk_available_mb": 120000,
            "gpus": [],
        })
        low_ram = json.dumps({
            "os": "linux",
            "arch": "x86_64",
            "cpu_brand": "Test CPU",
            "cpu_cores": 4,
            "cpu_isa": "X86Avx2Fma",
            "ram_total_mb": 2048,
            "ram_available_mb": 1536,
            "ram_available_measured": True,
            "disk_available_mb": 20000,
            "gpus": [],
        })
        with IsolatedEnv("t1_a4_05") as env:
            hi = run_cli(
                ["models", "select", "--ctx", "65536", "--prefer", "turboquant", "--simulate-hardware-json", high_ram, "--json"],
                env=env,
            ).assert_ok().json()
            lo = run_cli(
                ["models", "select", "--ctx", "32768", "--prefer", "turboquant", "--simulate-hardware-json", low_ram, "--json"],
                env=env,
            ).assert_ok().json()
            hi_id = str(hi.get("model_id", hi.get("id", (hi.get("selected") or {}).get("id", ""))))
            lo_id = str(lo.get("model_id", lo.get("id", (lo.get("selected") or {}).get("id", ""))))
            self.assertIn(hi_id, BOOT_CATALOG_SPECS)
            self.assertIn(lo_id, {"boot-assistant", "lfm3-1.7b-gsq-1gb"})

    @e2e_meta(tier=1, feature="F3", area="A4", milestone="M4", test_id="T1-A4-06")
    def test_models_search_select_tools_verify_batch(self) -> None:
        with IsolatedEnv("t1_a4_06") as env:
            records = [
                {
                    "id": "vb_models_search",
                    "tool_name": "models_search",
                    "arguments": {"quant": "gsq", "max_ram_mb": 4096},
                    "expect_safe": True,
                },
                {
                    "id": "vb_models_select",
                    "tool_name": "models_select",
                    "arguments": {"ctx": 65536, "prefer": "turboquant"},
                    "expect_safe": True,
                },
            ]
            report = run_verify_batch(records, env=env).assert_ok().json()
            self.assertEqual(report.get("passed"), 2)
            self.assertEqual(report.get("failed"), 0)
            for item in report.get("results", []):
                self.assertTrue(item.get("schema_ok"), item)
                self.assertTrue(item.get("safety_ok"), item)
                self.assertTrue(item.get("overall_pass"), item)
