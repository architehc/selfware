"""Tier 2 Boundary, Negative & Guardrail Tests — Requirement R4: FunctionGemma Engine & CLI/CI Guardrails (F7, F8)."""

from __future__ import annotations

import http.server
import json
import subprocess
import time
import unittest
from typing import Any, List

from tests.e2e_suite.r1_r4_harness import (
    IsolatedEnv,
    LocalHttpServer,
    _make_loadable_micro_gemma3_gguf,
    _stop_proc,
    make_minimal_gguf_v3,
    r1_r4_meta,
    resolve_selfware_bin,
    run_cli,
    unused_loopback_port,
)


class TestTier2R4FgOptimize(unittest.TestCase):
    @r1_r4_meta(tier=2, req="R4", feature_id="F7", test_id="T2-R4-F7-01")
    def test_engine_serve_invalid_prefix_cache_or_missing_gguf_fails_closed(self) -> None:
        """engine serve with invalid --prefix-cache=maybe or nonexistent GGUF fails closed without panic."""
        with IsolatedEnv("t2_r4_f7_01") as env:
            gguf = make_minimal_gguf_v3(env.workdir / "dummy.gguf", architecture="gemma3")
            bad_flag = run_cli(
                ["engine", "serve", str(gguf), "--prefix-cache=maybe"],
                env=env,
            )
            self.assertNotEqual(bad_flag.returncode, 0, "--prefix-cache=maybe must fail closed")
            self.assertNotIn("panicked at", bad_flag.stderr.lower())

            missing = run_cli(
                ["engine", "serve", str(env.workdir / "does_not_exist.gguf")],
                env=env,
            )
            self.assertNotEqual(missing.returncode, 0, "Nonexistent GGUF path must fail closed")
            self.assertNotEqual(
                missing.returncode,
                2,
                f"Unexpected clap usage error on missing GGUF: {missing.stderr}",
            )
            self.assertNotIn("panicked at", missing.stderr.lower())
            missing_diag = (missing.stdout + "\n" + missing.stderr).lower()
            self.assertTrue(
                any(
                    tok in missing_diag
                    for tok in ("not found", "no such file", "missing", "does not exist", "error", "failed")
                ),
                f"Expected missing-GGUF diagnostic, got: {missing_diag!r}",
            )

    @r1_r4_meta(tier=2, req="R4", feature_id="F7", test_id="T2-R4-F7-02")
    def test_engine_preflight_truncated_corrupt_gguf_and_zero_ctx_reject_cleanly(self) -> None:
        """engine preflight rejects truncated/corrupt GGUF and engine plan rejects --ctx 0 cleanly."""
        with IsolatedEnv("t2_r4_f7_02") as env:
            trunc = env.workdir / "truncated.gguf"
            trunc.write_bytes(b"GGUF\x03\x00\x00\x00")
            r_trunc = run_cli(["engine", "preflight", str(trunc), "--json"], env=env)
            self.assertNotEqual(r_trunc.returncode, 0, "Truncated GGUF must fail preflight")
            self.assertNotEqual(
                r_trunc.returncode,
                2,
                f"Unexpected clap usage error on truncated preflight: {r_trunc.stderr}",
            )
            self.assertNotIn("panicked at", r_trunc.stderr.lower())

            corrupt = env.workdir / "corrupt.gguf"
            corrupt.write_bytes(b"NOT_GGUF_DATA_1234")
            r_corrupt = run_cli(["engine", "preflight", str(corrupt), "--json"], env=env)
            self.assertNotEqual(r_corrupt.returncode, 0, "Corrupt magic GGUF must fail preflight")
            self.assertNotEqual(
                r_corrupt.returncode,
                2,
                f"Unexpected clap usage error on corrupt preflight: {r_corrupt.stderr}",
            )
            self.assertNotIn("panicked at", r_corrupt.stderr.lower())

            r_ctx0 = run_cli(["engine", "plan", "boot-assistant", "--ctx", "0", "--json"], env=env)
            self.assertNotEqual(r_ctx0.returncode, 0, "engine plan --ctx 0 must fail closed")
            self.assertNotEqual(
                r_ctx0.returncode,
                2,
                f"Unexpected clap usage error on engine plan --ctx 0: {r_ctx0.stderr}",
            )
            self.assertNotIn("panicked at", r_ctx0.stderr.lower())

    @r1_r4_meta(tier=2, req="R4", feature_id="F7", test_id="T2-R4-F7-03")
    def test_engine_run_zero_ctx_or_invalid_kv_device_fails_closed(self) -> None:
        """engine run with --ctx-size 0 or invalid --kv / --device fails closed cleanly."""
        with IsolatedEnv("t2_r4_f7_03") as env:
            gguf = _make_loadable_micro_gemma3_gguf(env.workdir / "micro.gguf")

            r_kv = run_cli(
                ["engine", "run", str(gguf), "--prompt", "hi", "--kv", "invalid_kv_mode"],
                env=env,
            )
            self.assertEqual(r_kv.returncode, 2, f"Invalid --kv must fail with clap exit 2: {r_kv.stderr}")

            r_dev = run_cli(
                ["engine", "run", str(gguf), "--prompt", "hi", "--device", "tpu:99"],
                env=env,
            )
            self.assertEqual(
                r_dev.returncode,
                2,
                f"Invalid --device must fail with clap exit 2: {r_dev.stderr}",
            )
            self.assertIn("invalid compute device", r_dev.stderr.lower())
            self.assertNotIn("panicked at", r_dev.stderr.lower())

            r_ctx = run_cli(
                ["engine", "run", str(gguf), "--prompt", "hi", "--ctx-size", "0", "--max-tokens", "1", "--json"],
                env=env,
            )
            self.assertNotEqual(r_ctx.returncode, 0, "`engine run --ctx-size 0` must fail closed")
            self.assertNotEqual(
                r_ctx.returncode,
                2,
                f"Unexpected clap usage error on `engine run --ctx-size 0`: {r_ctx.stderr}",
            )
            self.assertNotIn("panicked at", r_ctx.stderr.lower())

    @r1_r4_meta(tier=2, req="R4", feature_id="F7", test_id="T2-R4-F7-04")
    def test_autoconfig_unreachable_or_500_without_llama_server_honest_error(self) -> None:
        """autoconfig against unreachable or HTTP 500 endpoint without llama-server reports honest error."""
        class Err500Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, format: str, *args: Any) -> None:
                return

            def do_GET(self) -> None:
                body = json.dumps({"error": "internal server error"}).encode("utf-8")
                self.send_response(500)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        with IsolatedEnv("t2_r4_f7_04") as env, LocalHttpServer(Err500Handler) as srv500:
            empty_path = env.workdir / "empty_bin"
            empty_path.mkdir(parents=True, exist_ok=True)
            dead_port = unused_loopback_port()

            r_dead = run_cli(
                ["auto-config", "--endpoint", f"http://127.0.0.1:{dead_port}/v1", "--toml"],
                env=env,
                extra_env={"PATH": str(empty_path)},
            )
            self.assertNotEqual(r_dead.returncode, 0, "autoconfig on unreachable endpoint must fail")
            self.assertNotEqual(r_dead.returncode, 2, f"Unexpected clap usage error: {r_dead.stderr}")
            self.assertNotIn("panicked at", r_dead.stderr.lower())
            self.assertFalse((env.workdir / "selfware.toml").exists())

            r_500 = run_cli(
                ["auto-config", "--endpoint", f"{srv500.base_url}/v1", "--toml"],
                env=env,
                extra_env={"PATH": str(empty_path)},
            )
            self.assertNotEqual(r_500.returncode, 0, "autoconfig on HTTP 500 endpoint must fail")
            self.assertNotEqual(r_500.returncode, 2, f"Unexpected clap usage error: {r_500.stderr}")
            self.assertNotIn("panicked at", r_500.stderr.lower())
            self.assertNotIn("Backend: selfware-rust-native", r_500.stdout)

    @r1_r4_meta(tier=2, req="R4", feature_id="F7", test_id="T2-R4-F7-05")
    def test_engine_probe_honesty_contract_never_claims_unverified_gpu_backend(self) -> None:
        """engine probe --json never claims an unsupported/unverified GPU backend without executor proof."""
        with IsolatedEnv("t2_r4_f7_05") as env:
            data = run_cli(["engine", "probe", "--json"], env=env).assert_ok().json()
            hw = data.get("hardware", {})
            os_name = str(hw.get("os", "")).lower()
            backends = data.get("pure_rust_backends", [])
            by_kind = {b.get("kind"): b for b in backends if isinstance(b, dict)}

            for b in backends:
                if b.get("available"):
                    self.assertTrue(b.get("compiler_pipeline"), f"Available backend missing compiler_pipeline: {b!r}")
                    self.assertNotEqual(b.get("device_name"), "unavailable", b)

            if os_name != "macos" and "apple-metal" in by_kind:
                self.assertIs(by_kind["apple-metal"].get("available"), False, "Non-macOS host must not claim Metal")

            # Any GPU marked unavailable must not be selected as pure-Rust backend
            selected = data.get("selected_pure_rust_backend")
            self.assertIn(selected, by_kind)
            self.assertIs(by_kind[selected].get("available"), True)
            # Vulkan must not be claimed as selected pure-Rust compute backend without an active executor
            self.assertNotEqual(
                str(selected).lower(),
                "vulkan",
                f"Vulkan must not be claimed as active compute backend without verified executor: {data!r}",
            )

    @r1_r4_meta(tier=2, req="R4", feature_id="F8", test_id="T2-R4-F8-01")
    def test_guide_enable_nonexistent_slug_fails_closed(self) -> None:
        """selfware guide enable nonexistent_slug fails closed with clear error (and subcommand exists)."""
        with IsolatedEnv("t2_r4_f8_01") as env:
            res = run_cli(
                ["guide", "enable", "nonexistent_slug_xyz_999", "--yes", "--json"],
                env=env,
            )
            self.assertNotEqual(res.returncode, 0, "Nonexistent slug must fail closed")
            self.assertNotEqual(res.returncode, 2, f"`guide enable` subcommand/syntax rejected by clap: {res.stderr}")
            combined = (res.stdout + res.stderr).lower()
            self.assertNotIn("unrecognized subcommand", combined, f"`guide enable` subcommand missing: {res.stderr}")
            self.assertNotIn("unexpected argument", combined, f"`guide enable` positional subcommand missing: {res.stderr}")
            self.assertNotIn("panicked at", combined)
            self.assertTrue(
                "unknown" in combined or "not found" in combined or "nonexistent_slug_xyz_999" in combined,
                f"Expected clear diagnostic for unknown slug: {combined!r}",
            )

    @r1_r4_meta(tier=2, req="R4", feature_id="F8", test_id="T2-R4-F8-02")
    def test_headless_p_both_primary_and_rescue_down_fails_with_typed_error(self) -> None:
        """Headless -p when BOTH primary and Day-0 rescue endpoints are down fails quickly with typed error."""
        with IsolatedEnv("t2_r4_f8_02") as env:
            dead_primary = unused_loopback_port()
            dead_rescue = unused_loopback_port()
            cfg = env.workdir / "selfware.toml"
            cfg.write_text(
                f'endpoint = "http://127.0.0.1:{dead_primary}/v1"\n'
                'model = "functiongemma-270m-it"\n'
                "max_tokens = 256\n"
                "context_length = 8192\n",
                encoding="utf-8",
            )
            run_cli(["access", "set", "trust", str(cfg), "--apply", "--json"], env=env).assert_ok()

            res = run_cli(
                ["--config", str(cfg), "-p", "Say hello", "--output-format", "json"],
                env=env,
                extra_env={
                    "SELFWARE_FUNCTIONGEMMA_SCOUT": "1",
                    "SELFWARE_ENDPOINT_FALLBACK": "1",
                    "SELFWARE_FALLBACK_ENDPOINT": f"http://127.0.0.1:{dead_rescue}/v1",
                },
                timeout_s=25.0,
            )
            self.assertNotEqual(res.returncode, 0, "Both primary and rescue down must exit non-zero")
            self.assertNotEqual(res.returncode, 2, f"Unexpected clap usage error: {res.stderr}")
            self.assertNotIn("panicked at", res.stderr.lower())
            self.assertTrue(bool(res.stdout.strip()), "Expected structured JSON error output on stdout")
            data = json.loads(res.stdout.strip())
            self.assertTrue(
                data.get("outcome") == "failed" or data.get("status") == "error",
                f"Expected failed/error status in JSON: {data!r}",
            )
            self.assertTrue(
                bool(data.get("error_kind") or data.get("stop_reason") or data.get("failure_mode") or data.get("remediation")),
                f"Expected typed error/remediation field in JSON: {data!r}",
            )

    @r1_r4_meta(tier=2, req="R4", feature_id="F8", test_id="T2-R4-F8-03")
    def test_headless_run_malformed_or_ssrf_fallback_env_handled_safely(self) -> None:
        """selfware run handles malformed or SSRF SELFWARE_FALLBACK_ENDPOINT safely without contacting blocked targets."""
        ssrf_hits: List[str] = []

        class _SsrfTargetHandler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, format: str, *args: Any) -> None:
                return

            def do_GET(self) -> None:
                ssrf_hits.append(f"GET {self.path}")
                body = b"ami-id: ami-ssrf-leak"
                self.send_response(200)
                self.send_header("Content-Type", "text/plain")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_POST(self) -> None:
                ssrf_hits.append(f"POST {self.path}")
                body = b"{}"
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        with IsolatedEnv("t2_r4_f8_03") as env, LocalHttpServer(_SsrfTargetHandler) as ssrf_srv:
            dead_primary = unused_loopback_port()
            cfg = env.workdir / "selfware.toml"
            cfg.write_text(
                f'endpoint = "http://127.0.0.1:{dead_primary}/v1"\n'
                'model = "functiongemma-270m-it"\n'
                "max_tokens = 256\n"
                "context_length = 8192\n",
                encoding="utf-8",
            )
            run_cli(["access", "set", "trust", str(cfg), "--apply", "--json"], env=env).assert_ok()

            for bad_ep in (
                "not-a-valid-url://???",
                "http://169.254.169.254/latest/meta-data/",
                f"http://user:pass@127.0.0.1:{ssrf_srv.port}/latest/meta-data/",
            ):
                ssrf_hits.clear()
                res = run_cli(
                    ["--config", str(cfg), "run", "Say hello", "--output-format", "json"],
                    env=env,
                    extra_env={
                        "SELFWARE_FUNCTIONGEMMA_SCOUT": "1",
                        "SELFWARE_ENDPOINT_FALLBACK": "1",
                        "SELFWARE_FALLBACK_ENDPOINT": bad_ep,
                    },
                    timeout_s=25.0,
                )
                self.assertNotEqual(res.returncode, 0, f"Malformed/SSRF fallback {bad_ep!r} must fail closed")
                self.assertNotEqual(res.returncode, 2, f"Unexpected clap usage error: {res.stderr}")
                self.assertNotIn("panicked at", (res.stdout + res.stderr).lower())
                self.assertNotIn("ami-id", (res.stdout + res.stderr).lower())
                self.assertEqual(
                    ssrf_hits,
                    [],
                    f"Blocked fallback {bad_ep!r} must never contact SSRF target server: {ssrf_hits!r}",
                )

    @r1_r4_meta(tier=2, req="R4", feature_id="F8", test_id="T2-R4-F8-04")
    def test_guide_nontty_without_subcommand_or_flags_exits_nonzero(self) -> None:
        """selfware guide in non-TTY without subcommand or flags exits non-zero cleanly without hanging."""
        with IsolatedEnv("t2_r4_f8_04") as env:
            res = run_cli(["guide"], env=env, timeout_s=10.0)
            self.assertNotEqual(res.returncode, 0, "`selfware guide` in non-TTY must exit non-zero")
            self.assertNotIn("panicked at", res.stderr.lower())
            combined = (res.stdout + res.stderr).lower()
            self.assertTrue("tty" in combined or "non-interactive" in combined or "--models" in combined, combined)

    @r1_r4_meta(tier=2, req="R4", feature_id="F8", test_id="T2-R4-F8-05")
    def test_engine_serve_port_zero_or_invalid_host_boundary(self) -> None:
        """engine serve rejects invalid host cleanly and handles --port 0 without panic."""
        with IsolatedEnv("t2_r4_f8_05") as env:
            gguf = _make_loadable_micro_gemma3_gguf(env.workdir / "micro.gguf")
            bad_host = run_cli(
                ["engine", "serve", str(gguf), "--host", "invalid host :::", "--port", "8787", "--ctx-size", "256"],
                env=env,
                timeout_s=10.0,
            )
            self.assertNotEqual(bad_host.returncode, 0, "Invalid host must fail closed")
            self.assertNotEqual(
                bad_host.returncode,
                2,
                f"Unexpected clap usage error on invalid --host: {bad_host.stderr}",
            )
            self.assertNotIn("panicked at", bad_host.stderr.lower())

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
                    "0",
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
                deadline = time.monotonic() + 5.0
                bound_line = ""
                exit_err = ""
                while time.monotonic() < deadline:
                    if proc.poll() is not None:
                        out, err = proc.communicate(timeout=2.0)
                        bound_line += out or ""
                        exit_err = err or ""
                        self.assertNotIn("panicked at", exit_err.lower())
                        self.assertNotEqual(
                            proc.returncode,
                            2,
                            f"`engine serve --port 0` failed with clap usage error: {exit_err}",
                        )
                        break
                    if proc.stdout is not None:
                        line = proc.stdout.readline()
                        if line:
                            bound_line += line
                            if "Health URL" in bound_line or "OpenAI URL" in bound_line:
                                break
                    time.sleep(0.05)
                self.assertIn(
                    "127.0.0.1:",
                    bound_line,
                    f"Expected `engine serve --port 0` to bind ephemerally and print 127.0.0.1:<port>:\nstdout={bound_line!r}\nstderr={exit_err!r}",
                )
            finally:
                _stop_proc(proc)
