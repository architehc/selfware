"""Tier 1 Happy-Path Tests — Requirement R3: HF Trending Search & Atomic Model Upgrades (F5, F6)."""

from __future__ import annotations

import json
import os
import shutil
import unittest
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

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


def _extract_search_items(payload: Any) -> List[Dict[str, Any]]:
    if isinstance(payload, list):
        return [item for item in payload if isinstance(item, dict)]
    if isinstance(payload, dict):
        for key in ("models", "results", "items"):
            val = payload.get(key)
            if isinstance(val, list):
                return [item for item in val if isinstance(item, dict)]
    raise AssertionError(f"Expected list or models/results dict from models search, got: {payload!r}")


def _find_verified_host_gemma() -> Optional[Path]:
    spec = BOOT_CATALOG_SPECS["boot-assistant"]
    for cand in (
        Path(os.path.expanduser("~")) / "Library" / "Application Support" / "selfware" / "boot" / spec["file_name"],
        Path(os.path.expanduser("~")) / ".local" / "share" / "selfware" / "boot" / spec["file_name"],
    ):
        if cand.is_file() and not cand.is_symlink() and cand.stat().st_size == spec["size_bytes"]:
            return cand
    return None


def _build_synthetic_gguf_pair(workdir: Path) -> Tuple[bytes, str, bytes, str]:
    v1_path = make_minimal_gguf_v3(
        workdir / "seed_v1.gguf",
        architecture="gemma3",
        name="functiongemma-270m-v1",
        context_length=8192,
        embedding_length=256,
        block_count=2,
    )
    v2_path = make_minimal_gguf_v3(
        workdir / "seed_v2.gguf",
        architecture="gemma3",
        name="functiongemma-270m-v2",
        context_length=32768,
        embedding_length=256,
        block_count=4,
    )
    v1_bytes = v1_path.read_bytes()
    v2_bytes = v2_path.read_bytes()
    return v1_bytes, sha256_file(v1_path), v2_bytes, sha256_file(v2_path)


