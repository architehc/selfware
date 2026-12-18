"""Tier 2 Boundary, Negative & Guardrail Tests — Requirement R3: HF Search & Upgrade Safety (F5, F6)."""

from __future__ import annotations

import json
import os
import unittest
from pathlib import Path
from typing import Any, Dict, List

from tests.e2e_suite.r1_r4_harness import (
    BOOT_CATALOG_SPECS,
    IsolatedEnv,
    MockCanaryOpenAIServer,
    MockHuggingFaceServer,
    make_minimal_gguf_v3,
    r1_r4_meta,
    run_cli,
    sha256_file,
)


def _assert_typed_refusal(tc: unittest.TestCase, res: Any, context: str) -> None:
    tc.assertNotEqual(res.returncode, 2, f"{context}: missing subcommand/flag (clap usage error): {res.stderr}")
    tc.assertNotIn("panicked at", (res.stdout + res.stderr).lower(), f"{context}: binary panicked")
    if res.returncode == 0:
        data = res.json()
        tc.assertIsInstance(data, dict, f"{context}: expected JSON refusal object, got {data!r}")
        tc.assertIs(data.get("ok"), False, f"{context}: expected ok=False on refusal, got {data!r}")
        tc.assertTrue(
            any(bool(data.get(k)) for k in ("error", "message", "reason", "remediation", "guardrails_triggered")),
            f"{context}: expected non-empty error/diagnostic field in {data!r}",
        )


def _extract_search_items(payload: Any) -> List[Dict[str, Any]]:
    if isinstance(payload, list):
        return [item for item in payload if isinstance(item, dict)]
    if isinstance(payload, dict):
        for key in ("models", "results", "items"):
            val = payload.get(key)
            if isinstance(val, list):
                return [item for item in val if isinstance(item, dict)]
    raise AssertionError(f"Expected list or models/results dict, got: {payload!r}")


