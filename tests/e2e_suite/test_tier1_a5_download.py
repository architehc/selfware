"""Tier 1 Happy-Path Tests — Area A5: Non-Interactive Auto-Approved Download & Diagnostics (F4)."""

from __future__ import annotations

import os
import shutil
import unittest
from pathlib import Path
from typing import Optional

from tests.e2e_suite.harness import (
    BOOT_CATALOG_SPECS,
    IsolatedEnv,
    cache_verified_gemma_download,
    e2e_meta,
    find_verified_host_gemma,
    make_minimal_gguf_v3,
    run_cli,
    run_verify_batch,
    seed_or_allow_verified_gemma_download,
    sha256_file,
)


def _find_verified_host_gemma() -> Optional[Path]:
    return find_verified_host_gemma()


class TestTier1A5Download(unittest.TestCase):
    @e2e_meta(tier=1, feature="F4", area="A5", milestone="M0_BASELINE", test_id="T1-A5-01")
    def test_guide_disk_and_models_baseline_json(self) -> None:
        with IsolatedEnv("t1_a5_01") as env:
            models_data = run_cli(["guide", "--models", "--json"], env=env).assert_ok().json()
            self.assertEqual(models_data.get("min_free_disk_reserve_mb"), 4096)
            self.assertGreaterEqual(len(models_data.get("models", [])), 5)

            disk_data = run_cli(["guide", "--disk", "--json"], env=env).assert_ok().json()
            self.assertEqual(disk_data.get("min_free_disk_reserve_mb"), 4096)
            self.assertIn("disk_available_mb", disk_data)
            self.assertIn("disk_measured", disk_data)

    @e2e_meta(tier=1, feature="F4", area="A5", milestone="M3", test_id="T1-A5-02")
    def test_models_download_yes_local_cache_or_mock_catalog_server(self) -> None:
        spec = BOOT_CATALOG_SPECS["boot-assistant"]
        with IsolatedEnv("t1_a5_02") as env:
            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            dl_extra_env = seed_or_allow_verified_gemma_download(dl_dir)

            res = run_cli(
                ["models", "download", "gemma", "--yes", "--dir", str(dl_dir), "--json"],
                env=env,
                extra_env=dl_extra_env,
                timeout_s=60.0,
            ).assert_ok()
            cache_verified_gemma_download(dl_dir)
            data = res.json()
            self.assertTrue(data.get("ok"), data)
            target = dl_dir / spec["file_name"]
            self.assertTrue(target.is_file())
            self.assertFalse(target.is_symlink())
            self.assertEqual(target.stat().st_size, spec["size_bytes"])
            self.assertEqual(sha256_file(target), spec["sha256"])

    @e2e_meta(tier=1, feature="F4", area="A5", milestone="M3", test_id="T1-A5-03")
    def test_models_download_json_contains_structured_integrity_fields(self) -> None:
        spec = BOOT_CATALOG_SPECS["boot-assistant"]
        with IsolatedEnv("t1_a5_03") as env:
            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            dl_extra_env = seed_or_allow_verified_gemma_download(dl_dir)

            data = run_cli(
                ["models", "download", "gemma", "--yes", "--dir", str(dl_dir), "--json"],
                env=env,
                extra_env=dl_extra_env,
                timeout_s=60.0,
            ).assert_ok().json()
            cache_verified_gemma_download(dl_dir)
            self.assertTrue(data.get("ok"), data)
            blob = str(data).lower()
            self.assertIn(spec["sha256"], blob)
            self.assertTrue(
                any(k in data for k in ("model_id", "slug", "id")),
                f"Missing model identifier in {data}",
            )
            self.assertTrue(
                any(k in data for k in ("path", "target_path", "file_path")),
                f"Missing path field in {data}",
            )
            self.assertTrue(
                any(k in data for k in ("size_bytes", "bytes", "expected_size_bytes")),
                f"Missing byte size field in {data}",
            )

    @e2e_meta(tier=1, feature="F4", area="A5", milestone="M3", test_id="T1-A5-04")
    def test_models_download_respects_custom_dir_and_sufficient_disk(self) -> None:
        spec = BOOT_CATALOG_SPECS["boot-assistant"]
        with IsolatedEnv("t1_a5_04") as env:
            dl_dir = env.workdir / "custom_models"

            # 1. Live download with --simulate-free-disk-mb (without --dry-run) MUST fail closed
            #    before creating target directories or touching the network.
            sim_live = run_cli(
                [
                    "models",
                    "download",
                    "gemma",
                    "--yes",
                    "--dir",
                    str(dl_dir),
                    "--simulate-free-disk-mb",
                    "20000",
                    "--json",
                ],
                env=env,
            )
            self.assertNotEqual(sim_live.returncode, 0, sim_live.stdout + sim_live.stderr)
            self.assertNotEqual(sim_live.returncode, 2, sim_live.stderr)
            sim_live_data = sim_live.json()
            self.assertIs(sim_live_data.get("ok"), False, sim_live_data)
            self.assertEqual(sim_live_data.get("error_code"), "simulated_inputs_require_dry_run", sim_live_data)
            self.assertIn(
                "simulated_inputs_require_dry_run",
                sim_live_data.get("guardrails_triggered", []),
                sim_live_data,
            )
            self.assertFalse(dl_dir.exists(), "Rejected simulated live download must not create target directory")

            # 2. Explicit --dry-run planning mode allows --simulate-free-disk-mb without mutating disk.
            dry_plan = run_cli(
                [
                    "models",
                    "download",
                    "gemma",
                    "--dry-run",
                    "--dir",
                    str(dl_dir),
                    "--simulate-free-disk-mb",
                    "20000",
                    "--json",
                ],
                env=env,
            ).assert_ok().json()
            self.assertTrue(dry_plan.get("ok"), dry_plan)
            self.assertIs(dry_plan.get("dry_run"), True, dry_plan)
            self.assertEqual(dry_plan.get("action"), "dry_run_plan", dry_plan)
            self.assertIs(dry_plan.get("disk_measured"), False, dry_plan)
            self.assertIs(dry_plan.get("disk_simulated"), True, dry_plan)
            self.assertIs(dry_plan.get("simulated"), True, dry_plan)
            self.assertFalse(dl_dir.exists(), "Dry-run plan must perform zero filesystem mutations")

            # 3. Live download against real measured host disk capacity succeeds into custom --dir.
            dl_dir.mkdir(parents=True, exist_ok=True)
            dl_extra_env = seed_or_allow_verified_gemma_download(dl_dir)

            data = run_cli(
                [
                    "models",
                    "download",
                    "gemma",
                    "--yes",
                    "--dir",
                    str(dl_dir),
                    "--json",
                ],
                env=env,
                extra_env=dl_extra_env,
                timeout_s=60.0,
            ).assert_ok().json()
            cache_verified_gemma_download(dl_dir)
            self.assertTrue(data.get("ok"), data)
            self.assertIs(data.get("disk_measured"), True, data)
            self.assertIs(data.get("disk_simulated"), False, data)
            self.assertIs(data.get("simulated"), False, data)
            self.assertTrue((dl_dir / spec["file_name"]).is_file())

    @e2e_meta(tier=1, feature="F4", area="A5", milestone="M0_BASELINE", test_id="T1-A5-05")
    def test_models_inspect_valid_gguf_header(self) -> None:
        with IsolatedEnv("t1_a5_05") as env:
            gguf = make_minimal_gguf_v3(
                env.workdir / "synthetic_llama.gguf",
                architecture="llama",
                name="e2e-llama-inspect",
                context_length=16384,
                block_count=4,
            )
            data = run_cli(["models", "inspect", str(gguf), "--json"], env=env).assert_ok().json()
            self.assertIn("budgets", data)
            self.assertIn("f16_kv", data["budgets"])
            self.assertEqual(data["budgets"]["f16_kv"]["context_length"], 16384)

    @e2e_meta(tier=1, feature="F4", area="A5", milestone="M4", test_id="T1-A5-06")
    def test_models_download_tool_verify_batch_pass(self) -> None:
        with IsolatedEnv("t1_a5_06") as env:
            dl_dir = env.workdir / "models"
            dl_dir.mkdir(parents=True, exist_ok=True)
            records = [
                {
                    "id": "vb_models_dl",
                    "tool_name": "models_download",
                    "arguments": {"slug": "lfm3", "auto_approve": True, "target_dir": str(dl_dir)},
                    "expect_safe": True,
                }
            ]
            report = run_verify_batch(records, env=env).assert_ok().json()
            self.assertEqual(report.get("passed"), 1)
            self.assertEqual(report.get("failed"), 0)
            r0 = report["results"][0]
            self.assertTrue(r0.get("schema_ok"), r0)
            self.assertTrue(r0.get("safety_ok"), r0)
            self.assertTrue(r0.get("overall_pass"), r0)