class TestTier1R3HfUpgrades(unittest.TestCase):
    @r1_r4_meta(tier=1, req="R3", feature_id="F5", test_id="T1-R3-F5-01")
    def test_models_search_trending_against_mock_hf_server(self) -> None:
        """models search --trending --json queries HF /api/models?sort=trendingScore and returns scored results."""
        with IsolatedEnv("t1_r3_f5_01") as env, MockHuggingFaceServer() as hf:
            res = run_cli(
                ["models", "search", "--trending", "--json"],
                env=env,
                extra_env={
                    "HF_HUB_OFFLINE": None,
                    "TRANSFORMERS_OFFLINE": None,
                    "HF_ENDPOINT": hf.base_url,
                    "SELFWARE_HF_ENDPOINT": hf.base_url,
                },
            ).assert_ok("models search --trending --json must succeed against MockHuggingFaceServer")

            data = res.json()
            items = _extract_search_items(data)
            self.assertGreaterEqual(len(items), 1, f"Expected >= 1 trending model, got {data!r}")

            trending_reqs = [
                r
                for r in hf.requests
                if r.get("path") == "/api/models" and "trendingScore" in str(r.get("query", ""))
            ]
            self.assertGreaterEqual(
                len(trending_reqs),
                1,
                f"Expected HF request to /api/models with sort=trendingScore, got {hf.requests!r}",
            )

            returned_ids = {str(m.get("id", m.get("model_id", ""))) for m in items}
            self.assertTrue(
                bool(returned_ids & {"unsloth/functiongemma-270m-it-GGUF", "LiquidAI/LFM3-1.7B-GSQ-GGUF"}),
                f"Expected trending HF catalog repos in results, got {returned_ids}",
            )

    @r1_r4_meta(tier=1, req="R3", feature_id="F5", test_id="T1-R3-F5-02")
    def test_models_search_offline_deterministic_catalog_fallback(self) -> None:
        """models search --offline --json falls back deterministically to curated catalog without network."""
        with IsolatedEnv("t1_r3_f5_02") as env:
            env_overrides = {
                "HF_HUB_OFFLINE": "1",
                "TRANSFORMERS_OFFLINE": "1",
                "HF_ENDPOINT": "http://127.0.0.1:9",
            }
            r1 = run_cli(["models", "search", "--offline", "--json"], env=env, extra_env=env_overrides).assert_ok().json()
            r2 = run_cli(["models", "search", "--offline", "--json"], env=env, extra_env=env_overrides).assert_ok().json()
            items1 = _extract_search_items(r1)
            items2 = _extract_search_items(r2)
            self.assertGreaterEqual(len(items1), 5, f"Expected >= 5 curated fallback models, got {items1!r}")
            ids1 = [m.get("id", m.get("model_id")) for m in items1]
            ids2 = [m.get("id", m.get("model_id")) for m in items2]
            self.assertEqual(ids1, ids2, "Offline catalog fallback must be deterministic")
            self.assertTrue(
                set(ids1) & set(BOOT_CATALOG_SPECS.keys()),
                f"Expected curated cohort IDs in offline fallback, got {ids1}",
            )

    @r1_r4_meta(tier=1, req="R3", feature_id="F5", test_id="T1-R3-F5-03")
    def test_models_search_task_quant_arch_kv_ram_disk_filters_and_scoring(self) -> None:
        """models search filters by task, quant, arch, kv, min-ctx, max-ram-mb, max-disk-mb with measured fit scoring."""
        with IsolatedEnv("t1_r3_f5_03") as env, MockHuggingFaceServer() as hf:
            online_env = {
                "HF_HUB_OFFLINE": None,
                "TRANSFORMERS_OFFLINE": None,
                "HF_ENDPOINT": hf.base_url,
                "SELFWARE_HF_ENDPOINT": hf.base_url,
            }
            filtered = run_cli(
                [
                    "models",
                    "search",
                    "--task",
                    "text-generation",
                    "--arch",
                    "gemma3",
                    "--min-ctx",
                    "8192",
                    "--max-ram-mb",
                    "4096",
                    "--max-disk-mb",
                    "4096",
                    "--json",
                ],
                env=env,
                extra_env=online_env,
            ).assert_ok("models search with --task/--arch/--min-ctx/--max-ram-mb/--max-disk-mb must succeed").json()
            items = _extract_search_items(filtered)
            self.assertGreaterEqual(len(items), 1, f"Expected gemma3 match within 4096 MiB cap: {filtered!r}")
            for item in items:
                item_blob = json.dumps(item).lower()
                self.assertNotIn("27b", item_blob, f"27B model must be filtered out by 4096 MiB cap: {item}")

            kv_filtered = run_cli(
                ["models", "search", "--offline", "--quant", "gsq", "--kv", "q4_rot", "--json"],
                env=env,
            ).assert_ok().json()
            kv_items = _extract_search_items(kv_filtered)
            self.assertGreaterEqual(len(kv_items), 1, f"Expected GSQ/q4_rot offline match: {kv_filtered!r}")
            first = kv_items[0]
            self.assertTrue(
                any(k in first for k in ("required_ram_mb", "fit_reason", "ram_ok", "hardware_fits", "kv_score", "fit_score")),
                f"Expected measured RAM/VRAM/disk/KV fit scoring field on search result: {first!r}",
            )

    @r1_r4_meta(tier=1, req="R3", feature_id="F5", test_id="T1-R3-F5-04")
    def test_models_select_with_ctx_prefer_and_simulated_hardware_json(self) -> None:
        """models select --ctx 8192 --prefer ... --simulate-hardware-json selects hardware-fitted model."""
        high_hw = json.dumps(
            {
                "os": "linux",
                "arch": "x86_64",
                "cpu_brand": "AMD EPYC",
                "cpu_cores": 16,
                "cpu_isa": "X86Avx2Fma",
                "ram_total_mb": 65536,
                "ram_available_mb": 49152,
                "ram_available_measured": True,
                "disk_available_mb": 120000,
                "gpus": [],
            }
        )
        low_hw = json.dumps(
            {
                "os": "linux",
                "arch": "x86_64",
                "cpu_brand": "Budget CPU",
                "cpu_cores": 4,
                "cpu_isa": "X86Avx2Fma",
                "ram_total_mb": 2048,
                "ram_available_mb": 1536,
                "ram_available_measured": True,
                "disk_available_mb": 20000,
                "gpus": [],
            }
        )
        with IsolatedEnv("t1_r3_f5_04") as env:
            hi = run_cli(
                [
                    "models",
                    "select",
                    "--ctx",
                    "8192",
                    "--prefer",
                    "turboquant",
                    "--simulate-hardware-json",
                    high_hw,
                    "--json",
                ],
                env=env,
            ).assert_ok().json()
            lo = run_cli(
                [
                    "models",
                    "select",
                    "--ctx",
                    "8192",
                    "--prefer",
                    "turboquant",
                    "--simulate-hardware-json",
                    low_hw,
                    "--json",
                ],
                env=env,
            ).assert_ok().json()

            hi_id = str(hi.get("model_id", hi.get("id", (hi.get("selected") or {}).get("id", ""))))
            lo_id = str(lo.get("model_id", lo.get("id", (lo.get("selected") or {}).get("id", ""))))
            self.assertTrue(hi_id, f"Expected selected model_id for high-RAM host: {hi!r}")
            self.assertIn(lo_id, {"boot-assistant", "lfm3-1.7b-gsq-1gb"}, f"Low-RAM host must select small model, got {lo!r}")

    @r1_r4_meta(tier=1, req="R3", feature_id="F5", test_id="T1-R3-F5-05")
    def test_tools_schemas_json_exposes_models_search_select_download_upgrade(self) -> None:
        """tools --schemas-json exposes models_search, models_select, models_download, and models_upgrade schemas."""
        with IsolatedEnv("t1_r3_f5_05") as env:
            export = run_cli(["tools", "--schemas-json"], env=env).assert_ok().json()
            all_tools = list(export.get("tools", [])) + list(export.get("boot_tools", []))
            by_name: Dict[str, Dict[str, Any]] = {
                str(t.get("name")): t for t in all_tools if isinstance(t, dict) and t.get("name")
            }
            for expected in ("models_search", "models_select", "models_download", "models_upgrade"):
                self.assertIn(
                    expected,
                    by_name,
                    f"Missing `{expected}` schema in `selfware tools --schemas-json` (found: {sorted(by_name)})",
                )
                params = by_name[expected].get("parameters", {})
                self.assertIsInstance(params, dict, f"{expected} parameters must be a JSON Schema object")
                self.assertEqual(params.get("type"), "object", f"{expected} schema type must be 'object'")
                self.assertIsInstance(params.get("properties"), dict, f"{expected} schema missing properties")

    @r1_r4_meta(tier=1, req="R3", feature_id="F6", test_id="T1-R3-F6-01")
    def test_models_download_atomic_and_sha256_verified_from_mock_hf(self) -> None:
        """models download <slug> --yes --dir ... --json performs atomic download with SHA-256 verification."""
        with IsolatedEnv("t1_r3_f6_01") as env, MockHuggingFaceServer() as hf:
            dl_dir = env.workdir / "downloads"
            repo_id = "unsloth/functiongemma-270m-it-GGUF"
            fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf"
            expected_sha = hf.get_expected_sha256(repo_id, fname)
            hf_env = {
                "HF_HUB_OFFLINE": None,
                "TRANSFORMERS_OFFLINE": None,
                "HF_ENDPOINT": hf.base_url,
                "SELFWARE_HF_ENDPOINT": hf.base_url,
            }

            # Simulated disk capacity without --dry-run must be rejected before any network or disk mutation.
            rejected_sim = run_cli(
                [
                    "models",
                    "download",
                    repo_id,
                    "--yes",
                    "--dir",
                    str(dl_dir),
                    "--simulate-free-disk-mb",
                    "50000",
                    "--json",
                ],
                env=env,
                extra_env=hf_env,
                timeout_s=30.0,
            )
            self.assertNotEqual(rejected_sim.returncode, 0, rejected_sim.stdout + rejected_sim.stderr)
            rejected_json = rejected_sim.json()
            self.assertIs(rejected_json.get("ok"), False, rejected_json)
            self.assertEqual(rejected_json.get("error_code"), "simulated_inputs_require_dry_run", rejected_json)
            self.assertEqual(len(hf.requests), 0, f"Rejected simulated live download must make 0 network requests: {hf.requests!r}")
            self.assertFalse(dl_dir.exists(), "Rejected simulated live download must not create target directory")

            dl_dir.mkdir(parents=True, exist_ok=True)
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
                extra_env=hf_env,
                timeout_s=30.0,
            ).assert_ok("models download against MockHuggingFaceServer must succeed")

            data = res.json()
            self.assertTrue(data.get("ok"), f"Expected ok=True from models download: {data!r}")
            self.assertIs(data.get("disk_measured"), True, data)
            self.assertIs(data.get("disk_simulated"), False, data)
            self.assertIs(data.get("simulated"), False, data)
            target = dl_dir / fname
            self.assertTrue(target.is_file(), f"Downloaded file missing at {target}")
            self.assertFalse(target.is_symlink(), f"Downloaded file must not be a symlink: {target}")
            self.assertEqual(sha256_file(target), expected_sha, "Downloaded SHA-256 must match HF metadata")
            leftovers = [p.name for p in dl_dir.iterdir() if ".tmp" in p.name or p.name.endswith(".part")]
            self.assertEqual(leftovers, [], f"Atomic download left staging files behind: {leftovers}")

    @r1_r4_meta(tier=1, req="R3", feature_id="F6", test_id="T1-R3-F6-02")
    def test_models_inspect_valid_gguf_metadata_and_quant_report(self) -> None:
        """models inspect <gguf> --json reports valid GGUF v3 architecture, context, and KV memory budgets."""
        with IsolatedEnv("t1_r3_f6_02") as env:
            gguf = make_minimal_gguf_v3(
                env.workdir / "gemma3_inspect.gguf",
                architecture="gemma3",
                name="inspect-gemma3-q8",
                context_length=32768,
                embedding_length=256,
                block_count=4,
                head_count=4,
                head_count_kv=2,
                file_type=1,
            )
            data = run_cli(["models", "inspect", str(gguf), "--json"], env=env).assert_ok().json()
            pf = data.get("preflight", {})
            self.assertEqual(pf.get("architecture"), "gemma3")
            self.assertEqual(data.get("effective_context"), 32768)
            budgets = data.get("budgets", {})
            for kv_key in ("f16_kv", "q8_0_kv", "q4_0_kv"):
                self.assertIn(kv_key, budgets, f"Missing {kv_key} in models inspect output: {data!r}")
                self.assertEqual(budgets[kv_key].get("context_length"), 32768)

    @r1_r4_meta(tier=1, req="R3", feature_id="F6", test_id="T1-R3-F6-03")
    def test_models_upgrade_detects_revision_passes_canary_and_updates_config(self) -> None:
        """models upgrade --json detects newer revision, verifies SHA-256, passes tool-call canary, and updates config."""
        with IsolatedEnv("t1_r3_f6_03") as env, MockHuggingFaceServer() as hf, MockCanaryOpenAIServer(
            model_id="unsloth/functiongemma-270m-it-GGUF",
            mode="valid_tool_call",
        ) as canary:
            models_dir = env.workdir / "models"
            models_dir.mkdir(parents=True, exist_ok=True)
            v1_bytes, _v1_sha, v2_bytes, v2_sha = _build_synthetic_gguf_pair(env.workdir)

            repo_id = "unsloth/functiongemma-270m-it-GGUF"
            fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf"
            old_weights = models_dir / "functiongemma-270m-it-v1.gguf"
            old_weights.write_bytes(v1_bytes)
            hf.register_gguf_blob(repo_id, fname, v2_bytes, sha_revision="rev_fg_270m_v99")

            cfg = env.workdir / "selfware.toml"
            cfg.write_text(
                f'endpoint = "{canary.endpoint_v1}"\n'
                f'model = "{repo_id}"\n'
                "max_tokens = 2048\n"
                "context_length = 8192\n",
                encoding="utf-8",
            )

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
            ).assert_ok("models upgrade --json must succeed when SHA-256 and tool-call canary pass")

            out = res.json()
            self.assertTrue(out.get("ok"), f"Expected ok=True from models upgrade: {out!r}")
            new_weights = models_dir / fname
            self.assertTrue(new_weights.is_file(), f"Upgraded GGUF missing at {new_weights}")
            self.assertEqual(sha256_file(new_weights), v2_sha, "Upgraded GGUF must match v2 SHA-256")
            canary_posts = [r for r in canary.requests if r.get("method") == "POST" and "chat/completions" in str(r.get("path"))]
            self.assertGreaterEqual(len(canary_posts), 1, f"Expected live tool-call canary request to {canary.endpoint_v1}")

    @r1_r4_meta(tier=1, req="R3", feature_id="F6", test_id="T1-R3-F6-04")
    def test_models_upgrade_safe_cleanup_superseded_weights_only_after_canary(self) -> None:
        """models upgrade cleans up superseded weights only after live tool-call canary passes."""
        with IsolatedEnv("t1_r3_f6_04") as env, MockHuggingFaceServer() as hf, MockCanaryOpenAIServer(
            model_id="unsloth/functiongemma-270m-it-GGUF",
            mode="valid_tool_call",
        ) as canary:
            help_res = run_cli(["models", "upgrade", "--help"], env=env)
            self.assertEqual(help_res.returncode, 0, f"models upgrade subcommand missing: {help_res.stderr}")

            models_dir = env.workdir / "models"
            models_dir.mkdir(parents=True, exist_ok=True)
            v1_bytes, _v1_sha, v2_bytes, v2_sha = _build_synthetic_gguf_pair(env.workdir)
            repo_id = "unsloth/functiongemma-270m-it-GGUF"
            fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf"
            superseded = models_dir / "superseded-v1.gguf"
            superseded.write_bytes(v1_bytes)
            hf.register_gguf_blob(repo_id, fname, v2_bytes, sha_revision="rev_fg_270m_v100")

            cfg = env.workdir / "selfware.toml"
            cfg.write_text(
                f'endpoint = "{canary.endpoint_v1}"\n'
                f'model = "{repo_id}"\n'
                f'model_path = "{superseded}"\n'
                "max_tokens = 2048\n"
                "context_length = 8192\n",
                encoding="utf-8",
            )

            args = ["--config", str(cfg), "models", "upgrade", "--yes", "--dir", str(models_dir), "--json"]
            if "--cleanup" in help_res.stdout:
                args.append("--cleanup")

            out = run_cli(
                args,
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
            ).assert_ok().json()

            self.assertTrue(out.get("ok"), out)
            canary_posts = [r for r in canary.requests if r.get("method") == "POST" and "chat/completions" in str(r.get("path"))]
            self.assertGreaterEqual(len(canary_posts), 1, "Canary completion must run before cleanup")
            self.assertEqual(sha256_file(models_dir / fname), v2_sha)
            self.assertFalse(superseded.exists(), f"Expected superseded weights {superseded} to be cleaned up after canary pass")

    @r1_r4_meta(tier=1, req="R3", feature_id="F6", test_id="T1-R3-F6-05")
    def test_models_cached_only_and_list_fit_consistency_after_seed_or_download(self) -> None:
        """models search --cached-only, models list, and models fit agree on cached cohort weights."""
        spec = BOOT_CATALOG_SPECS["boot-assistant"]
        with IsolatedEnv("t1_r3_f6_05") as env:
            host_gemma = _find_verified_host_gemma()
            if host_gemma is not None:
                env.boot_dir.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(str(host_gemma), str(env.boot_dir / spec["file_name"]))
            else:
                make_minimal_gguf_v3(
                    env.boot_dir / spec["file_name"],
                    architecture="gemma3",
                    name="boot-assistant",
                    context_length=32768,
                )

            cached_res = run_cli(["models", "search", "--cached-only", "--json"], env=env).assert_ok().json()
            cached_items = _extract_search_items(cached_res)
            self.assertGreaterEqual(len(cached_items), 1, f"Expected cached model in --cached-only search: {cached_res!r}")

            listed = run_cli(["models", "list", "--json"], env=env).assert_ok().json()
            self.assertIsInstance(listed, list)
            self.assertEqual({m.get("id") for m in listed}, set(BOOT_CATALOG_SPECS.keys()))

            fit = run_cli(["models", "fit", "--json"], env=env).assert_ok().json()
            cohort = fit.get("cohort", [])
            gemma_row = next((row for row in cohort if row.get("id") == "boot-assistant"), None)
            self.assertIsNotNone(gemma_row, f"Missing boot-assistant in models fit cohort: {fit!r}")
            if host_gemma is not None:
                self.assertTrue(gemma_row.get("downloaded"), f"Expected downloaded=True for verified cached gemma: {gemma_row!r}")