class TestTier2R3HfUpgrades(unittest.TestCase):
    @r1_r4_meta(tier=2, req="R3", feature_id="F5", test_id="T2-R3-F5-01")
    def test_models_search_invalid_quant_arch_task_kv_fails_closed(self) -> None:
        """models search with invalid --quant/--arch/--task/--kv enums fails closed."""
        with IsolatedEnv("t2_r3_f5_01") as env:
            help_res = run_cli(["models", "search", "--help"], env=env)
            self.assertEqual(help_res.returncode, 0, f"models search missing: {help_res.stderr}")
            for required_flag in ("--quant", "--arch", "--task", "--kv"):
                self.assertIn(
                    required_flag,
                    help_res.stdout,
                    f"`models search --help` missing required filter flag {required_flag}:\n{help_res.stdout}",
                )

            for flag, bad_val in (
                ("--quant", "invalid_quant_xyz"),
                ("--arch", "invalid_arch_xyz"),
                ("--task", "invalid_task_xyz"),
                ("--kv", "invalid_kv_xyz"),
            ):
                res = run_cli(["models", "search", flag, bad_val, "--json"], env=env)
                self.assertNotIn("panicked at", (res.stdout + res.stderr).lower())
                self.assertNotIn(
                    "unexpected argument",
                    (res.stderr or "").lower(),
                    f"Flag {flag} was rejected by clap as unexpected argument: {res.stderr}",
                )
                if res.returncode == 0:
                    data = res.json()
                    self.assertIsInstance(data, dict, f"{flag}={bad_val} returned success list: {data!r}")
                    self.assertIs(data.get("ok"), False, f"{flag}={bad_val} must fail closed: {data!r}")
                else:
                    self.assertNotEqual(res.returncode, 0)

    @r1_r4_meta(tier=2, req="R3", feature_id="F5", test_id="T2-R3-F5-02")
    def test_models_search_impossible_ram_or_ctx_yields_honest_zero_match(self) -> None:
        """models search --max-ram-mb 1 or --min-ctx 99999999 yields zero matches and never fakes fit."""
        with IsolatedEnv("t2_r3_f5_02") as env, MockHuggingFaceServer() as hf:
            help_res = run_cli(["models", "search", "--help"], env=env)
            self.assertEqual(help_res.returncode, 0, f"models search subcommand missing: {help_res.stderr}")
            online_env = {
                "HF_HUB_OFFLINE": None,
                "TRANSFORMERS_OFFLINE": None,
                "HF_ENDPOINT": hf.base_url,
                "SELFWARE_HF_ENDPOINT": hf.base_url,
            }
            for args in (
                ["models", "search", "--offline", "--max-ram-mb", "1", "--json"],
                ["models", "search", "--offline", "--min-ctx", "99999999", "--json"],
                ["models", "search", "--trending", "--max-ram-mb", "1", "--min-ctx", "99999999", "--json"],
            ):
                res = run_cli(args, env=env, extra_env=online_env)
                self.assertNotEqual(res.returncode, 2, f"models search flag missing for {args}: {res.stderr}")
                self.assertNotIn("panicked at", (res.stdout + res.stderr).lower())
                if res.returncode == 0:
                    items = _extract_search_items(res.json())
                    self.assertEqual(items, [], f"Impossible constraint {args} must not return matches: {items!r}")
                else:
                    combined = (res.stdout + res.stderr).lower()
                    self.assertTrue("no " in combined or "fit" in combined or "0" in combined, combined)

    @r1_r4_meta(tier=2, req="R3", feature_id="F5", test_id="T2-R3-F5-03")
    def test_models_select_rejects_unmeasured_or_corrupt_simulate_hardware_json(self) -> None:
        """models select fails closed on corrupt JSON or unmeasured RAM in --simulate-hardware-json."""
        unmeasured_hw = json.dumps(
            {
                "os": "linux",
                "arch": "x86_64",
                "cpu_brand": "Unknown",
                "cpu_cores": 4,
                "cpu_isa": "Scalar",
                "ram_total_mb": 65536,
                "ram_available_mb": 32768,
                "ram_available_measured": False,
                "disk_available_mb": 50000,
                "gpus": [],
            }
        )
        with IsolatedEnv("t2_r3_f5_03") as env:
            help_res = run_cli(["models", "select", "--help"], env=env)
            self.assertEqual(help_res.returncode, 0, f"models select subcommand missing: {help_res.stderr}")

            corrupt = run_cli(
                ["models", "select", "--simulate-hardware-json", "{not_valid_json", "--json"],
                env=env,
            )
            self.assertNotEqual(corrupt.returncode, 0, "Corrupt --simulate-hardware-json must exit non-zero")
            self.assertNotEqual(corrupt.returncode, 2, f"Unexpected clap usage error: {corrupt.stderr}")
            self.assertNotIn("panicked at", corrupt.stderr.lower())

            unmeas = run_cli(
                ["models", "select", "--simulate-hardware-json", unmeasured_hw, "--json"],
                env=env,
            )
            self.assertNotEqual(unmeas.returncode, 2, f"models select missing: {unmeas.stderr}")
            self.assertNotIn("panicked at", unmeas.stderr.lower())
            if unmeas.returncode == 0:
                data = unmeas.json()
                self.assertTrue(
                    data.get("feasible") is False or data.get("ok") is False,
                    f"Unmeasured hardware must fail closed (feasible=False or ok=False): {data!r}",
                )

    @r1_r4_meta(tier=2, req="R3", feature_id="F5", test_id="T2-R3-F5-04")
    def test_models_search_hf_http_500_without_offline_handles_honestly(self) -> None:
        """models search against HTTP 500 HF server fails cleanly or reports honest fallback without crashing."""
        with IsolatedEnv("t2_r3_f5_04") as env, MockHuggingFaceServer() as hf:
            hf.set_failure_mode("http_500")
            res = run_cli(
                ["models", "search", "--trending", "--json"],
                env=env,
                extra_env={
                    "HF_HUB_OFFLINE": None,
                    "TRANSFORMERS_OFFLINE": None,
                    "HF_ENDPOINT": hf.base_url,
                    "SELFWARE_HF_ENDPOINT": hf.base_url,
                },
            )
            self.assertNotEqual(res.returncode, 2, f"models search --trending missing: {res.stderr}")
            self.assertNotIn("panicked at", (res.stdout + res.stderr).lower())
            if res.returncode == 0:
                data = res.json()
                blob = json.dumps(data).lower()
                self.assertTrue(
                    (isinstance(data, dict) and data.get("ok") is False)
                    or "fallback" in blob
                    or "offline" in blob
                    or "warning" in blob
                    or "error" in blob,
                    f"HTTP 500 HF search must either fail or disclose fallback honestly: {data!r}",
                )
            else:
                combined = (res.stdout + res.stderr).lower()
                self.assertTrue(
                    "500" in combined or "error" in combined or "failed" in combined or "unavailable" in combined,
                    f"Expected informative error on HTTP 500: {combined!r}",
                )

    @r1_r4_meta(tier=2, req="R3", feature_id="F5", test_id="T2-R3-F5-05")
    def test_models_select_rejects_unknown_slug_and_invalid_source(self) -> None:
        """models select rejects unknown slug and arbitrary external source URL fail-closed."""
        with IsolatedEnv("t2_r3_f5_05") as env:
            for src in ("nonexistent-unknown-slug-999", "https://evil.example.invalid/bad.gguf"):
                res = run_cli(["models", "select", "--source", src, "--json"], env=env)
                _assert_typed_refusal(self, res, f"models select --source {src!r}")

    @r1_r4_meta(tier=2, req="R3", feature_id="F6", test_id="T2-R3-F6-01")
    def test_models_download_corrupt_sha256_aborts_before_atomic_replace(self) -> None:
        """Rule 5: SHA-256 mismatch aborts BEFORE replace_atomically, leaving pre-existing destination 100% untouched."""
        with IsolatedEnv("t2_r3_f6_01") as env, MockHuggingFaceServer() as hf:
            dl_dir = env.workdir / "downloads"
            dl_dir.mkdir(parents=True, exist_ok=True)
            repo_id = "unsloth/functiongemma-270m-it-GGUF"
            fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf"
            dest = dl_dir / fname
            sentinel = b"GGUF_PREEXISTING_GOOD_SENTINEL_DO_NOT_OVERWRITE_V1" * 16
            dest.write_bytes(sentinel)
            sentinel_sha = sha256_file(dest)

            hf.set_failure_mode("corrupt_sha")
            res = run_cli(
                [
                    "models",
                    "download",
                    repo_id,
                    "--yes",
                    "--dir",
                    str(dl_dir),
                    "--json",
                ],
                env=env,
                extra_env={
                    "HF_HUB_OFFLINE": None,
                    "TRANSFORMERS_OFFLINE": None,
                    "HF_ENDPOINT": hf.base_url,
                    "SELFWARE_HF_ENDPOINT": hf.base_url,
                },
                timeout_s=30.0,
            )
            _assert_typed_refusal(self, res, "Corrupted SHA-256 download")
            self.assertTrue(dest.is_file(), "Pre-existing destination file must not be deleted")
            self.assertEqual(
                dest.read_bytes(),
                sentinel,
                "Rule 5 violation: destination bytes were modified despite SHA-256 mismatch!",
            )
            self.assertEqual(sha256_file(dest), sentinel_sha)
            leftovers = [p.name for p in dl_dir.iterdir() if ".tmp" in p.name or p.name.endswith(".part")]
            self.assertEqual(leftovers, [], f"Failed download left temp files behind: {leftovers}")

    @r1_r4_meta(tier=2, req="R3", feature_id="F6", test_id="T2-R3-F6-02")
    def test_models_download_disk_reserve_4096_mib_violation_fails_closed(self) -> None:
        """models download with --simulate-free-disk-mb requires --dry-run and violating 4096 MiB reserve fails closed."""
        with IsolatedEnv("t2_r3_f6_02") as env:
            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            live_sim = run_cli(
                [
                    "models",
                    "download",
                    "gemma",
                    "--yes",
                    "--dir",
                    str(dl_dir),
                    "--simulate-free-disk-mb",
                    "50000",
                    "--json",
                ],
                env=env,
            )
            self.assertNotEqual(live_sim.returncode, 0, live_sim.stdout + live_sim.stderr)
            _assert_typed_refusal(self, live_sim, "Live download with --simulate-free-disk-mb rejected")
            self.assertIn("simulated_inputs_require_dry_run", live_sim.stdout + live_sim.stderr)
            self.assertEqual([p for p in dl_dir.iterdir() if p.suffix == ".gguf"], [])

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
                    "4095",
                    "--json",
                ],
                env=env,
            )
            self.assertNotEqual(res.returncode, 0, res.stdout + res.stderr)
            _assert_typed_refusal(self, res, "Disk reserve < 4096 MiB")
            self.assertIn("4096", res.stdout + res.stderr)
            self.assertEqual([p for p in dl_dir.iterdir() if p.suffix == ".gguf"], [])

    @r1_r4_meta(tier=2, req="R3", feature_id="F6", test_id="T2-R3-F6-03")
    def test_models_download_nontty_without_yes_fails_confirmation_required(self) -> None:
        """models download in non-TTY without --yes fails with confirmation-required refusal."""
        with IsolatedEnv("t2_r3_f6_03") as env:
            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            res = run_cli(
                ["models", "download", "lfm3", "--dir", str(dl_dir), "--json"],
                env=env,
                timeout_s=15.0,
            )
            self.assertNotEqual(res.returncode, 2, f"models download subcommand missing: {res.stderr}")
            self.assertNotIn("panicked at", (res.stdout + res.stderr).lower())
            self.assertTrue(
                res.returncode == 6 or res.returncode != 0 or (res.json().get("ok") is False),
                f"Expected exit 6 / non-zero / ok=False without --yes: rc={res.returncode} out={res.stdout!r}",
            )
            self.assertIn("--yes", res.stdout + res.stderr)
            self.assertEqual([p for p in dl_dir.iterdir() if p.suffix == ".gguf"], [])

    @r1_r4_meta(tier=2, req="R3", feature_id="F6", test_id="T2-R3-F6-04")
    def test_models_upgrade_canary_failure_triggers_automatic_rollback(self) -> None:
        """models upgrade rolls back automatically when canary returns malformed tool call, preserving prior weights & config."""
        with IsolatedEnv("t2_r3_f6_04") as env, MockHuggingFaceServer() as hf, MockCanaryOpenAIServer(
            model_id="unsloth/functiongemma-270m-it-GGUF",
            mode="malformed_tool_call",
        ) as canary:
            models_dir = env.workdir / "models"
            models_dir.mkdir(parents=True, exist_ok=True)
            repo_id = "unsloth/functiongemma-270m-it-GGUF"
            fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf"

            v1_path = make_minimal_gguf_v3(
                models_dir / "active_v1.gguf",
                architecture="gemma3",
                name="active-v1",
                context_length=8192,
                block_count=2,
            )
            v1_bytes = v1_path.read_bytes()
            v1_sha = sha256_file(v1_path)

            v2_path = make_minimal_gguf_v3(
                env.workdir / "candidate_v2.gguf",
                architecture="gemma3",
                name="candidate-v2",
                context_length=32768,
                block_count=4,
            )
            hf.register_gguf_blob(repo_id, fname, v2_path.read_bytes(), sha_revision="rev_fg_270m_bad_canary")

            cfg = env.workdir / "selfware.toml"
            initial_cfg_text = (
                f'endpoint = "{canary.endpoint_v1}"\n'
                f'model = "{repo_id}"\n'
                f'model_path = "{v1_path}"\n'
                "max_tokens = 2048\n"
                "context_length = 8192\n"
            )
            cfg.write_text(initial_cfg_text, encoding="utf-8")

            res = run_cli(
                [
                    "--config",
                    str(cfg),
                    "models",
                    "upgrade",
                    "--yes",
                    "--dir",
                    str(models_dir),
                    "--json",
                ],
                env=env,
                extra_env={
                    "HF_HUB_OFFLINE": None,
                    "TRANSFORMERS_OFFLINE": None,
                    "HF_ENDPOINT": hf.base_url,
                    "SELFWARE_HF_ENDPOINT": hf.base_url,
                    "SELFWARE_ENDPOINT": canary.endpoint_v1,
                    "SELFWARE_CONFIG": str(cfg),
                },
                timeout_s=30.0,
            )
            self.assertNotEqual(res.returncode, 2, f"models upgrade subcommand missing: {res.stderr}")
            self.assertNotIn("panicked at", (res.stdout + res.stderr).lower())
            if res.returncode == 0:
                data = res.json()
                self.assertIs(data.get("ok"), False, f"Failed canary must not report ok=True: {data!r}")

            self.assertGreaterEqual(
                len(hf.requests),
                1,
                "models upgrade must query/fetch candidate weights from MockHuggingFaceServer before canary",
            )
            self.assertGreaterEqual(
                len(canary.requests),
                1,
                "models upgrade must contact MockCanaryOpenAIServer to run tool-call canary before rollback",
            )
            self.assertTrue(
                any(str(r.get("path", "")).endswith("/chat/completions") for r in canary.requests),
                f"Expected tool-call canary POST /chat/completions before rollback: {canary.requests!r}",
            )

            self.assertTrue(v1_path.is_file(), "Rollback must preserve prior active weights file")
            self.assertEqual(sha256_file(v1_path), v1_sha, "Prior active weights must remain intact after rollback")
            self.assertEqual(v1_path.read_bytes(), v1_bytes)
            cfg_after = cfg.read_text(encoding="utf-8")
            self.assertIn(str(v1_path), cfg_after, "Config must remain rolled back to prior active weights")

    @r1_r4_meta(tier=2, req="R3", feature_id="F6", test_id="T2-R3-F6-05")
    def test_models_download_and_inspect_reject_symlink_and_path_traversal(self) -> None:
        """models download & inspect reject symlink targets and path traversal fail-closed."""
        spec = BOOT_CATALOG_SPECS["boot-assistant"]
        with IsolatedEnv("t2_r3_f6_05") as env:
            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            outside = env.workdir / "outside_secret.bin"
            outside.write_bytes(b"KEEP_ME_UNTOUCHED")

            symlink_target = dl_dir / spec["file_name"]
            os.symlink(str(outside), str(symlink_target))
            sym_res = run_cli(
                ["models", "download", "gemma", "--yes", "--dir", str(dl_dir), "--json"],
                env=env,
            )
            _assert_typed_refusal(self, sym_res, "Symlink destination in models download")
            self.assertEqual(outside.read_bytes(), b"KEEP_ME_UNTOUCHED")

            trav_res = run_cli(
                ["models", "download", "../escape/evil.gguf", "--yes", "--dir", str(dl_dir), "--json"],
                env=env,
            )
            _assert_typed_refusal(self, trav_res, "Path traversal slug in models download")
            self.assertFalse((env.workdir / "escape").exists())

            sym_inspect = env.workdir / "link_inspect.gguf"
            os.symlink(str(outside), str(sym_inspect))
            ins_res = run_cli(["models", "inspect", str(sym_inspect), "--json"], env=env)
            self.assertNotEqual(ins_res.returncode, 0, "models inspect must reject non-GGUF / symlink target")
            self.assertNotIn("panicked at", ins_res.stderr.lower())
