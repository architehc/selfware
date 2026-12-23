"""Tier 1 Happy-Path Tests — Requirement R4: Hardware-Optimized FunctionGemma & Cross-OS CLI/CI (F7, F8)."""

from __future__ import annotations

import http.server
import json
import re
import subprocess
import unittest
import urllib.request
from typing import Any, Dict, Tuple

from tests.e2e_suite.r1_r4_harness import (
    REPO_ROOT,
    IsolatedEnv,
    LocalHttpServer,
    MockCanaryOpenAIServer,
    _cleanup_new_boot_port_listeners,
    _make_loadable_micro_gemma3_gguf,
    _snapshot_boot_port_pids,
    _stop_proc,
    _wait_for_health,
    r1_r4_meta,
    resolve_selfware_bin,
    run_cli,
    unused_loopback_port,
)


def _http_get_json(url: str, timeout_s: float = 2.0) -> Tuple[int, Any]:
    req = urllib.request.Request(url, headers={"Accept": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout_s) as resp:
        return int(getattr(resp, "status", 200)), json.loads(resp.read().decode("utf-8"))


class TestTier1R4FgOptimize(unittest.TestCase):
    @r1_r4_meta(tier=1, req="R4", feature_id="F7", test_id="T1-R4-F7-01")
    def test_engine_serve_help_prefix_cache_defaults_true_and_opt_out_exists(self) -> None:
        """engine serve --help documents --prefix-cache defaulting to true and --no-prefix-cache / --prefix-cache=<bool>."""
        with IsolatedEnv("t1_r4_f7_01") as env:
            help_text = run_cli(["engine", "serve", "--help"], env=env).assert_ok().stdout
            self.assertIn("--prefix-cache", help_text)
            m = re.search(r"--prefix-cache\b.*?\[default:\s*(true|false)\]", help_text, re.DOTALL | re.IGNORECASE)
            self.assertIsNotNone(m, f"Expected --prefix-cache default value in `engine serve --help`:\n{help_text}")
            assert m is not None
            self.assertEqual(
                m.group(1).lower(),
                "true",
                f"`selfware engine serve --prefix-cache` must default to true:\n{help_text}",
            )
            self.assertTrue(
                "--no-prefix-cache" in help_text or "true|false" in help_text.lower() or "<PREFIX_CACHE>" in help_text,
                f"Expected opt-out flag (--no-prefix-cache or --prefix-cache=<bool>) in help:\n{help_text}",
            )

    @r1_r4_meta(tier=1, req="R4", feature_id="F7", test_id="T1-R4-F7-02")
    def test_engine_serve_default_health_reports_native_and_prefix_cache_enabled(self) -> None:
        """Live `engine serve` without --prefix-cache reports selfware-rust-native, is_stub=false, prefix_cache.enabled=true."""
        with IsolatedEnv("t1_r4_f7_02") as env:
            gguf = _make_loadable_micro_gemma3_gguf(env.workdir / "micro_gemma3.gguf")
            port = unused_loopback_port()
            bin_path = resolve_selfware_bin()
            proc = subprocess.Popen(
                [
                    str(bin_path),
                    "engine",
                    "serve",
                    str(gguf),
                    "--host",
                    "127.0.0.1",
                    "--port",
                    str(port),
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
                base_url = f"http://127.0.0.1:{port}"
                health = _wait_for_health(base_url, proc)
                self.assertEqual(health.get("status"), "ok", health)
                self.assertEqual(health.get("engine"), "selfware-rust-native", health)
                self.assertIs(health.get("is_stub"), False, health)
                self.assertIs(health.get("neural_inference"), True, health)
                pc = health.get("prefix_cache", {})
                self.assertIsInstance(pc, dict, health)
                self.assertIs(
                    pc.get("enabled"),
                    True,
                    f"Default `engine serve` must have prefix_cache.enabled=true: {health!r}",
                )

                code, models = _http_get_json(f"{base_url}/v1/models")
                self.assertEqual(code, 200)
                self.assertEqual(models["data"][0].get("owned_by"), "selfware-rust-native", models)
            finally:
                _stop_proc(proc)

    @r1_r4_meta(tier=1, req="R4", feature_id="F7", test_id="T1-R4-F7-03")
    def test_engine_serve_no_prefix_cache_disables_prefix_cache(self) -> None:
        """`engine serve --no-prefix-cache` reports prefix_cache.enabled=false on /health."""
        with IsolatedEnv("t1_r4_f7_03") as env:
            gguf = _make_loadable_micro_gemma3_gguf(env.workdir / "micro_gemma3.gguf")
            port = unused_loopback_port()
            bin_path = resolve_selfware_bin()
            proc = subprocess.Popen(
                [
                    str(bin_path),
                    "engine",
                    "serve",
                    str(gguf),
                    "--host",
                    "127.0.0.1",
                    "--port",
                    str(port),
                    "--ctx-size",
                    "256",
                    "--no-prefix-cache",
                ],
                cwd=str(env.workdir),
                env=env.env_dict(),
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            try:
                base_url = f"http://127.0.0.1:{port}"
                health = _wait_for_health(base_url, proc)
                pc = health.get("prefix_cache", {})
                self.assertIs(
                    pc.get("enabled"),
                    False,
                    f"`--no-prefix-cache` must disable prefix_cache.enabled: {health!r}",
                )
            finally:
                _stop_proc(proc)

    @r1_r4_meta(tier=1, req="R4", feature_id="F7", test_id="T1-R4-F7-04")
    def test_engine_probe_json_reports_cpu_isa_threads_and_honest_gpu_status(self) -> None:
        """engine probe --json reports measured CPU ISA, physical core/thread counts, and honest GPU/Vulkan status."""
        with IsolatedEnv("t1_r4_f7_04") as env:
            data = run_cli(["engine", "probe", "--json"], env=env).assert_ok().json()
            hw = data.get("hardware", {})
            self.assertTrue(hw.get("cpu_isa"), f"Missing cpu_isa in hardware probe: {data!r}")
            self.assertGreater(int(hw.get("cpu_cores", 0)), 0, f"Expected cpu_cores > 0: {data!r}")
            self.assertIn("vulkan_available", hw, data)

            backends = data.get("pure_rust_backends", [])
            self.assertIsInstance(backends, list)
            by_kind = {b.get("kind"): b for b in backends if isinstance(b, dict)}
            self.assertIn("cpu-simd", by_kind)
            self.assertIs(by_kind["cpu-simd"].get("available"), True)
            selected = data.get("selected_pure_rust_backend")
            self.assertIn(selected, by_kind, f"selected_pure_rust_backend {selected!r} missing from {by_kind}")
            self.assertIs(by_kind[selected].get("available"), True, f"Selected backend {selected} not available")

    @r1_r4_meta(tier=1, req="R4", feature_id="F7", test_id="T1-R4-F7-05")
    def test_autoconfig_detects_selfware_rust_native_without_llama_server_on_path(self) -> None:
        """autoconfig works against selfware-rust-native endpoint with zero llama-server binary on PATH."""
        class NativeMockHandler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, format: str, *args: Any) -> None:
                return

            def _send(self, code: int, obj: Any) -> None:
                raw = json.dumps(obj).encode("utf-8")
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def do_GET(self) -> None:
                if self.path == "/health":
                    self._send(
                        200,
                        {
                            "status": "ok",
                            "engine": "selfware-rust-native",
                            "engine_kind": "in-process-rust",
                            "neural_inference": True,
                            "is_stub": False,
                            "model": "functiongemma-270m-it",
                        },
                    )
                    return
                if self.path in ("/v1/models", "/models"):
                    self._send(
                        200,
                        {
                            "object": "list",
                            "data": [
                                {
                                    "id": "functiongemma-270m-it",
                                    "object": "model",
                                    "owned_by": "selfware-rust-native",
                                    "context_length": 32768,
                                }
                            ],
                        },
                    )
                    return
                self._send(404, {"error": "not found"})

            def do_POST(self) -> None:
                n = int(self.headers.get("Content-Length", "0") or "0")
                raw = self.rfile.read(n) if n > 0 else b"{}"
                body = json.loads(raw.decode("utf-8"))
                if body.get("stream"):
                    c1 = {
                        "id": "cmpl-1",
                        "object": "chat.completion.chunk",
                        "model": "functiongemma-270m-it",
                        "choices": [{"index": 0, "delta": {"role": "assistant", "content": "HELLO_SELFWARE"}, "finish_reason": None}],
                    }
                    c2 = {
                        "id": "cmpl-1",
                        "object": "chat.completion.chunk",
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
                has_tools = bool(body.get("tools"))
                msg: Dict[str, Any] = {"role": "assistant", "content": "HELLO_SELFWARE"}
                if has_tools:
                    msg = {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [
                            {
                                "id": "call_1",
                                "type": "function",
                                "function": {"name": "get_time", "arguments": '{"city":"Tokyo"}'},
                            }
                        ],
                    }
                self._send(
                    200,
                    {
                        "id": "cmpl-1",
                        "object": "chat.completion",
                        "model": "functiongemma-270m-it",
                        "choices": [{"index": 0, "message": msg, "finish_reason": "stop"}],
                    },
                )

        with IsolatedEnv("t1_r4_f7_05") as env, LocalHttpServer(NativeMockHandler) as srv:
            empty_path = env.workdir / "empty_path"
            empty_path.mkdir(parents=True, exist_ok=True)
            res = run_cli(
                ["auto-config", "--endpoint", f"{srv.base_url}/v1", "--toml"],
                env=env,
                extra_env={"PATH": str(empty_path)},
            ).assert_ok("autoconfig must succeed without llama-server on PATH")
            self.assertIn("endpoint =", res.stdout)
            self.assertIn("functiongemma-270m-it", res.stdout)
            lower = res.stdout.lower()
            self.assertTrue(
                "selfware-rust-native" in lower or "in-process" in lower or "inprocessrust" in lower,
                f"autoconfig must identify selfware-rust-native backend (not Unknown):\n{res.stdout}",
            )

    @r1_r4_meta(tier=1, req="R4", feature_id="F8", test_id="T1-R4-F8-01")
    def test_guide_enable_gemma_positional_subcommand(self) -> None:
        """selfware guide enable gemma --yes --json routes positional slug, enforces pinned BOOT_MODELS SHA-256 on unverified overrides, and configures FunctionGemma cleanly."""
        with IsolatedEnv("t1_r4_f8_01") as env:
            micro_gguf = _make_loadable_micro_gemma3_gguf(
                env.boot_dir / "micro_functiongemma.gguf",
                name="functiongemma-270m-it",
                context_length=32768,
            )
            before_pids = _snapshot_boot_port_pids()
            self.addCleanup(_cleanup_new_boot_port_listeners, before_pids)

            cat_json = run_cli(["guide", "--models", "--json"], env=env).assert_ok().json()
            self.assertTrue(
                any(
                    m.get("slug") == "gemma" and m.get("model_id") == "boot-assistant"
                    for m in cat_json.get("models", [])
                ),
                cat_json,
            )

            # Positional `guide enable gemma --yes --json` parses cleanly and enforces pinned SHA-256
            # verification (refusing header-only synthetic GGUF overrides without publishing config).
            unpinned_cfg = env.workdir / "unpinned_selfware.toml"
            res = run_cli(
                ["--config", str(unpinned_cfg), "guide", "enable", "gemma", "--yes", "--json"],
                env=env,
                extra_env={
                    "SELFWARE_BOOT_MODEL": str(micro_gguf),
                    "SELFWARE_NATIVE_ENGINE": "1",
                },
                timeout_s=60.0,
            )
            self.assertNotEqual(res.returncode, 0, "Unpinned header-only SELFWARE_BOOT_MODEL must fail closed")
            self.assertNotEqual(res.returncode, 2, f"`guide enable gemma` rejected by clap: {res.stderr}")
            combined = (res.stdout + "\n" + res.stderr).lower()
            self.assertIn("refusing unverified boot-assistant model override", combined)
            self.assertIn("guide --use gemma", combined)
            self.assertFalse(unpinned_cfg.exists(), "Failed `guide enable gemma` must not persist config")

            # Shadowed positional `guide enable gemma --yes --json` emits structured JSON envelope for `gemma`.
            shadow_dir = env.workdir / "shadow_ws"
            shadow_dir.mkdir(parents=True, exist_ok=True)
            (shadow_dir / "selfware.toml").write_text(
                'endpoint = "http://127.0.0.1:18888/v1"\nmodel = "boot-assistant"\n',
                encoding="utf-8",
            )
            shadow_res = run_cli(
                ["guide", "enable", "gemma", "--yes", "--json"],
                env=env,
                cwd=shadow_dir,
                timeout_s=30.0,
            )
            self.assertNotEqual(shadow_res.returncode, 0, "Shadowed config must fail closed")
            shadow_json = shadow_res.json()
            self.assertIs(shadow_json.get("ok"), False, shadow_json)
            self.assertEqual(shadow_json.get("slug"), "gemma", shadow_json)
            self.assertEqual(shadow_json.get("model_id"), "boot-assistant", shadow_json)
            self.assertIs(shadow_json.get("shadowed"), True, shadow_json)

            # Positive offline FunctionGemma endpoint configuration persistence via `auto-config --save`.
            cfg = env.workdir / "selfware.toml"
            with MockCanaryOpenAIServer(
                model_id="functiongemma-270m-it",
                mode="valid_completion",
                completion_text="FG_GUIDE_READY",
            ) as srv:
                run_cli(
                    ["auto-config", "--endpoint", srv.endpoint_v1, "--save"],
                    env=env,
                    timeout_s=30.0,
                ).assert_ok("`selfware auto-config --save` must persist FunctionGemma config")
            self.assertTrue(cfg.is_file(), f"Expected FunctionGemma config persisted at {cfg}")
            cfg_text = cfg.read_text(encoding="utf-8")
            self.assertIn("functiongemma-270m-it", cfg_text.lower())

    @r1_r4_meta(tier=1, req="R4", feature_id="F8", test_id="T1-R4-F8-02")
    def test_headless_p_day0_rescue_when_primary_down(self) -> None:
        """Headless `selfware -p` engages Day-0 rescue when primary endpoint is down and rescue endpoint is live."""
        with IsolatedEnv("t1_r4_f8_02") as env, MockCanaryOpenAIServer(
            model_id="functiongemma-270m-it",
            mode="valid_completion",
            completion_text="DAY0_RESCUE_P_OK",
        ) as rescue:
            dead_port = unused_loopback_port()
            cfg = env.workdir / "selfware.toml"
            cfg.write_text(
                f'endpoint = "http://127.0.0.1:{dead_port}/v1"\n'
                'model = "functiongemma-270m-it"\n'
                "max_tokens = 256\n"
                "context_length = 8192\n",
                encoding="utf-8",
            )
            run_cli(["access", "set", "trust", str(cfg), "--apply", "--json"], env=env).assert_ok()

            res = run_cli(
                ["--config", str(cfg), "-p", "Say DAY0_RESCUE_P_OK", "--output-format", "json"],
                env=env,
                extra_env={
                    "SELFWARE_FUNCTIONGEMMA_SCOUT": "1",
                    "SELFWARE_ENDPOINT_FALLBACK": "1",
                    "SELFWARE_FALLBACK_ENDPOINT": rescue.endpoint_v1,
                },
                timeout_s=30.0,
            ).assert_ok("Headless -p must recover via Day-0 rescue endpoint")
            data = res.json()
            self.assertEqual(data.get("outcome"), "completed", data)
            self.assertGreaterEqual(
                len([r for r in rescue.requests if "chat/completions" in str(r.get("path"))]),
                1,
                f"Expected rescue endpoint to handle completion: {rescue.requests!r}",
            )

    @r1_r4_meta(tier=1, req="R4", feature_id="F8", test_id="T1-R4-F8-03")
    def test_headless_run_day0_rescue_parity(self) -> None:
        """Headless `selfware run` achieves Day-0 rescue parity with `-p` when primary endpoint is down."""
        with IsolatedEnv("t1_r4_f8_03") as env, MockCanaryOpenAIServer(
            model_id="functiongemma-270m-it",
            mode="valid_completion",
            completion_text="DAY0_RESCUE_RUN_OK",
        ) as rescue:
            dead_port = unused_loopback_port()
            cfg = env.workdir / "selfware.toml"
            cfg.write_text(
                f'endpoint = "http://127.0.0.1:{dead_port}/v1"\n'
                'model = "functiongemma-270m-it"\n'
                "max_tokens = 256\n"
                "context_length = 8192\n",
                encoding="utf-8",
            )
            run_cli(["access", "set", "trust", str(cfg), "--apply", "--json"], env=env).assert_ok()

            res = run_cli(
                ["--config", str(cfg), "run", "Say DAY0_RESCUE_RUN_OK", "--output-format", "json"],
                env=env,
                extra_env={
                    "SELFWARE_FUNCTIONGEMMA_SCOUT": "1",
                    "SELFWARE_ENDPOINT_FALLBACK": "1",
                    "SELFWARE_FALLBACK_ENDPOINT": rescue.endpoint_v1,
                },
                timeout_s=30.0,
            ).assert_ok("Headless `run` must recover via Day-0 rescue endpoint")
            data = res.json()
            self.assertEqual(data.get("outcome"), "completed", data)
            self.assertGreaterEqual(
                len([r for r in rescue.requests if "chat/completions" in str(r.get("path"))]),
                1,
                f"Expected rescue endpoint to handle `run` completion: {rescue.requests!r}",
            )

    @r1_r4_meta(tier=1, req="R4", feature_id="F8", test_id="T1-R4-F8-04")
    def test_ci_workflow_cross_os_matrix_and_metal_coverage(self) -> None:
        """.github/workflows/ci.yml covers run_docker_os_matrix.sh, windows-2022, windows-11-arm, ubuntu-24.04-arm, and macos-15 Metal check."""
        ci_yml = (REPO_ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        for needle in (
            "run_docker_os_matrix.sh",
            "windows-2022",
            "windows-11-arm",
            "ubuntu-24.04-arm",
            "macos-15",
        ):
            self.assertIn(needle, ci_yml, f".github/workflows/ci.yml missing required cross-OS leg `{needle}`")
        self.assertTrue(
            "metal" in ci_yml.lower() or "apple-metal" in ci_yml.lower(),
            ".github/workflows/ci.yml missing explicit macOS Metal verification step",
        )

    @r1_r4_meta(tier=1, req="R4", feature_id="F8", test_id="T1-R4-F8-05")
    def test_engine_packs_plan_and_native_bench_cross_os_contract(self) -> None:
        """engine packs/plan and benches/native_engine.rs satisfy cross-OS compatibility contract."""
        with IsolatedEnv("t1_r4_f8_05") as env:
            packs = run_cli(["engine", "packs", "--json"], env=env).assert_ok().json()
            self.assertIsInstance(packs, list)
            self.assertGreaterEqual(len(packs), 1)
            oses = {str(p.get("os", "")).lower() for p in packs if isinstance(p, dict)}
            self.assertTrue(bool(oses & {"linux", "macos", "windows"}), f"Expected OS targets in packs: {oses}")

            for model_id in ("boot-assistant", "lfm3-1.7b-gsq-1gb"):
                plan = run_cli(["engine", "plan", model_id, "--json"], env=env).assert_ok().json()
                self.assertIn("backend", plan)
                self.assertIn("context_length", plan)

        bench_src = (REPO_ROOT / "benches" / "native_engine.rs").read_text(encoding="utf-8")
        self.assertNotIn(
            'const CACHED_FUNCTIONGEMMA_PATH: &str =\n    "/Users/ivo/',
            bench_src,
            "benches/native_engine.rs must not hardcode developer `/Users/ivo/` path without cross-OS resolution",
        )
        self.assertNotIn(
            '"/Users/ivo/',
            bench_src,
            "benches/native_engine.rs must resolve FunctionGemma GGUF cross-platform (no hardcoded `/Users/ivo/` path)",
        )
