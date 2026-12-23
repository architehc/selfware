"""Tier 3 Pairwise Cross-Feature E2E Tests across R1-R4 (10 tests: T3-R1R4-01..10)."""

from __future__ import annotations

import base64
import http.server
import json
import os
import platform
import select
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
    LocalHttpServer,
    MockBrowserStackServer,
    MockCanaryOpenAIServer,
    MockHuggingFaceServer,
    _cleanup_new_boot_port_listeners,
    _make_loadable_micro_gemma3_gguf,
    _snapshot_boot_port_pids,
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


def _write_trusted_config(env: IsolatedEnv, endpoint_v1: str, model: str) -> Path:
    cfg = env.workdir / "selfware.toml"
    wd = str(env.workdir.resolve())
    cfg.write_text(
        f'endpoint = "{endpoint_v1}"\n'
        f'model = "{model}"\n'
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


def _build_valid_audit_spec(widgets: Tuple[str, ...]) -> Dict[str, Any]:
    return {
        "app_id": "t3-widget-parity-audit",
        "router_tools": ["create_micro_app", "check_privacy_ledger"],
        "ui_nodes": [
            {"kind": w, "children_count": 1, "wrap_on_compact": True, "respects_phi_safe_area": True}
            for w in widgets
        ],
        "swl_actions": ["AppendRecord", "ComputeSummary"],
        "peripheral_commands": [{"cmd": "probe_inventory"}],
        "grants": [],
        "solana_features": [],
        "fallbacks": ["ble_gatt", "biometric_challenge"],
        "model_tier": "tier1_router_only",
        "app_in_foreground": True,
    }


class TestTier3R1R4Pairwise(unittest.TestCase):
    @r1_r4_meta(tier=3, req="R1", feature_id="F1,F2", test_id="T3-R1R4-01")
    def test_t3_01_podman_fallback_drives_os_matrix_receipt_schema(self) -> None:
        with IsolatedEnv("t3_r1r4_01") as env:
            receipt_dir = env.workdir / "os_receipts"
            with FakeContainerRuntimeBin(
                present_bins=("docker", "podman", "podman-compose"),
                root_dir=env.root,
            ) as rt:
                rt.set_command_result(
                    "docker",
                    "info",
                    exit_code=1,
                    stderr="Cannot connect to the Docker daemon at unix:///var/run/docker.sock",
                )
                extra_env = rt.env_overrides(
                    extra={
                        "SELFWARE_CONTAINER_RUNTIME": "auto",
                        "SELFWARE_DOCKER_CACHE_CAP": "6GB",
                    }
                )
                res = run_shell_script(
                    "tests/run_docker_os_matrix.sh",
                    ["--receipt-dir", str(receipt_dir)],
                    env=env,
                    extra_env=extra_env,
                    timeout_s=60.0,
                )
                res.assert_ok("run_docker_os_matrix.sh with healthy podman fallback")

                docker_inv = rt.read_invocations("docker")
                self.assertGreaterEqual(len(docker_inv), 1)
                self.assertEqual(docker_inv[0]["subcommand"], "info")
                self.assertFalse(
                    any(r["subcommand"] in ("build", "run") for r in docker_inv),
                    f"dead docker must not be used for build/run: {docker_inv}",
                )

                podman_inv = rt.read_invocations("podman")
                build_inv = [r for r in podman_inv if r["subcommand"] == "build"]
                run_inv = [r for r in podman_inv if r["subcommand"] == "run"]
                self.assertEqual(len(build_inv), 4, f"expected 4 podman builds: {build_inv}")
                self.assertEqual(len(run_inv), 4, f"expected 4 podman runs: {run_inv}")

                for b_rec in build_inv:
                    self.assertIn("--format", b_rec["argv"])
                    self.assertIn("docker", b_rec["argv"])

                is_rootless_uid = os.geteuid() != 0 if hasattr(os, "geteuid") else True
                if is_rootless_uid:
                    for r_rec in run_inv:
                        self.assertTrue(
                            r_rec["has_userns_keep_id"],
                            f"rootless podman run must pass --userns=keep-id: {r_rec}",
                        )

                # Verify SELinux :Z handling in script + runtime invocation when enforcing
                matrix_src = (REPO_ROOT / "tests" / "run_docker_os_matrix.sh").read_text(encoding="utf-8")
                self.assertIn("container_selinux_enforcing", matrix_src)
                self.assertIn('MOUNT_OPT=":Z"', matrix_src)
                if platform.system() == "Linux":
                    enforce = Path("/sys/fs/selinux/enforce")
                    if enforce.is_file() and enforce.read_text(encoding="utf-8").strip() == "1":
                        for r_rec in run_inv:
                            self.assertTrue(r_rec["has_selinux_z"], r_rec)

                expected_libc = {
                    "debian-12": "glibc",
                    "ubuntu-24.04": "glibc",
                    "fedora-41": "glibc",
                    "alpine-3.21": "musl",
                }
                for target, libc in expected_libc.items():
                    rf = receipt_dir / f"{target}.json"
                    self.assertTrue(rf.is_file(), f"missing OS matrix receipt {rf}")
                    data = json.loads(rf.read_text(encoding="utf-8"))
                    self.assertEqual(data.get("target"), target)
                    self.assertEqual(data.get("runtime"), "podman")
                    self.assertEqual(data["binary_linkage"]["libc_family"], libc)
                    self.assertEqual(data["summary"]["failed"], 0)
                    self.assertGreater(data["summary"]["passed"], 0)

    @r1_r4_meta(tier=3, req="R1,R2", feature_id="F2,F3", test_id="T3-R1R4-02")
    def test_t3_02_container_cli_and_mcp_capability_matrix_agree_on_27_widgets(self) -> None:
        self.assertEqual(len(CANONICAL_27_UI_WIDGETS), 27)
        self.assertNotIn("Grid", CANONICAL_27_UI_WIDGETS)
        for w in ("SuggestionChips", "KanbanBoard", "FlashcardDeck"):
            self.assertIn(w, CANONICAL_27_UI_WIDGETS)

        docker_e2e_src = (REPO_ROOT / "tests" / "docker_cli_e2e.py").read_text(encoding="utf-8")
        self.assertIn("mobile_capability_matrix", docker_e2e_src)
        self.assertIn("_check_mobile_cli", docker_e2e_src)
        self.assertIn("_check_mcp_server_stdio", docker_e2e_src)

        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t3_r1r4_02") as env:
            cli_prompt = run_cli(["mobile", "prompt", "--json"], env=env).assert_ok().json()
            py_prompt = run_python_script(
                "scripts/mobile_device_matrix.py",
                ["prompt", "--json"],
                env=env,
            ).assert_ok().json()
            for label, payload in (("cli", cli_prompt), ("py", py_prompt)):
                txt = str(payload.get("prompt", ""))
                self.assertIn("27 Native 120 Hz Widgets", txt, label)
                widget_lines = [ln for ln in txt.splitlines() if "Native 120 Hz Widgets" in ln]
                self.assertEqual(len(widget_lines), 1, label)
                wline = widget_lines[0]
                self.assertNotIn("Grid", wline, label)
                for widget in CANONICAL_27_UI_WIDGETS:
                    self.assertIn(widget, wline, f"{label} missing {widget}")

            valid_spec = _build_valid_audit_spec(CANONICAL_27_UI_WIDGETS)
            good_chk = run_cli(
                ["mobile", "check-app", "-", "--json"],
                env=env,
                stdin_text=json.dumps(valid_spec),
            ).assert_ok().json()
            self.assertIs(good_chk.get("overall_ok"), True, good_chk)
            self.assertEqual(good_chk.get("device_count"), 10)

            bad_spec = _build_valid_audit_spec(("VStack", "Grid"))
            bad_chk = run_cli(
                ["mobile", "check-app", "-", "--json"],
                env=env,
                stdin_text=json.dumps(bad_spec),
            )
            self.assertNotEqual(bad_chk.returncode, 0, "Grid widget must fail check-app")
            self.assertIn("Grid", bad_chk.stdout + bad_chk.stderr)

            # Exercise stdio JSON-RPC MCP server (`mobile_capability_matrix` + `mobile_app_compat_audit`)
            with MockCanaryOpenAIServer(mode="valid_completion") as mcp_srv:
                cfg = _write_trusted_config(env, mcp_srv.endpoint_v1, mcp_srv.model_id)
                proc = subprocess.Popen(
                    [str(bin_path), "--quiet", "--config", str(cfg), "--workdir", str(env.workdir), "mcp-server"],
                    cwd=str(env.workdir),
                    env=env.env_dict(),
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    text=True,
                    bufsize=1,
                )
                assert proc.stdin is not None and proc.stdout is not None
                try:
                    def rpc(msg: Dict[str, Any], wait_reply: bool = True) -> Optional[Dict[str, Any]]:
                        proc.stdin.write(json.dumps(msg) + "\n")
                        proc.stdin.flush()
                        if not wait_reply:
                            return None
                        deadline = time.monotonic() + 15.0
                        while time.monotonic() < deadline:
                            rem = max(0.05, deadline - time.monotonic())
                            ready, _, _ = select.select([proc.stdout], [], [], rem)
                            if not ready:
                                break
                            line = proc.stdout.readline()
                            if not line:
                                stderr_tail = proc.stderr.read() if proc.stderr else ""
                                self.fail(f"MCP server closed stdout on {msg.get('method')}: {stderr_tail}")
                            stripped = line.strip()
                            if stripped.startswith("{"):
                                return json.loads(stripped)
                        self.fail(f"MCP stdio timeout waiting for {msg.get('method')}")
                        return None

                    init_resp = rpc(
                        {
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "initialize",
                            "params": {
                                "protocolVersion": "2024-11-05",
                                "capabilities": {},
                                "clientInfo": {"name": "t3-r1r4-02", "version": "1.0"},
                            },
                        }
                    )
                    self.assertEqual((init_resp or {})["result"]["serverInfo"]["name"], "selfware")
                    rpc({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}, wait_reply=False)

                    mcp_prompt = rpc(
                        {
                            "jsonrpc": "2.0",
                            "id": 2,
                            "method": "tools/call",
                            "params": {"name": "mobile_capability_matrix", "arguments": {"mode": "prompt"}},
                        }
                    )
                    mcp_txt = json.dumps(mcp_prompt)
                    self.assertIn("27 Native 120 Hz Widgets", mcp_txt)
                    for widget in CANONICAL_27_UI_WIDGETS:
                        self.assertIn(widget, mcp_txt)

                    mcp_audit = rpc(
                        {
                            "jsonrpc": "2.0",
                            "id": 3,
                            "method": "tools/call",
                            "params": {"name": "mobile_app_compat_audit", "arguments": {"spec": valid_spec}},
                        }
                    )
                    self.assertFalse((mcp_audit or {}).get("result", {}).get("isError", False), mcp_audit)
                    rpc({"jsonrpc": "2.0", "id": 4, "method": "shutdown", "params": {}})
                finally:
                    try:
                        proc.stdin.close()
                    except Exception:
                        pass
                    try:
                        proc.wait(timeout=5.0)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait(timeout=2.0)

    @r1_r4_meta(tier=3, req="R2,R4", feature_id="F4,F7", test_id="T3-R1R4-03")
    def test_t3_03_local_prefix_cache_server_and_browserstack_tunnel_receipts(self) -> None:
        with IsolatedEnv("t3_r1r4_03") as env:
            with MockCanaryOpenAIServer(mode="valid_completion") as local_srv, MockBrowserStackServer(
                require_auth=True, expected_user="bs_user", expected_key="bs_secret_key"
            ) as bs:
                hc, hbody = _http_json(local_srv.health_url)
                self.assertEqual(hc, 200)
                self.assertEqual(hbody.get("status"), "ok")
                self.assertIs(hbody.get("prefix_cache", {}).get("enabled"), True)

                tok = base64.b64encode(b"bs_user:bs_secret_key").decode("ascii")
                hdrs = {"Authorization": f"Basic {tok}"}
                lc, lbody = _http_json(f"{bs.base_url}/local/status", headers=hdrs)
                self.assertEqual(lc, 200)
                self.assertIs(lbody.get("running"), True)

                sc, sbody = _http_json(
                    f"{bs.base_url}/automate/sessions",
                    method="POST",
                    headers=hdrs,
                    body={"url": local_srv.health_url, "local": True, "os": "Windows", "osVersion": "11"},
                )
                self.assertEqual(sc, 200)
                sess_id = sbody["automation_session"]["hashed_id"]

                ac, abody = _http_json(
                    f"{bs.base_url}/accessibility/scans",
                    method="POST",
                    headers=hdrs,
                    body={"url": local_srv.health_url, "wcag": "AA"},
                )
                self.assertEqual(ac, 201)
                scan_id = abody["scan_id"]

                now_ms = int(time.time() * 1000)
                receipts = [
                    {
                        "slug": "windows_11_chrome",
                        "session_id": sess_id,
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
                            "userAgent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/130.0.0.0",
                            "platform": "Win32",
                            "viewport": {"width": 1440, "height": 900, "dpr": 2},
                            "horizontalOverflow": False,
                            "phiOverlapPx": 0,
                            "capabilities": {
                                "webassembly": True,
                                "webaudio_pcm": True,
                                "webauthn_passkeys": True,
                            },
                        },
                        "metrics": {"target_url": local_srv.health_url, "local_tunnel": True},
                    },
                    {
                        "slug": "windows_11_chrome",
                        "session_id": scan_id,
                        "kind": "accessibility",
                        "pillar": "accessibility",
                        "os": "Windows",
                        "status": "passed",
                        "probed_at_ms": now_ms,
                        "provenance": "browserstack_cloud",
                        "runner": "browserstack_accessibility",
                        "metrics": {
                            "wcag_passed": True,
                            "critical_issues": 0,
                            "serious_issues": 0,
                            "target_url": local_srv.health_url,
                        },
                    },
                ]
                ing = run_cli(
                    ["mobile", "ingest-browserstack", "-", "--json"],
                    env=env,
                    stdin_text=json.dumps(receipts),
                ).assert_ok().json()
                self.assertIs(ing.get("ok"), True, ing)
                self.assertEqual(ing["ingestion"]["accepted_count"], 2)
                self.assertEqual(ing["ingestion"]["rejected_count"], 0)
                self.assertEqual(ing["ingestion"]["accepted_pillars"].get("web_automate"), 1)
                self.assertEqual(ing["ingestion"]["accepted_pillars"].get("accessibility"), 1)

    @r1_r4_meta(tier=3, req="R2,R3", feature_id="F4,F5", test_id="T3-R1R4-04")
    def test_t3_04_models_search_failure_trace_pairs_with_test_management_receipt(self) -> None:
        with IsolatedEnv("t3_r1r4_04") as env:
            with MockHuggingFaceServer() as hf, MockBrowserStackServer() as bs:
                hf.set_failure_mode("http_500")
                search_res = run_cli(
                    ["models", "search", "--trending", "--json"],
                    env=env,
                    extra_env={
                        "HF_ENDPOINT": hf.base_url,
                        "HF_HUB_OFFLINE": "0",
                        "TRANSFORMERS_OFFLINE": "0",
                    },
                )
                self.assertNotEqual(search_res.returncode, 2, search_res.stderr)
                combined_trace = (search_res.stdout + "\n" + search_res.stderr).strip()
                self.assertTrue(combined_trace, "models search failure must emit diagnostic output")

                tc_code, tm_body = _http_json(
                    f"{bs.base_url}/test-management/runs",
                    method="POST",
                    body={"suite": "models_search_failure_trace", "status": "passed"},
                )
                self.assertEqual(tc_code, 201)
                now_ms = int(time.time() * 1000)
                good_receipt = {
                    "slug": "macos_15_ci",
                    "session_id": f"tm_{tm_body['test_run_id']}",
                    "kind": "test_management",
                    "pillar": "test_management",
                    "os": "OS X",
                    "status": "passed",
                    "probed_at_ms": now_ms,
                    "metrics": {
                        "test_run_id": tm_body["test_run_id"],
                        "test_case_id": "TC-R3-SEARCH-500",
                        "total_cases": 1,
                        "passed_cases": 1,
                        "failed_cases": 0,
                        "search_exit_code": search_res.returncode,
                    },
                }
                ing = run_cli(
                    ["mobile", "ingest-browserstack", "-", "--json"],
                    env=env,
                    stdin_text=json.dumps([good_receipt]),
                ).assert_ok().json()
                self.assertEqual(ing["ingestion"]["accepted_count"], 1)
                self.assertEqual(ing["ingestion"]["accepted_pillars"].get("test_management"), 1)

                bad_receipt = dict(good_receipt)
                bad_receipt["session_id"] = "tm_fail_001"
                bad_receipt["metrics"] = {
                    "test_run_id": "tm_run_fail_001",
                    "test_case_id": "TC-R3-SEARCH-500",
                    "total_cases": 1,
                    "passed_cases": 0,
                    "failed_cases": 1,
                }
                bad_ing = run_cli(
                    ["mobile", "ingest-browserstack", "-", "--json"],
                    env=env,
                    stdin_text=json.dumps([bad_receipt]),
                )
                self.assertNotEqual(bad_ing.returncode, 0, "failed_cases > 0 must be rejected fail-closed")

    @r1_r4_meta(tier=3, req="R3", feature_id="F5,F6", test_id="T3-R1R4-05")
    def test_t3_05_hf_trending_search_select_and_atomic_sha256_download(self) -> None:
        hw_8gb = json.dumps(
            {
                "os": "linux",
                "arch": "x86_64",
                "cpu_brand": "Test x86_64",
                "cpu_cores": 8,
                "cpu_isa": "X86Avx2Fma",
                "ram_total_mb": 8192,
                "ram_available_mb": 6144,
                "ram_available_measured": True,
                "disk_available_mb": 40000,
                "gpus": [],
            }
        )
        with IsolatedEnv("t3_r1r4_05") as env:
            dl_dir = env.workdir / "models_dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            with MockHuggingFaceServer() as hf:
                hf_env = {
                    "HF_ENDPOINT": hf.base_url,
                    "HF_HUB_OFFLINE": "0",
                    "TRANSFORMERS_OFFLINE": "0",
                }
                search_json = run_cli(
                    ["models", "search", "--trending", "--json"],
                    env=env,
                    extra_env=hf_env,
                ).assert_ok().json()
                items = search_json if isinstance(search_json, list) else (
                    search_json.get("models") or search_json.get("results") or []
                )
                self.assertGreaterEqual(len(items), 1, search_json)

                sel = run_cli(
                    ["models", "select", "--simulate-hardware-json", hw_8gb, "--json"],
                    env=env,
                    extra_env=hf_env,
                ).assert_ok().json()
                self.assertTrue(sel.get("slug") or sel.get("model_id") or sel.get("id"), sel)

                repo_id = "unsloth/functiongemma-270m-it-GGUF"
                fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf"
                expected_sha = hf.get_expected_sha256(repo_id, fname)

                # Negative control: corrupt SHA-256 must fail BEFORE swapping into destination
                hf.set_failure_mode("corrupt_sha")
                bad_dl = run_cli(
                    ["models", "download", repo_id, "--yes", "--dir", str(dl_dir), "--json"],
                    env=env,
                    extra_env=hf_env,
                )
                self.assertNotEqual(bad_dl.returncode, 2, bad_dl.stderr)
                dest_file = dl_dir / fname
                self.assertFalse(
                    dest_file.exists(),
                    "corrupted download must never be atomically swapped into destination",
                )

                # Clean download succeeds and matches expected SHA-256
                hf.set_failure_mode("ok")
                good_dl = run_cli(
                    ["models", "download", repo_id, "--yes", "--dir", str(dl_dir), "--json"],
                    env=env,
                    extra_env=hf_env,
                    timeout_s=30.0,
                ).assert_ok().json()
                self.assertIs(good_dl.get("ok"), True, good_dl)
                self.assertTrue(dest_file.is_file(), f"missing downloaded GGUF at {dest_file}")
                self.assertEqual(sha256_file(dest_file), expected_sha)

    @r1_r4_meta(tier=3, req="R3,R4", feature_id="F6,F7", test_id="T3-R1R4-06")
    def test_t3_06_models_upgrade_canary_pairs_with_prefix_cache_serving(self) -> None:
        with IsolatedEnv("t3_r1r4_06") as env:
            models_dir = env.workdir / "models"
            models_dir.mkdir(parents=True, exist_ok=True)
            old_path = make_minimal_gguf_v3(
                models_dir / "functiongemma-270m-it-UD-Q6_K_XL.gguf",
                architecture="gemma3",
                name="functiongemma-v1",
                context_length=32768,
            )

            with MockHuggingFaceServer() as hf, MockCanaryOpenAIServer(
                model_id="unsloth/functiongemma-270m-it-GGUF",
                mode="valid_tool_call",
            ) as canary:
                cfg = _write_trusted_config(env, canary.endpoint_v1, canary.model_id)
                new_bytes = make_minimal_gguf_v3(
                    env.workdir / "v2_tmp.gguf",
                    architecture="gemma3",
                    name="functiongemma-v2",
                    context_length=32768,
                ).read_bytes()
                new_sha = hf.register_gguf_blob(
                    "unsloth/functiongemma-270m-it-GGUF",
                    "functiongemma-270m-it-UD-Q6_K_XL.gguf",
                    new_bytes,
                    sha_revision="rev_fg_270m_v3",
                )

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
                        "--json",
                    ],
                    env=env,
                    extra_env={
                        "HF_ENDPOINT": hf.base_url,
                        "HF_HUB_OFFLINE": "0",
                        "TRANSFORMERS_OFFLINE": "0",
                    },
                    timeout_s=30.0,
                ).assert_ok().json()
                self.assertIs(up_res.get("ok"), True, up_res)
                self.assertEqual(sha256_file(old_path), new_sha)
                self.assertTrue(
                    any(r["path"].endswith("/chat/completions") for r in canary.requests),
                    f"expected tool-call canary probe against endpoint: {canary.requests}",
                )

                # Verify engine serve defaults --prefix-cache to true and /health reflects enabled
                serve_help = run_cli(["engine", "serve", "--help"], env=env).assert_ok()
                self.assertIn("--no-prefix-cache", serve_help.stdout)
                hc, hbody = _http_json(canary.health_url)
                self.assertEqual(hc, 200)
                self.assertIs(hbody.get("prefix_cache", {}).get("enabled"), True)

    @r1_r4_meta(tier=3, req="R4", feature_id="F7,F8", test_id="T3-R1R4-07")
    def test_t3_07_guide_enable_gemma_and_headless_day0_rescue(self) -> None:
        with IsolatedEnv("t3_r1r4_07") as env:
            micro_gguf = _make_loadable_micro_gemma3_gguf(
                env.boot_dir / "micro_functiongemma.gguf",
                name="functiongemma-270m-it",
                context_length=32768,
            )
            before_pids = _snapshot_boot_port_pids()
            self.addCleanup(_cleanup_new_boot_port_listeners, before_pids)

            guide_cfg = env.workdir / "guide_gemma.toml"
            enable_res = run_cli(
                ["--config", str(guide_cfg), "guide", "enable", "gemma", "--yes", "--json"],
                env=env,
                extra_env={
                    "SELFWARE_BOOT_MODEL": str(micro_gguf),
                    "SELFWARE_NATIVE_ENGINE": "1",
                },
                timeout_s=60.0,
            )
            self.assertNotEqual(enable_res.returncode, 0, "Unpinned micro GGUF override must fail closed")
            self.assertNotEqual(enable_res.returncode, 2, enable_res.stderr)
            self.assertIn(
                "refusing unverified boot-assistant model override",
                (enable_res.stdout + "\n" + enable_res.stderr).lower(),
            )
            self.assertFalse(guide_cfg.exists(), "Failed `guide enable gemma` must not write config")
            cat_json = run_cli(["guide", "--models", "--json"], env=env).assert_ok().json()
            self.assertTrue(
                any(m.get("slug") == "gemma" for m in cat_json.get("models", [])),
                cat_json,
            )

            closed_port = unused_loopback_port()
            with MockCanaryOpenAIServer(
                model_id="functiongemma-270m-it",
                mode="valid_completion",
                completion_text="DAY0_RESCUE_OK",
            ) as rescue_srv:
                cfg = _write_trusted_config(
                    env,
                    f"http://127.0.0.1:{closed_port}/v1",
                    "unreachable-primary-model",
                )
                headless = run_cli(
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
                        "Confirm local rescue readiness and reply concisely.",
                        "--output-format",
                        "json",
                    ],
                    env=env,
                    extra_env={
                        "SELFWARE_FUNCTIONGEMMA_SCOUT": "1",
                        "SELFWARE_ENDPOINT_FALLBACK": "1",
                        "SELFWARE_FALLBACK_ENDPOINT": rescue_srv.endpoint_v1,
                    },
                    timeout_s=30.0,
                )
                headless.assert_ok("headless -p Day-0 rescue when primary endpoint is down")
                payload = headless.json()
                self.assertEqual(payload.get("outcome"), "completed", payload)
                self.assertTrue(
                    any(r["path"].endswith("/chat/completions") for r in rescue_srv.requests),
                    f"expected rescue traffic to fallback server: {rescue_srv.requests}",
                )

    @r1_r4_meta(tier=3, req="R1,R3", feature_id="F1,F5,F6", test_id="T3-R1R4-08")
    def test_t3_08_container_sandbox_runtime_with_offline_model_search_and_upgrade_guards(self) -> None:
        with IsolatedEnv("t3_r1r4_08") as env:
            with MockCanaryOpenAIServer(model_id="mock-r1-model", mode="valid_tool_call") as srv:
                with FakeContainerRuntimeBin(
                    present_bins=("podman", "podman-compose"),
                    root_dir=env.root,
                ) as rt:
                    cfg = _write_trusted_config(env, srv.endpoint_v1, srv.model_id)
                    rt_env = rt.env_overrides(extra={"SELFWARE_CONTAINER_RUNTIME": "auto"})
                    rustup_home = os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup"))
                    cargo_home = os.environ.get("CARGO_HOME", str(Path.home() / ".cargo"))
                    if Path(rustup_home).is_dir():
                        rt_env["RUSTUP_HOME"] = rustup_home
                    if Path(cargo_home).is_dir():
                        rt_env["CARGO_HOME"] = cargo_home

                    doc_res = run_cli(
                        ["--no-color", "--config", str(cfg), "--workdir", str(env.workdir), "doctor"],
                        env=env,
                        extra_env=rt_env,
                        timeout_s=20.0,
                    )
                    doc_res.assert_ok("selfware doctor must succeed with healthy podman and mock LLM endpoint")
                    out_low = doc_res.stdout.lower()
                    self.assertTrue(
                        any("[pass]" in ln and "podman" in ln for ln in out_low.splitlines()),
                        f"expected [PASS] podman line in doctor output:\n{doc_res.stdout}",
                    )
                    self.assertTrue(
                        any(
                            "[pass]" in ln and "container runtime (active)" in ln
                            for ln in out_low.splitlines()
                        ),
                        f"expected [PASS] container runtime (active) line in doctor output:\n{doc_res.stdout}",
                    )
                    podman_subcmds = {r["subcommand"] for r in rt.read_invocations("podman")}
                    self.assertIn("info", podman_subcmds, f"expected `podman info` probe: {podman_subcmds!r}")

                    # Air-gapped offline search succeeds cleanly
                    offline_search = run_cli(
                        ["models", "search", "--offline", "--json"],
                        env=env,
                        extra_env=rt_env,
                    ).assert_ok().json()
                    items = offline_search if isinstance(offline_search, list) else (
                        offline_search.get("models") or offline_search.get("results") or []
                    )
                    self.assertGreater(len(items), 0, offline_search)

                    # Upgrade/download with simulated low disk (< 4096 MiB reserve) fails closed
                    dl_dir = env.workdir / "dl"
                    dl_dir.mkdir(parents=True, exist_ok=True)
                    low_disk = run_cli(
                        [
                            "models",
                            "upgrade",
                            "gemma",
                            "--yes",
                            "--dir",
                            str(dl_dir),
                            "--simulate-free-disk-mb",
                            "3000",
                            "--json",
                        ],
                        env=env,
                        extra_env=rt_env,
                    )
                    self.assertNotEqual(low_disk.returncode, 2, low_disk.stderr)
                    if low_disk.returncode == 0:
                        low_json = low_disk.json()
                        self.assertIs(low_json.get("ok"), False, low_json)
                    self.assertIn("4096", low_disk.stdout + low_disk.stderr)

    @r1_r4_meta(tier=3, req="R2,R4", feature_id="F4,F8", test_id="T3-R1R4-09")
    def test_t3_09_cross_os_ci_workflows_strict_simulator_gate_and_playwright_policy(self) -> None:
        ci_yml = (REPO_ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        for token in (
            "run_docker_os_matrix.sh",
            "windows-2022",
            "windows-11-arm",
            "ubuntu-24.04-arm",
            "macos-15",
        ):
            self.assertIn(token, ci_yml, f"ci.yml missing required cross-OS leg '{token}'")
        self.assertIn("metal", ci_yml.lower())

        mobile_ci = (REPO_ROOT / ".github" / "workflows" / "mobile-ci.yml").read_text(encoding="utf-8")
        self.assertIn("--strict", mobile_ci, "mobile-ci.yml must enforce --strict simulator gate")

        sim_script = REPO_ROOT / "scripts" / "mobile_simulator_validation.sh"
        sim_text = sim_script.read_text(encoding="utf-8")
        self.assertIn("--strict", sim_text)
        bash_syntax = subprocess.run(
            ["bash", "-n", str(sim_script)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(bash_syntax.returncode, 0, bash_syntax.stderr)
        help_res = run_shell_script("scripts/mobile_simulator_validation.sh", ["--help"]).assert_ok()
        self.assertIn("--strict", help_res.stdout)

        node_bin = shutil.which("node")
        self.assertIsNotNone(node_bin, "node is required to execute playwright_bridge_policy.test.js")
        pw_test = REPO_ROOT / "scripts" / "tests" / "playwright_bridge_policy.test.js"
        pw_res = subprocess.run(
            [str(node_bin), "--test", str(pw_test)],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=30.0,
            check=False,
        )
        self.assertEqual(pw_res.returncode, 0, pw_res.stdout + "\n" + pw_res.stderr)

    @r1_r4_meta(tier=3, req="R3,R4", feature_id="F5,F7", test_id="T3-R1R4-10")
    def test_t3_10_autoconfig_rust_native_without_llama_server_and_models_tool_schemas(self) -> None:
        class _NativeOwnedServerHandler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, format: str, *args: Any) -> None:
                return

            def _send_json(self, code: int, obj: Any) -> None:
                raw = json.dumps(obj).encode("utf-8")
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def do_GET(self) -> None:
                if self.path == "/health":
                    self._send_json(200, {"status": "ok", "engine": "selfware-rust-native"})
                    return
                if self.path in ("/v1/models", "/models"):
                    self._send_json(
                        200,
                        {
                            "object": "list",
                            "data": [
                                {
                                    "id": "functiongemma-270m-it",
                                    "object": "model",
                                    "owned_by": "selfware-rust-native",
                                    "max_model_len": 32768,
                                }
                            ],
                        },
                    )
                    return
                self._send_json(404, {"error": "not_found"})

            def do_POST(self) -> None:
                n = int(self.headers.get("Content-Length", "0") or "0")
                raw = self.rfile.read(n) if n > 0 else b"{}"
                req = json.loads(raw.decode("utf-8") or "{}")
                if req.get("stream"):
                    c1 = {
                        "id": "chatcmpl-native-1",
                        "object": "chat.completion.chunk",
                        "created": 1700000001,
                        "model": "functiongemma-270m-it",
                        "choices": [{"index": 0, "delta": {"role": "assistant", "content": "HELLO_SELFWARE"}, "finish_reason": None}],
                    }
                    c2 = {
                        "id": "chatcmpl-native-1",
                        "object": "chat.completion.chunk",
                        "created": 1700000001,
                        "model": "functiongemma-270m-it",
                        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                    }
                    sse = f"data: {json.dumps(c1)}\n\ndata: {json.dumps(c2)}\n\ndata: [DONE]\n\n".encode("utf-8")
                    self.send_response(200)
                    self.send_header("Content-Type", "text/event-stream")
                    self.send_header("Content-Length", str(len(sse)))
                    self.end_headers()
                    self.wfile.write(sse)
                    return
                self._send_json(
                    200,
                    {
                        "id": "chatcmpl-native-1",
                        "object": "chat.completion",
                        "created": 1700000001,
                        "model": "functiongemma-270m-it",
                        "choices": [
                            {"index": 0, "message": {"role": "assistant", "content": "HELLO_SELFWARE"}, "finish_reason": "stop"}
                        ],
                        "usage": {"prompt_tokens": 12, "completion_tokens": 4, "total_tokens": 16},
                    },
                )

        with IsolatedEnv("t3_r1r4_10") as env:
            # Build minimal PATH containing no llama-server binary
            empty_bin = env.workdir / "no_llama_bin"
            empty_bin.mkdir(parents=True, exist_ok=True)
            with LocalHttpServer(_NativeOwnedServerHandler) as native_srv:
                endpoint_v1 = f"{native_srv.base_url}/v1"
                ac_res = run_cli(
                    ["auto-config", "--endpoint", endpoint_v1, "--toml"],
                    env=env,
                    extra_env={"PATH": str(empty_bin)},
                    timeout_s=20.0,
                )
                ac_res.assert_ok("auto-config without llama-server")
                out_lower = (ac_res.stdout + "\n" + ac_res.stderr).lower()
                self.assertIn("selfware-rust-native", out_lower)
                self.assertIn(endpoint_v1.lower(), out_lower)

            schemas = run_cli(["tools", "--schemas-json"], env=env).assert_ok().json()
            all_tool_names = {
                str(t.get("name"))
                for bucket in ("tools", "boot_tools")
                for t in schemas.get(bucket, [])
                if isinstance(t, dict)
            }
            for expected_tool in ("models_search", "models_select", "models_download", "models_upgrade"):
                self.assertIn(expected_tool, all_tool_names, f"missing schema for {expected_tool}")


if __name__ == "__main__":
    unittest.main()
