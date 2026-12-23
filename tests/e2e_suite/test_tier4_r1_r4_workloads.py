"""Tier 4 Real-World End-to-End Workload Tests across R1-R4 (6 workloads: T4-R1R4-01..06)."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

from tests.e2e_suite.r1_r4_harness import (
    ALL_PERIPHERAL_INTERFACES,
    CANONICAL_27_UI_WIDGETS,
    REPO_ROOT,
    FakeContainerRuntimeBin,
    IsolatedEnv,
    MockBrowserStackServer,
    MockCanaryOpenAIServer,
    MockHuggingFaceServer,
    _cleanup_new_boot_port_listeners,
    _make_loadable_micro_gemma3_gguf,
    _snapshot_boot_port_pids,
    _stop_proc,
    _wait_for_health,
    make_minimal_gguf_v3,
    r1_r4_meta,
    resolve_selfware_bin,
    run_cli,
    run_python_script,
    run_shell_script,
    sha256_file,
    unused_loopback_port,
)


def _http_json(
    url: str,
    *,
    method: str = "GET",
    body: Optional[Dict[str, Any]] = None,
    headers: Optional[Dict[str, str]] = None,
    timeout_s: float = 5.0,
) -> Tuple[int, Any]:
    data = json.dumps(body).encode("utf-8") if body is not None else None
    req_headers = dict(headers or {})
    if data is not None:
        req_headers.setdefault("Content-Type", "application/json")
    req = urllib.request.Request(url, data=data, headers=req_headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout_s) as resp:
            raw = resp.read().decode("utf-8")
            return int(getattr(resp, "status", 200)), json.loads(raw) if raw else None
    except urllib.error.HTTPError as exc:
        raw = exc.read().decode("utf-8", errors="replace")
        try:
            parsed = json.loads(raw)
        except Exception:
            parsed = raw
        return int(exc.code), parsed


def _write_trusted_config(
    env: IsolatedEnv,
    endpoint_v1: str,
    model: str,
    *,
    model_path: Optional[Path] = None,
) -> Path:
    cfg = env.workdir / "selfware.toml"
    wd = str(env.workdir.resolve())
    extra_model_line = f'model_path = "{model_path}"\n' if model_path is not None else ""
    cfg.write_text(
        f'endpoint = "{endpoint_v1}"\n'
        f'model = "{model}"\n'
        f"{extra_model_line}"
        "max_tokens = 1024\n"
        "context_length = 8192\n"
        "temperature = 0.0\n\n"
        "[safety]\n"
        f"allowed_paths = {json.dumps(['./**', wd, f'{wd}/**'])}\n"
        'denied_paths = ["**/.env", "**/.env.*", "**/.ssh/**"]\n\n'
        "[agent]\n"
        "max_iterations = 4\n"
        "native_function_calling = true\n",
        encoding="utf-8",
    )
    run_cli(["trust", str(cfg)], env=env).assert_ok()
    return cfg


class TestTier4R1R4Workloads(unittest.TestCase):
    @r1_r4_meta(tier=4, req="R1", feature_id="F1,F2", test_id="T4-R1R4-01")
    def test_t4_01_podman_only_multi_distro_release_validation(self) -> None:
        canary_secrets = {
            "BROWSERSTACK_ACCESS_KEY": "bs_canary_secret_val_9911",
            "HF_TOKEN": "hf_canary_secret_val_8822",
            "OPENAI_API_KEY": "sk_canary_secret_val_7733",
            "SELFWARE_API_KEY": "sw_canary_secret_val_6644",
        }
        with IsolatedEnv("t4_r1r4_01") as env:
            receipt_dir = env.workdir / "matrix_receipts"
            with FakeContainerRuntimeBin(
                present_bins=("docker", "podman", "podman-compose"),
                root_dir=env.root,
            ) as rt:
                rt.set_command_result(
                    "docker",
                    "info",
                    exit_code=1,
                    stderr="Cannot connect to the Docker daemon; is dockerd running?",
                )
                rt_env = rt.env_overrides(
                    extra={
                        "SELFWARE_CONTAINER_RUNTIME": "auto",
                        "SELFWARE_DOCKER_CACHE_CAP": "6GB",
                        **canary_secrets,
                    }
                )

                val_res = run_shell_script(
                    "tests/run_docker_validation.sh",
                    [],
                    env=env,
                    extra_env=rt_env,
                    timeout_s=60.0,
                )
                val_res.assert_ok("run_docker_validation.sh on podman-only host")

                mat_res = run_shell_script(
                    "tests/run_docker_os_matrix.sh",
                    ["--receipt-dir", str(receipt_dir)],
                    env=env,
                    extra_env=rt_env,
                    timeout_s=60.0,
                )
                mat_res.assert_ok("run_docker_os_matrix.sh across 4 distros on podman-only host")

                expected_libc = {
                    "debian-12": "glibc",
                    "ubuntu-24.04": "glibc",
                    "fedora-41": "glibc",
                    "alpine-3.21": "musl",
                }
                for target, libc in expected_libc.items():
                    rf = receipt_dir / f"{target}.json"
                    self.assertTrue(rf.is_file(), f"missing receipt {rf}")
                    rec = json.loads(rf.read_text(encoding="utf-8"))
                    self.assertEqual(rec.get("runtime"), "podman")
                    self.assertEqual(rec["binary_linkage"]["libc_family"], libc)
                    self.assertEqual(rec["summary"]["failed"], 0)

                # Zero secret leakage across stdout/stderr, container CLI args/mounts, and receipts
                audit_blobs = [
                    val_res.stdout,
                    val_res.stderr,
                    mat_res.stdout,
                    mat_res.stderr,
                    json.dumps(
                        [{"argv": r.get("argv"), "mounts": r.get("mounts")} for r in rt.read_invocations()]
                    ),
                ]
                for target in expected_libc:
                    audit_blobs.append((receipt_dir / f"{target}.json").read_text(encoding="utf-8"))
                combined = "\n".join(audit_blobs)
                for secret_val in canary_secrets.values():
                    self.assertNotIn(secret_val, combined, "canary secret leaked in container audit artifacts")

    @r1_r4_meta(tier=4, req="R2", feature_id="F3,F4", test_id="T4-R1R4-02")
    def test_t4_02_all_os_4_pillar_browserstack_and_27_widget_release_audit(self) -> None:
        with IsolatedEnv("t4_r1r4_02") as env:
            # 1. Verify 27-widget prompt & Micro-App compatibility across all 10 profiles
            prompt_res = run_cli(["mobile", "prompt", "--json"], env=env).assert_ok().json()
            prompt_text = str(prompt_res.get("prompt", ""))
            self.assertIn("27 Native 120 Hz Widgets", prompt_text)
            for w in CANONICAL_27_UI_WIDGETS:
                self.assertIn(w, prompt_text)
            self.assertNotIn("Grid", prompt_text.splitlines()[prompt_text.splitlines().index(
                next(ln for ln in prompt_text.splitlines() if "Native 120 Hz Widgets" in ln)
            )])

            audit_spec = {
                "app_id": "t4-release-audit-27-widgets",
                "router_tools": ["create_micro_app", "edit_micro_app", "check_privacy_ledger"],
                "ui_nodes": [
                    {"kind": w, "children_count": 1, "wrap_on_compact": True, "respects_phi_safe_area": True}
                    for w in CANONICAL_27_UI_WIDGETS
                ],
                "swl_actions": ["AppendRecord", "UpdateRecord", "ComputeSummary"],
                "peripheral_commands": [{"cmd": "probe_inventory"}],
                "grants": [],
                "solana_features": [],
                "fallbacks": ["ble_gatt", "biometric_challenge", "webauthn_passkeys"],
                "model_tier": "tier1_router_only",
                "app_in_foreground": True,
            }
            compat = run_cli(
                ["mobile", "check-app", "-", "--json"],
                env=env,
                stdin_text=json.dumps(audit_spec),
            ).assert_ok().json()
            self.assertIs(compat.get("overall_ok"), True, compat)
            self.assertEqual(compat.get("device_count"), 10)
            self.assertEqual(compat.get("blocked_device_count"), 0)

            # 2. Exercise BrowserStack 4-pillar mock endpoints across all 5 OS families
            with MockBrowserStackServer() as bs:
                _, s_win = _http_json(f"{bs.base_url}/automate/sessions", method="POST", body={"os": "Windows"})
                _, s_app = _http_json(f"{bs.base_url}/app-automate/sessions", method="POST", body={"os": "Android"})
                _, p_mac = _http_json(f"{bs.base_url}/percy/builds", method="POST", body={"os": "OS X"})
                _, a_ios = _http_json(f"{bs.base_url}/accessibility/scans", method="POST", body={"os": "iOS"})
                _, l_win = _http_json(f"{bs.base_url}/load/runs", method="POST", body={"os": "Windows"})
                _, t_mac = _http_json(f"{bs.base_url}/test-management/runs", method="POST", body={"os": "OS X"})

                now_ms = int(time.time() * 1000)
                ifaces_android = [
                    {"interface": iface, "availability": "available", "permission": "granted"}
                    for iface in ALL_PERIPHERAL_INTERFACES
                ]
                receipts: List[Dict[str, Any]] = [
                    {
                        "slug": "linux_local_container_chromium",
                        "session_id": "local_linux_001",
                        "kind": "desktop_web",
                        "pillar": "web_automate",
                        "os": "Linux (local/container)",
                        "status": "passed",
                        "probed_at_ms": now_ms,
                        "horizontal_overflow": False,
                        "phi_overlap_px": 0,
                        "provenance": "local_container",
                        "runner": "local_or_container_playwright_chromium",
                        "web_probe": {
                            "viewport": {"width": 1920, "height": 1080, "dpr": 1},
                            "horizontalOverflow": False,
                            "phiOverlapPx": 0,
                            "capabilities": {"webassembly": True, "webaudio_pcm": True},
                        },
                    },
                    {
                        "slug": "windows_11_desktop",
                        "session_id": s_win["automation_session"]["hashed_id"],
                        "kind": "desktop_web",
                        "pillar": "web_automate",
                        "os": "Windows",
                        "status": "passed",
                        "probed_at_ms": now_ms,
                        "horizontal_overflow": False,
                        "phi_overlap_px": 0,
                        "provenance": "browserstack_cloud",
                        "runner": "browserstack_automate",
                        "web_probe": {
                            "viewport": {"width": 1920, "height": 1080, "dpr": 2},
                            "horizontalOverflow": False,
                            "phiOverlapPx": 0,
                            "capabilities": {"webassembly": True, "webaudio_pcm": True},
                        },
                    },
                    {
                        "slug": "iphone_16_pro",
                        "session_id": "bs_mob_ios_001",
                        "kind": "mobile_web",
                        "pillar": "web_automate",
                        "os": "iOS",
                        "status": "passed",
                        "probed_at_ms": now_ms,
                        "horizontal_overflow": False,
                        "phi_overlap_px": 0,
                        "web_probe": {
                            "userAgent": "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Safari/604.1",
                            "platform": "iPhone",
                            "viewport": {"width": 402, "height": 874, "dpr": 3},
                            "horizontalOverflow": False,
                            "phiOverlapPx": 0,
                            "capabilities": {
                                "webgpu": False,
                                "webassembly": True,
                                "webaudio_pcm": True,
                                "webauthn_passkeys": True,
                            },
                        },
                    },
                    {
                        "slug": "samsung_galaxy_s24_ultra",
                        "session_id": s_app["automation_session"]["hashed_id"],
                        "kind": "app_automate",
                        "pillar": "app_automate",
                        "os": "Android",
                        "status": "passed",
                        "probed_at_ms": now_ms,
                        "peripheral_inventory": {
                            "slug": "samsung_galaxy_s24_ultra",
                            "platform": "android",
                            "airgap_verified": True,
                            "verified_live": True,
                            "probed_at_ms": now_ms,
                            "ram_mib": 12288,
                            "usb_host_supported": True,
                            "strongbox_or_secure_enclave": True,
                            "interfaces": ifaces_android,
                        },
                    },
                    {
                        "slug": "osx_sequoia_desktop",
                        "session_id": p_mac["percy_build_id"],
                        "kind": "percy",
                        "pillar": "percy",
                        "os": "OS X",
                        "status": "passed",
                        "probed_at_ms": now_ms,
                        "metrics": {"snapshots_count": 8, "diff_count": 0, "approved": True},
                    },
                    {
                        "slug": "iphone_16_pro",
                        "session_id": a_ios["scan_id"],
                        "kind": "accessibility",
                        "pillar": "accessibility",
                        "os": "iOS",
                        "status": "passed",
                        "probed_at_ms": now_ms,
                        "metrics": {"wcag_passed": True, "critical_issues": 0, "serious_issues": 0},
                    },
                    {
                        "slug": "windows_11_desktop",
                        "session_id": l_win["load_run_id"],
                        "kind": "load_test",
                        "pillar": "load_test",
                        "os": "Windows",
                        "status": "passed",
                        "probed_at_ms": now_ms,
                        "metrics": {"requests_total": 250, "error_rate_pct": 0.0, "p95_latency_ms": 42.0},
                    },
                    {
                        "slug": "osx_sequoia_desktop",
                        "session_id": t_mac["test_run_id"],
                        "kind": "test_management",
                        "pillar": "test_management",
                        "os": "OS X",
                        "status": "passed",
                        "probed_at_ms": now_ms,
                        "metrics": {
                            "test_run_id": t_mac["test_run_id"],
                            "test_case_id": "TC-ALL-OS-RELEASE",
                            "total_cases": 10,
                            "passed_cases": 10,
                            "failed_cases": 0,
                        },
                    },
                ]

                ing = run_cli(
                    ["mobile", "ingest-browserstack", "-", "--json"],
                    env=env,
                    stdin_text=json.dumps(receipts),
                ).assert_ok().json()
                self.assertIs(ing.get("ok"), True, ing)
                self.assertEqual(ing["ingestion"]["accepted_count"], 8)
                self.assertEqual(ing["ingestion"]["rejected_count"], 0)
                for os_key in ("Windows", "OS X", "iOS", "Android", "Linux (local/container)"):
                    self.assertIn(os_key, ing["ingestion"]["accepted_oses"], ing)
                for pillar_key in (
                    "web_automate",
                    "app_automate",
                    "percy",
                    "accessibility",
                    "load_test",
                    "test_management",
                ):
                    self.assertIn(pillar_key, ing["ingestion"]["accepted_pillars"], ing)

                # Fail-closed check: defective receipts must be rejected
                defective = [
                    {
                        **receipts[0],
                        "session_id": "fake_linux_bs",
                        "provenance": "browserstack_cloud",
                        "runner": "browserstack_automate",
                    },
                    {
                        **receipts[2],
                        "session_id": "overflow_ios",
                        "horizontal_overflow": True,
                    },
                    {
                        **receipts[2],
                        "session_id": "overlap_ios",
                        "phi_overlap_px": 12,
                    },
                    {
                        **receipts[3],
                        "session_id": "incomplete_hal_android",
                        "peripheral_inventory": {
                            **receipts[3]["peripheral_inventory"],
                            "interfaces": ifaces_android[:-1],
                        },
                    },
                    {
                        **receipts[5],
                        "session_id": "a11y_crit_ios",
                        "metrics": {"wcag_passed": False, "critical_issues": 2, "serious_issues": 0},
                    },
                ]
                bad_ing = run_cli(
                    ["mobile", "ingest-browserstack", "-", "--json"],
                    env=env,
                    stdin_text=json.dumps(defective),
                )
                self.assertNotEqual(bad_ing.returncode, 0, "defective receipts must fail closed")

    @r1_r4_meta(tier=4, req="R3", feature_id="F5,F6", test_id="T4-R1R4-03")
    def test_t4_03_airgapped_vs_online_hf_trending_discovery_and_safe_upgrade(self) -> None:
        with IsolatedEnv("t4_r1r4_03") as env:
            models_dir = env.workdir / "models"
            models_dir.mkdir(parents=True, exist_ok=True)
            superseded_path = make_minimal_gguf_v3(
                models_dir / "functiongemma-270m-it-v1.gguf",
                architecture="gemma3",
                name="functiongemma-v1",
                context_length=32768,
            )

            with MockHuggingFaceServer() as hf, MockCanaryOpenAIServer(
                model_id="unsloth/functiongemma-270m-it-GGUF",
                mode="valid_tool_call",
            ) as canary:
                online_env = {
                    "HF_ENDPOINT": hf.base_url,
                    "HF_HUB_OFFLINE": "0",
                    "TRANSFORMERS_OFFLINE": "0",
                }
                online_res = run_cli(
                    [
                        "models",
                        "search",
                        "--trending",
                        "--task",
                        "text-generation",
                        "--quant",
                        "Q6_K_XL",
                        "--json",
                    ],
                    env=env,
                    extra_env=online_env,
                ).assert_ok().json()
                online_items = online_res if isinstance(online_res, list) else (
                    online_res.get("models") or online_res.get("results") or []
                )
                self.assertGreater(len(online_items), 0, online_res)

                # Air-gapped fallback succeeds deterministically when offline
                closed_port = unused_loopback_port()
                offline_res = run_cli(
                    ["models", "search", "--offline", "--json"],
                    env=env,
                    extra_env={
                        "HF_ENDPOINT": f"http://127.0.0.1:{closed_port}",
                        "HF_HUB_OFFLINE": "1",
                    },
                ).assert_ok().json()
                offline_items = offline_res if isinstance(offline_res, list) else (
                    offline_res.get("models") or offline_res.get("results") or []
                )
                self.assertGreater(len(offline_items), 0, offline_res)

                cfg = _write_trusted_config(
                    env,
                    canary.endpoint_v1,
                    canary.model_id,
                    model_path=superseded_path,
                )
                new_fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf"
                new_sha = hf.get_expected_sha256("unsloth/functiongemma-270m-it-GGUF", new_fname)

                up_res = run_cli(
                    [
                        "--config",
                        str(cfg),
                        "models",
                        "upgrade",
                        "unsloth/functiongemma-270m-it-GGUF",
                        "--yes",
                        "--dir",
                        str(models_dir),
                        "--cleanup",
                        "--json",
                    ],
                    env=env,
                    extra_env=online_env,
                    timeout_s=30.0,
                ).assert_ok().json()
                self.assertIs(up_res.get("ok"), True, up_res)
                upgraded_file = models_dir / new_fname
                self.assertTrue(upgraded_file.is_file(), f"missing upgraded file {upgraded_file}")
                self.assertEqual(sha256_file(upgraded_file), new_sha)
                self.assertTrue(
                    any(r["path"].endswith("/chat/completions") for r in canary.requests),
                    "expected live tool-call canary probe before committing upgrade",
                )
                self.assertFalse(
                    superseded_path.exists(),
                    "superseded weights must be cleaned up after canary pass when --cleanup is set",
                )

    @r1_r4_meta(tier=4, req="R3,R4", feature_id="F6,F7", test_id="T4-R1R4-04")
    def test_t4_04_corrupted_upgrade_canary_failure_and_automatic_rollback(self) -> None:
        with IsolatedEnv("t4_r1r4_04") as env:
            models_dir = env.workdir / "models"
            models_dir.mkdir(parents=True, exist_ok=True)
            v1_path = make_minimal_gguf_v3(
                models_dir / "active-v1.gguf",
                architecture="gemma3",
                name="active-v1",
                context_length=32768,
            )
            v1_sha = sha256_file(v1_path)

            with MockHuggingFaceServer() as hf, MockCanaryOpenAIServer(
                model_id="active-v1",
                mode="malformed_tool_call",
                additional_model_ids=("unsloth/functiongemma-270m-it-GGUF",),
                health_model_id="unsloth/functiongemma-270m-it-GGUF",
            ) as canary:
                cfg = _write_trusted_config(
                    env,
                    canary.endpoint_v1,
                    "active-v1",
                    model_path=v1_path,
                )
                cfg_before = cfg.read_text(encoding="utf-8")

                v2_bytes = make_minimal_gguf_v3(
                    env.workdir / "v2_candidate.gguf",
                    architecture="gemma3",
                    name="candidate-v2-bad-canary",
                    context_length=32768,
                ).read_bytes()
                hf.register_gguf_blob(
                    "unsloth/functiongemma-270m-it-GGUF",
                    "functiongemma-270m-it-UD-Q6_K_XL.gguf",
                    v2_bytes,
                    sha_revision="rev_bad_canary_v2",
                )

                fail_up = run_cli(
                    [
                        "--config",
                        str(cfg),
                        "models",
                        "upgrade",
                        "unsloth/functiongemma-270m-it-GGUF",
                        "--yes",
                        "--dir",
                        str(models_dir),
                        "--json",
                    ],
                    env=env,
                    extra_env={
                        "HF_ENDPOINT": hf.base_url,
                        "HF_HUB_OFFLINE": "0",
                        "TRANSFORMERS_OFFLINE": "0",
                    },
                    timeout_s=30.0,
                )
                self.assertNotEqual(fail_up.returncode, 2, fail_up.stderr)
                if fail_up.returncode == 0:
                    fail_json = fail_up.json()
                    self.assertIs(fail_json.get("ok"), False, fail_json)
                    self.assertTrue(
                        fail_json.get("rolled_back") is True or "rollback" in json.dumps(fail_json).lower(),
                        fail_json,
                    )

                self.assertGreaterEqual(
                    len(hf.requests),
                    1,
                    "models upgrade must query/fetch candidate weights from HF before canary",
                )
                self.assertGreaterEqual(
                    len(canary.requests),
                    1,
                    "models upgrade must invoke tool-call canary before rollback",
                )
                self.assertTrue(
                    any(str(r.get("path", "")).endswith("/chat/completions") for r in canary.requests),
                    f"Expected tool-call canary POST /chat/completions before rollback: {canary.requests!r}",
                )

                # Prior active weights and config must be intact after rollback
                self.assertTrue(v1_path.is_file(), "prior active weights lost during failed upgrade")
                self.assertEqual(sha256_file(v1_path), v1_sha)
                self.assertEqual(cfg.read_text(encoding="utf-8"), cfg_before)

                # Prior model still serves cleanly when canary endpoint returns to valid completion
                canary.set_mode("valid_completion")
                mc, mbody = _http_json(f"{canary.endpoint_v1}/models")
                self.assertEqual(mc, 200)
                self.assertEqual(mbody["data"][0]["id"], "active-v1")

    @r1_r4_meta(tier=4, req="R4", feature_id="F7,F8", test_id="T4-R1R4-05")
    def test_t4_05_day0_rescue_guide_enable_gemma_and_prefix_cache_multiturn(self) -> None:
        with IsolatedEnv("t4_r1r4_05") as env:
            guide_gguf = _make_loadable_micro_gemma3_gguf(
                env.boot_dir / "micro_functiongemma.gguf",
                name="functiongemma-270m-it",
                context_length=32768,
            )
            before_pids = _snapshot_boot_port_pids()
            self.addCleanup(_cleanup_new_boot_port_listeners, before_pids)

            guide_cfg = env.workdir / "guide_gemma.toml"
            en_res = run_cli(
                ["--config", str(guide_cfg), "guide", "enable", "gemma", "--yes", "--json"],
                env=env,
                extra_env={
                    "SELFWARE_BOOT_MODEL": str(guide_gguf),
                    "SELFWARE_NATIVE_ENGINE": "1",
                },
                timeout_s=60.0,
            )
            self.assertNotEqual(en_res.returncode, 0, "Unpinned micro GGUF override must fail closed")
            self.assertNotEqual(en_res.returncode, 2, en_res.stderr)
            self.assertIn(
                "refusing unverified boot-assistant model override",
                (en_res.stdout + "\n" + en_res.stderr).lower(),
            )
            self.assertFalse(guide_cfg.exists(), "Failed `guide enable gemma` must not write config")
            cat_json = run_cli(["guide", "--models", "--json"], env=env).assert_ok().json()
            self.assertTrue(
                any(m.get("slug") == "gemma" for m in cat_json.get("models", [])),
                cat_json,
            )

            serve_help = run_cli(["engine", "serve", "--help"], env=env).assert_ok()
            self.assertIn("--no-prefix-cache", serve_help.stdout)

            closed_port = unused_loopback_port()
            with MockCanaryOpenAIServer(
                model_id="functiongemma-270m-it",
                mode="valid_completion",
                completion_text="DAY0_RESCUE_COMPLETE",
            ) as srv:
                cfg = _write_trusted_config(env, f"http://127.0.0.1:{closed_port}/v1", "down-primary")
                rescue_res = run_cli(
                    [
                        "--no-color",
                        "--ascii",
                        "--config",
                        str(cfg),
                        "--workdir",
                        str(env.workdir),
                        "--yolo",
                        "--unattended",
                        "-p",
                        "Verify Day-0 rescue path.",
                        "--output-format",
                        "json",
                    ],
                    env=env,
                    extra_env={
                        "SELFWARE_FUNCTIONGEMMA_SCOUT": "1",
                        "SELFWARE_ENDPOINT_FALLBACK": "1",
                        "SELFWARE_FALLBACK_ENDPOINT": srv.endpoint_v1,
                    },
                    timeout_s=30.0,
                )
                rescue_res.assert_ok("Day-0 headless -p rescue")
                self.assertTrue(
                    any(str(r.get("path", "")).endswith("/chat/completions") for r in srv.requests),
                    f"Expected Day-0 rescue traffic to fallback server: {srv.requests!r}",
                )

            # Real `selfware engine serve` (omitting --prefix-cache so M5's default `true` is exercised)
            serve_gguf = _make_loadable_micro_gemma3_gguf(env.workdir / "micro_gemma3_serve.gguf")
            serve_port = unused_loopback_port()
            bin_path = resolve_selfware_bin()
            proc = subprocess.Popen(
                [
                    str(bin_path),
                    "engine",
                    "serve",
                    str(serve_gguf),
                    "--host",
                    "127.0.0.1",
                    "--port",
                    str(serve_port),
                    "--ctx-size",
                    "256",
                ],
                cwd=str(env.workdir),
                env=env.env_dict(),
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            try:
                base_url = f"http://127.0.0.1:{serve_port}"
                init_health = _wait_for_health(base_url, proc)
                self.assertEqual(init_health.get("engine"), "selfware-rust-native", init_health)
                self.assertIs(init_health.get("is_stub"), False, init_health)
                self.assertIs(
                    init_health.get("prefix_cache", {}).get("enabled"),
                    True,
                    f"Default `engine serve` must enable prefix_cache: {init_health!r}",
                )

                tools = [
                    {
                        "type": "function",
                        "function": {
                            "name": "ping",
                            "description": "Ping",
                            "parameters": {
                                "type": "object",
                                "properties": {
                                    "query": {"type": "string", "enum": ["ping", "query"]},
                                },
                                "required": ["query"],
                            },
                        },
                    }
                ]
                sys_msg = {"role": "system", "content": "FunctionGemma router."}

                # Turn 0 & Turn 1 (unary, grammar-masked via tool_choice="required")
                for turn_idx, word in enumerate(("alpha", "beta")):
                    code, body = _http_json(
                        f"{base_url}/v1/chat/completions",
                        method="POST",
                        body={
                            "messages": [sys_msg, {"role": "user", "content": word}],
                            "tools": tools,
                            "tool_choice": "required",
                            "fast_chip": True,
                            "max_tokens": 16,
                            "temperature": 0.0,
                            "stream": False,
                        },
                        timeout_s=15.0,
                    )
                    self.assertEqual(code, 200, f"Turn {turn_idx} failed: {body!r}")
                    tcs = (((body.get("choices") or [{}])[0].get("message") or {}).get("tool_calls")) or []
                    self.assertGreaterEqual(len(tcs), 1, f"Expected complete ping tool_call: {body!r}")
                    if turn_idx >= 1:
                        hit_tokens = int((body.get("timings") or {}).get("prefix_cache_hit_tokens", 0))
                        self.assertGreater(
                            hit_tokens,
                            0,
                            f"Expected prefix_cache_hit_tokens > 0 on Turn {turn_idx}: {body!r}",
                        )

                # Turn 2 (SSE streaming, sharing identical system prefix + tool schema)
                stream_req = urllib.request.Request(
                    f"{base_url}/v1/chat/completions",
                    data=json.dumps(
                        {
                            "messages": [sys_msg, {"role": "user", "content": "gamma"}],
                            "tools": tools,
                            "tool_choice": "required",
                            "fast_chip": True,
                            "max_tokens": 16,
                            "temperature": 0.0,
                            "stream": True,
                        }
                    ).encode("utf-8"),
                    headers={"Content-Type": "application/json"},
                    method="POST",
                )
                with urllib.request.urlopen(stream_req, timeout=15.0) as resp:
                    self.assertEqual(int(getattr(resp, "status", 200)), 200)
                    sse_raw = resp.read().decode("utf-8")
                self.assertIn("data: [DONE]", sse_raw, sse_raw)

                # Turn 3 (truncated max_tokens=4 with tool_choice="required" -> 422 tool_choice_unsatisfied)
                trunc_code, trunc_body = _http_json(
                    f"{base_url}/v1/chat/completions",
                    method="POST",
                    body={
                        "messages": [sys_msg, {"role": "user", "content": "delta"}],
                        "tools": tools,
                        "tool_choice": "required",
                        "max_tokens": 4,
                        "temperature": 0.0,
                        "stream": False,
                    },
                    timeout_s=15.0,
                )
                self.assertEqual(trunc_code, 422, f"Expected 422 on truncated required tool_choice: {trunc_body!r}")

                hc, hbody = _http_json(f"{base_url}/health")
                self.assertEqual(hc, 200)
                pc = hbody.get("prefix_cache", {})
                self.assertIs(pc.get("enabled"), True, hbody)
                self.assertGreater(int(pc.get("total_hits", 0)), 0, hbody)
                self.assertGreater(int(pc.get("saved_prefill_tokens", 0)), 0, hbody)
            finally:
                _stop_proc(proc)

    @r1_r4_meta(
        tier=4,
        req="R1,R2,R3,R4",
        feature_id="F1,F2,F3,F4,F5,F6,F7,F8",
        test_id="T4-R1R4-06",
    )
    def test_t4_06_full_production_gate_preflight_offline_and_honest_live_receipts(self) -> None:
        # 1. Playwright bridge policy JS suite
        node_bin = shutil.which("node")
        self.assertIsNotNone(node_bin, "node binary required for playwright_bridge_policy.test.js")
        pw_res = subprocess.run(
            [str(node_bin), "--test", str(REPO_ROOT / "scripts" / "tests" / "playwright_bridge_policy.test.js")],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=30.0,
            check=False,
        )
        self.assertEqual(pw_res.returncode, 0, pw_res.stdout + "\n" + pw_res.stderr)

        # 2. Strict mobile simulator validation gate contract
        sim_script = REPO_ROOT / "scripts" / "mobile_simulator_validation.sh"
        self.assertEqual(
            subprocess.run(["bash", "-n", str(sim_script)], capture_output=True, text=True, check=False).returncode,
            0,
        )
        sim_help = run_shell_script("scripts/mobile_simulator_validation.sh", ["--help"]).assert_ok()
        self.assertIn("--strict", sim_help.stdout)

        # 3. R1-R4 harness self-test passes with skipped == 0
        with IsolatedEnv("t4_r1r4_06") as env:
            self_test_res = run_python_script(
                "tests/e2e_suite/run_r1_r4_e2e.py",
                ["--self-test", "--json"],
                env=env,
                timeout_s=60.0,
            ).assert_ok()
            self_report = self_test_res.json()
            self.assertEqual(self_report["overall_status"], "PASS")
            self.assertEqual(self_report["counts"]["failed"], 0)
            self.assertEqual(self_report["counts"]["skipped"], 0)

            # 4. Honest --live gated probe receipts when runtime/creds/network are absent
            with FakeContainerRuntimeBin(
                present_bins=("docker", "podman"),
                root_dir=env.root,
            ) as dead_rt:
                dead_rt.set_command_result("docker", "info", exit_code=1, stderr="docker daemon down")
                dead_rt.set_command_result("podman", "info", exit_code=1, stderr="podman machine stopped")
                probe_env = dead_rt.env_overrides(
                    extra={
                        "BROWSERSTACK_USERNAME": None,
                        "BROWSERSTACK_ACCESS_KEY": None,
                        "HF_HUB_OFFLINE": "1",
                    }
                )
                live_res = run_python_script(
                    "tests/e2e_suite/run_r1_r4_e2e.py",
                    ["--live", "--json"],
                    env=env,
                    extra_env=probe_env,
                    timeout_s=60.0,
                ).assert_exit(1, "blocked --live probes must exit 1")
                live_report = live_res.json()
                self.assertEqual(live_report["mode"], "live_probes")
                self.assertEqual(live_report["overall_status"], "BLOCKED_BY_ENVIRONMENT")
                self.assertEqual(live_report["exit_code"], 1)
                self.assertEqual(live_report["counts"]["failed"], 0)
                self.assertGreaterEqual(live_report["counts"]["blocked_by_environment"], 3)

                by_probe = {r["probe"]: r for r in live_report["receipts"]}
                self.assertEqual(by_probe["live_container_runtime"]["status"], "blocked_by_environment")
                self.assertEqual(by_probe["live_browserstack_env"]["status"], "blocked_by_environment")
                self.assertEqual(by_probe["live_hf_network"]["status"], "blocked_by_environment")


if __name__ == "__main__":
    unittest.main()
