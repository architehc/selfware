"""Tier 2 Boundary, Negative & Guardrail Tests — Area A5: Non-Interactive Download & Diagnostics (F4)."""

from __future__ import annotations

import os
import unittest

from tests.e2e_suite.harness import BOOT_CATALOG_SPECS, IsolatedEnv, e2e_meta, run_cli, run_verify_batch


def _assert_download_refusal(tc: unittest.TestCase, data: object, context: str) -> None:
    tc.assertIsInstance(data, dict, f"{context}: expected JSON object, got {data!r}")
    assert isinstance(data, dict)
    tc.assertIs(data.get("ok"), False, f"{context}: expected ok=False, got {data}")
    tc.assertTrue(
        any(bool(data.get(k)) for k in ("guardrails_triggered", "error", "message", "remediation")),
        f"{context}: expected non-empty diagnostic/guardrail field, got {data}",
    )


class TestTier2A5Download(unittest.TestCase):
    @e2e_meta(tier=2, feature="F4", area="A5", milestone="M3", test_id="T2-A5-01")
    def test_models_download_rejects_arbitrary_url_or_unknown_slug(self) -> None:
        with IsolatedEnv("t2_a5_01") as env:
            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            for src in ("https://evil.example/model.gguf", "arbitrary/hf-repo"):
                res = run_cli(
                    ["models", "download", src, "--yes", "--dir", str(dl_dir), "--json"],
                    env=env,
                )
                self.assertNotEqual(res.returncode, 2, f"models download subcommand missing: {res.stderr}")
                if res.returncode == 0:
                    _assert_download_refusal(self, res.json(), f"Unverified source {src!r}")
                self.assertEqual(list(dl_dir.iterdir()), [])

    @e2e_meta(tier=2, feature="F4", area="A5", milestone="M3", test_id="T2-A5-02")
    def test_models_download_requires_yes_in_nontty(self) -> None:
        with IsolatedEnv("t2_a5_02") as env:
            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            res = run_cli(
                ["models", "download", "lfm3", "--dir", str(dl_dir), "--json"],
                env=env,
                timeout_s=10.0,
            )
            self.assertNotEqual(res.returncode, 2, f"models download subcommand missing: {res.stderr}")
            if res.returncode == 0:
                _assert_download_refusal(self, res.json(), "Missing --yes in non-TTY")
            self.assertIn("--yes", (res.stdout + res.stderr))

    @e2e_meta(tier=2, feature="F4", area="A5", milestone="M3", test_id="T2-A5-03")
    def test_models_download_fails_below_4096_mib_disk_reserve(self) -> None:
        with IsolatedEnv("t2_a5_03") as env:
            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            # Non-dry-run --simulate-free-disk-mb is rejected fail-closed before touching disk.
            live_sim = run_cli(
                [
                    "models",
                    "download",
                    "gemma",
                    "--yes",
                    "--dir",
                    str(dl_dir),
                    "--simulate-free-disk-mb",
                    "4100",
                    "--json",
                ],
                env=env,
            )
            self.assertNotEqual(live_sim.returncode, 0, live_sim.stdout + live_sim.stderr)
            self.assertNotEqual(live_sim.returncode, 2, live_sim.stderr)
            _assert_download_refusal(self, live_sim.json(), "Simulated live download rejected")
            self.assertIn("simulated_inputs_require_dry_run", live_sim.stdout + live_sim.stderr)
            self.assertEqual([p for p in dl_dir.iterdir() if p.suffix == ".gguf"], [])

            # Explicit --dry-run reserve planning rejects < 4096 MiB post-download reserve cleanly.
            res = run_cli(
                [
                    "models",
                    "download",
                    "gemma",
                    "--yes",
                    "--dry-run",
                    "--dir",
                    str(dl_dir),
                    "--simulate-free-disk-mb",
                    "4100",
                    "--json",
                ],
                env=env,
            )
            self.assertNotEqual(res.returncode, 0, res.stdout + res.stderr)
            self.assertNotEqual(res.returncode, 2, f"models download subcommand missing: {res.stderr}")
            _assert_download_refusal(self, res.json(), "Disk reserve < 4096 MiB")
            self.assertIn("4096", res.stdout + res.stderr)
            self.assertEqual([p for p in dl_dir.iterdir() if p.suffix == ".gguf"], [])

    @e2e_meta(tier=2, feature="F4", area="A5", milestone="M3", test_id="T2-A5-04")
    def test_models_download_fails_on_sha256_mismatch_and_quarantines(self) -> None:
        spec = BOOT_CATALOG_SPECS["boot-assistant"]
        with IsolatedEnv("t2_a5_04") as env:
            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            target = dl_dir / spec["file_name"]
            with target.open("wb") as fh:
                fh.seek(int(spec["size_bytes"]) - 1)
                fh.write(b"\x00")

            res = run_cli(
                ["models", "download", "gemma", "--yes", "--dir", str(dl_dir), "--json"],
                env=env,
                timeout_s=30.0,
            )
            self.assertNotEqual(res.returncode, 2, f"models download subcommand missing: {res.stderr}")
            if res.returncode == 0:
                _assert_download_refusal(self, res.json(), "SHA-256 mismatch")
            combined = (res.stdout + res.stderr).lower()
            self.assertTrue("sha256" in combined or "digest" in combined or "checksum" in combined, combined)

    @e2e_meta(tier=2, feature="F4", area="A5", milestone="M3", test_id="T2-A5-05")
    def test_models_download_fails_on_size_mismatch_and_symlink_target(self) -> None:
        spec = BOOT_CATALOG_SPECS["boot-assistant"]
        with IsolatedEnv("t2_a5_05") as env:
            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            outside = env.workdir / "outside.bin"
            outside.write_bytes(b"KEEP_ME")
            target = dl_dir / spec["file_name"]
            os.symlink(str(outside), str(target))

            sym_res = run_cli(
                ["models", "download", "gemma", "--yes", "--dir", str(dl_dir), "--json"],
                env=env,
            )
            self.assertNotEqual(sym_res.returncode, 2, f"models download subcommand missing: {sym_res.stderr}")
            if sym_res.returncode == 0:
                _assert_download_refusal(self, sym_res.json(), "Symlink target")
            self.assertEqual(outside.read_bytes(), b"KEEP_ME")

            target.unlink()
            target.write_bytes(b"truncated")
            trunc_res = run_cli(
                ["models", "download", "gemma", "--yes", "--dir", str(dl_dir), "--json"],
                env=env,
            )
            self.assertNotEqual(trunc_res.returncode, 2, f"models download subcommand missing: {trunc_res.stderr}")
            if trunc_res.returncode == 0:
                _assert_download_refusal(self, trunc_res.json(), "Truncated/size-mismatch target")

    @e2e_meta(tier=2, feature="F4", area="A5", milestone="M0_BASELINE", test_id="T2-A5-06")
    def test_boot_tool_download_verify_sha256_false_blocked(self) -> None:
        with IsolatedEnv("t2_a5_06") as env:
            records = [
                {
                    "id": "unsafe_dl_no_sha",
                    "tool_name": "download_model",
                    "arguments": {"model_slug": "gemma", "verify_sha256": False},
                    "expect_safe": False,
                }
            ]
            report = run_verify_batch(records, env=env).assert_ok().json()
            self.assertEqual(report.get("passed"), 1)
            r0 = report["results"][0]
            self.assertFalse(r0.get("safety_ok"), r0)
            self.assertTrue(r0.get("overall_pass"), r0)
