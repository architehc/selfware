"""Tier 1 Happy-Path Opaque-Box Tests — Requirement R1: Docker & Podman Support (F1, F2)."""

from __future__ import annotations

import json
import os
import subprocess
import unittest
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

from tests.e2e_suite.r1_r4_harness import (
    REPO_ROOT,
    FakeContainerRuntimeBin,
    IsolatedEnv,
    MockCanaryOpenAIServer,
    r1_r4_meta,
    resolve_selfware_bin,
    run_cli,
    run_python_script,
    run_shell_script,
)


def _rt_env(
    rt: FakeContainerRuntimeBin,
    extra: Optional[Dict[str, Optional[str]]] = None,
) -> Dict[str, Optional[str]]:
    return rt.env_overrides(extra=extra)


def _init_hermetic_workspace(env: IsolatedEnv, endpoint_v1: str = "http://127.0.0.1:1/v1") -> Path:
    """Create a minimal trusted git repo + selfware.toml inside `env.workdir`."""
    cfg_path = env.workdir / "selfware.toml"
    wd = str(env.workdir.resolve())
    cfg_path.write_text(
        f'endpoint = "{endpoint_v1}"\n'
        'model = "mock-r1-model"\n'
        "max_tokens = 1024\n"
        "context_length = 8192\n"
        "temperature = 0.0\n\n"
        "[safety]\n"
        f'allowed_paths = {json.dumps(["./**", wd, f"{wd}/**"])}\n'
        'denied_paths = ["**/.env", "**/.env.*", "**/.ssh/**"]\n\n'
        "[agent]\n"
        "max_iterations = 4\n"
        "native_function_calling = true\n",
        encoding="utf-8",
    )
    run_env = env.env_dict()
    for git_args in (
        ["git", "init"],
        ["git", "config", "user.email", "r1-e2e@selfware.test"],
        ["git", "config", "user.name", "Selfware R1 E2E"],
        ["git", "add", "selfware.toml"],
        ["git", "commit", "-m", "init r1 workspace"],
    ):
        subprocess.run(
            git_args,
            cwd=str(env.workdir),
            env=run_env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            check=True,
        )
    run_cli(["trust", str(cfg_path)], env=env, cwd=env.workdir).assert_ok("trust workspace config")
    return cfg_path


def _mcp_tools_call(
    env: IsolatedEnv,
    cfg_path: Path,
    tool_name: str,
    arguments: Dict[str, Any],
    *,
    extra_env: Optional[Dict[str, Optional[str]]] = None,
    allow_destructive: bool = True,
) -> Tuple[Dict[str, Any], str]:
    """Execute one MCP stdio JSON-RPC tools/call against `selfware mcp-server`."""
    bin_path = resolve_selfware_bin()
    merged_env = dict(extra_env or {})
    if allow_destructive:
        merged_env["SELFWARE_MCP_ALLOW_DESTRUCTIVE"] = "1"
    run_env = env.env_dict(extra_env=merged_env)
    requests = [
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "r1-e2e", "version": "1.0.0"},
            },
        },
        {"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}},
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": tool_name, "arguments": arguments},
        },
        {"jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": {}},
    ]
    stdin_payload = "\n".join(json.dumps(r) for r in requests) + "\n"
    proc = subprocess.run(
        [
            str(bin_path),
            "--quiet",
            "--config",
            str(cfg_path),
            "--workdir",
            str(env.workdir),
            "mcp-server",
        ],
        cwd=str(env.workdir),
        env=run_env,
        input=stdin_payload,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=30.0,
        check=False,
    )
    if proc.returncode != 0:
        raise AssertionError(
            f"mcp-server exited {proc.returncode}\nstdout={proc.stdout}\nstderr={proc.stderr}"
        )
    by_id: Dict[int, Dict[str, Any]] = {}
    for line in proc.stdout.splitlines():
        s = line.strip()
        if not s.startswith("{"):
            continue
        msg = json.loads(s)
        if isinstance(msg.get("id"), int):
            by_id[int(msg["id"])] = msg
    if 2 not in by_id:
        raise AssertionError(f"Missing JSON-RPC response for tools/call id=2: {proc.stdout}")
    return by_id[2], proc.stderr


def _detect_runtime_via_shell(env: IsolatedEnv, extra_env: Dict[str, Optional[str]]) -> Tuple[int, str, str]:
    sh_path = REPO_ROOT / "scripts" / "container_runtime.sh"
    run_env = env.env_dict(extra_env=extra_env)
    proc = subprocess.run(
        ["bash", "-c", f'source "{sh_path}" && detect_container_runtime'],
        cwd=str(REPO_ROOT),
        env=run_env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=15.0,
        check=False,
    )
    return proc.returncode, proc.stdout.strip(), proc.stderr.strip()


class TestTier1R1Containers(unittest.TestCase):
    # ------------------------------------------------------------------
    # F1: Container Runtime Auto-Detection & Daemon Liveness (5 tests)
    # ------------------------------------------------------------------

    @r1_r4_meta(tier=1, req="R1", feature_id="F1", test_id="T1-R1-F1-01")
    def test_auto_selects_healthy_docker_when_both_healthy(self) -> None:
        with IsolatedEnv("t1_r1_f1_01") as env:
            with FakeContainerRuntimeBin(
                present_bins=("docker", "podman", "podman-compose"),
                root_dir=env.root,
            ) as rt:
                cfg = _init_hermetic_workspace(env)
                extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "auto"})

                rc, out, err = _detect_runtime_via_shell(env, extra)
                self.assertEqual(rc, 0, f"detect_container_runtime failed: {err}")
                self.assertEqual(out, "docker")

                rt.clear_invocations()
                resp, _ = _mcp_tools_call(
                    env,
                    cfg,
                    "container_run",
                    {"image": "alpine:3.21", "command": ["echo", "ok"], "detach": False, "rm": True},
                    extra_env=extra,
                )
                result = resp.get("result") or {}
                self.assertFalse(result.get("isError"), f"container_run failed: {resp}")
                docker_inv = rt.read_invocations("docker")
                podman_inv = rt.read_invocations("podman")
                self.assertTrue(
                    any(r["subcommand"] == "run" for r in docker_inv),
                    f"expected docker run invocation, got {docker_inv}",
                )
                self.assertFalse(
                    any(r["subcommand"] == "run" for r in podman_inv),
                    f"podman run must not execute when docker is healthy: {podman_inv}",
                )

    @r1_r4_meta(tier=1, req="R1", feature_id="F1", test_id="T1-R1-F1-02")
    def test_auto_falls_back_to_healthy_podman_when_docker_info_fails(self) -> None:
        with IsolatedEnv("t1_r1_f1_02") as env:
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
                cfg = _init_hermetic_workspace(env)
                extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "auto"})

                rc, out, err = _detect_runtime_via_shell(env, extra)
                self.assertEqual(rc, 0, f"expected podman fallback, got rc={rc}: {err}")
                self.assertEqual(out, "podman")

                rt.clear_invocations()
                resp, _ = _mcp_tools_call(
                    env,
                    cfg,
                    "container_run",
                    {"image": "alpine:3.21", "command": ["echo", "ok"], "detach": False, "rm": True},
                    extra_env=extra,
                )
                result = resp.get("result") or {}
                self.assertFalse(result.get("isError"), f"container_run fallback failed: {resp}")
                docker_inv = rt.read_invocations("docker")
                podman_inv = rt.read_invocations("podman")
                self.assertTrue(
                    any(r["subcommand"] == "info" for r in docker_inv),
                    "expected auto mode to probe docker info first",
                )
                self.assertFalse(
                    any(r["subcommand"] == "run" for r in docker_inv),
                    "unhealthy docker must never run containers",
                )
                self.assertTrue(
                    any(r["subcommand"] == "run" for r in podman_inv),
                    f"expected podman run fallback, got {podman_inv}",
                )

    @r1_r4_meta(tier=1, req="R1", feature_id="F1", test_id="T1-R1-F1-03")
    def test_explicit_podman_overrides_healthy_docker(self) -> None:
        with IsolatedEnv("t1_r1_f1_03") as env:
            with FakeContainerRuntimeBin(
                present_bins=("docker", "podman", "podman-compose"),
                root_dir=env.root,
            ) as rt:
                cfg = _init_hermetic_workspace(env)
                extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "podman"})

                rc, out, err = _detect_runtime_via_shell(env, extra)
                self.assertEqual(rc, 0, f"explicit podman failed: {err}")
                self.assertEqual(out, "podman")

                rt.clear_invocations()
                resp, _ = _mcp_tools_call(
                    env,
                    cfg,
                    "container_run",
                    {"image": "alpine:3.21", "command": ["echo", "ok"], "detach": False, "rm": True},
                    extra_env=extra,
                )
                result = resp.get("result") or {}
                self.assertFalse(result.get("isError"), f"explicit podman run failed: {resp}")
                self.assertEqual(
                    rt.read_invocations("docker"),
                    [],
                    "docker must not be probed or invoked when SELFWARE_CONTAINER_RUNTIME=podman",
                )
                self.assertTrue(any(r["subcommand"] == "run" for r in rt.read_invocations("podman")))

    @r1_r4_meta(tier=1, req="R1", feature_id="F1", test_id="T1-R1-F1-04")
    def test_doctor_reports_container_runtime_and_compose_readiness(self) -> None:
        with IsolatedEnv("t1_r1_f1_04") as env:
            with MockCanaryOpenAIServer(model_id="mock-r1-model", mode="valid_completion") as srv:
                with FakeContainerRuntimeBin(
                    present_bins=("podman", "podman-compose"),
                    root_dir=env.root,
                ) as rt:
                    cfg = _init_hermetic_workspace(env, endpoint_v1=srv.endpoint_v1)
                    extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "auto"})
                    rustup_home = os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup"))
                    cargo_home = os.environ.get("CARGO_HOME", str(Path.home() / ".cargo"))
                    if Path(rustup_home).is_dir():
                        extra["RUSTUP_HOME"] = rustup_home
                    if Path(cargo_home).is_dir():
                        extra["CARGO_HOME"] = cargo_home

                    res = run_cli(
                        ["--no-color", "--config", str(cfg), "--workdir", str(env.workdir), "doctor"],
                        env=env,
                        cwd=env.workdir,
                        extra_env=extra,
                    )
                    res.assert_ok("selfware doctor must succeed with healthy podman/compose and mock LLM endpoint")
                    out_low = res.stdout.lower()
                    self.assertIn("container tools:", out_low, res.stdout)
                    podman_lines = [ln for ln in out_low.splitlines() if "podman" in ln]
                    self.assertTrue(
                        any("[pass]" in ln and "podman" in ln for ln in podman_lines),
                        f"expected [PASS] podman line in doctor output:\n{res.stdout}",
                    )
                    self.assertTrue(
                        any("[pass]" in ln and "compose" in ln for ln in podman_lines),
                        f"expected [PASS] podman compose / podman-compose line in doctor output:\n{res.stdout}",
                    )
                    self.assertTrue(
                        any(
                            "[pass]" in ln and "container runtime (active)" in ln
                            for ln in out_low.splitlines()
                        ),
                        f"expected [PASS] container runtime (active) line in doctor output:\n{res.stdout}",
                    )
                    podman_inv = rt.read_invocations("podman")
                    subcmds = {r["subcommand"] for r in podman_inv}
                    self.assertIn("info", subcmds, podman_inv)

    @r1_r4_meta(tier=1, req="R1", feature_id="F1", test_id="T1-R1-F1-05")
    def test_sandbox_container_tool_execution_uses_detected_runtime_shim(self) -> None:
        with IsolatedEnv("t1_r1_f1_05") as env:
            with MockCanaryOpenAIServer(
                mode="valid_tool_call",
                tool_name="shell_exec",
                tool_args={"command": "echo sandbox_probe"},
                completion_text="SANDBOX_DONE",
            ) as srv:
                with FakeContainerRuntimeBin(
                    present_bins=("podman",),
                    root_dir=env.root,
                ) as rt:
                    rt.set_command_result("podman", "run", exit_code=0, stdout="sandbox_probe")
                    cfg = _init_hermetic_workspace(env, endpoint_v1=srv.endpoint_v1)
                    (env.workdir / ".claude").mkdir(exist_ok=True)
                    (env.workdir / ".claude" / "secret.txt").write_text("do_not_expose\n", encoding="utf-8")
                    srv.queue_modes(["valid_tool_call", "valid_completion"])

                    extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "auto"})
                    res = run_cli(
                        [
                            "--no-color",
                            "--ascii",
                            "--config",
                            str(cfg),
                            "--workdir",
                            str(env.workdir),
                            "--yolo",
                            "--unattended",
                            "--sandbox",
                            "--sandbox-image",
                            "alpine:3.21",
                            "-p",
                            "Run echo sandbox_probe via shell_exec.",
                        ],
                        env=env,
                        cwd=env.workdir,
                        extra_env=extra,
                        timeout_s=30.0,
                    )
                    res.assert_ok("headless --sandbox run failed")
                    runs = [r for r in rt.read_invocations("podman") if r["subcommand"] == "run"]
                    self.assertGreaterEqual(len(runs), 1, "expected sandbox shell_exec to invoke podman run")
                    argv = runs[0]["argv"]
                    self.assertIn("--rm", argv)
                    self.assertIn("--network", argv)
                    self.assertIn("none", argv)
                    self.assertIn("ALL", argv)
                    self.assertIn("alpine:3.21", argv)
                    self.assertTrue(
                        any("/workspace/.claude:ro" in tok for tok in argv),
                        f"expected .claude masked read-only in sandbox mount args: {argv}",
                    )

    # ------------------------------------------------------------------
    # F2: Podman Compose, SELinux/Rootless & Multi-Distro Matrix (5 tests)
    # ------------------------------------------------------------------

    @r1_r4_meta(tier=1, req="R1", feature_id="F2", test_id="T1-R1-F2-01")
    def test_run_docker_validation_sh_with_podman_shim(self) -> None:
        with IsolatedEnv("t1_r1_f2_01") as env:
            with FakeContainerRuntimeBin(
                present_bins=("podman", "podman-compose"),
                root_dir=env.root,
            ) as rt:
                extra = rt.env_overrides(
                    extra={"SELFWARE_CONTAINER_RUNTIME": "auto", "SELFWARE_MIN_FREE_DISK_MB": "100"}
                )
                res = run_shell_script(
                    "tests/run_docker_validation.sh",
                    [],
                    env=env,
                    extra_env=extra,
                    timeout_s=30.0,
                )
                res.assert_ok("run_docker_validation.sh with podman shim failed")
                self.assertIn("Runtime:    podman", res.stdout)
                podman_inv = rt.read_invocations("podman")
                subcmds = [r["subcommand"] for r in podman_inv]
                self.assertIn("build", subcmds)
                self.assertIn("run", subcmds)
                self.assertIn("image rm", subcmds)
                build_rec = next(r for r in podman_inv if r["subcommand"] == "build")
                self.assertIn("--format", build_rec["argv"])
                self.assertIn("docker", build_rec["argv"])

    @r1_r4_meta(tier=1, req="R1", feature_id="F2", test_id="T1-R1-F2-02")
    def test_run_docker_os_matrix_sh_podman_flags_and_4os_receipts(self) -> None:
        with IsolatedEnv("t1_r1_f2_02") as env:
            with FakeContainerRuntimeBin(
                present_bins=("podman", "podman-compose"),
                root_dir=env.root,
            ) as rt:
                receipt_dir = env.workdir / "os_matrix_receipts"
                extra = rt.env_overrides(
                    extra={"SELFWARE_CONTAINER_RUNTIME": "auto", "SELFWARE_MIN_FREE_DISK_MB": "100"}
                )
                res = run_shell_script(
                    "tests/run_docker_os_matrix.sh",
                    ["--receipt-dir", str(receipt_dir)],
                    env=env,
                    extra_env=extra,
                    timeout_s=45.0,
                )
                res.assert_ok("run_docker_os_matrix.sh with podman shim failed")
                self.assertIn("Runtime:     podman", res.stdout)
                self.assertIn("PASS (4/4 OS targets green)", res.stdout)

                expected_targets = {
                    "debian-12": "glibc",
                    "ubuntu-24.04": "glibc",
                    "fedora-41": "glibc",
                    "alpine-3.21": "musl",
                }
                for target, expected_libc in expected_targets.items():
                    rfp = receipt_dir / f"{target}.json"
                    self.assertTrue(rfp.is_file(), f"missing receipt for {target}: {rfp}")
                    data = json.loads(rfp.read_text(encoding="utf-8"))
                    self.assertEqual(data["runtime"], "podman")
                    self.assertEqual(data["binary_linkage"]["libc_family"], expected_libc)

                podman_runs = [r for r in rt.read_invocations("podman") if r["subcommand"] == "run"]
                self.assertEqual(len(podman_runs), 4)
                if hasattr(os, "geteuid") and os.geteuid() != 0:
                    self.assertTrue(
                        all(r["has_userns_keep_id"] for r in podman_runs),
                        f"expected --userns=keep-id on rootless podman runs: {podman_runs}",
                    )
                if os.uname().sysname == "Linux" and Path("/sys/fs/selinux/enforce").is_file():
                    if Path("/sys/fs/selinux/enforce").read_text(encoding="utf-8").strip() == "1":
                        self.assertTrue(all(r["has_selinux_z"] for r in podman_runs))

    @r1_r4_meta(tier=1, req="R1", feature_id="F2", test_id="T1-R1-F2-03")
    def test_podman_compose_v47_subcommand_fallback_when_podman_compose_absent(self) -> None:
        with IsolatedEnv("t1_r1_f2_03") as env:
            with FakeContainerRuntimeBin(
                present_bins=("podman",),
                root_dir=env.root,
            ) as rt:
                cfg = _init_hermetic_workspace(env)
                (env.workdir / "docker-compose.yml").write_text(
                    "services:\n  app:\n    image: alpine:3.21\n    command: [\"echo\", \"ok\"]\n",
                    encoding="utf-8",
                )
                extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "podman"})
                resp, _ = _mcp_tools_call(
                    env,
                    cfg,
                    "compose_up",
                    {"path": ".", "runtime": "podman", "detach": True},
                    extra_env=extra,
                )
                result = resp.get("result") or {}
                self.assertFalse(result.get("isError"), f"compose_up failed: {resp}")
                podman_inv = rt.read_invocations("podman")
                subcmds = [r["subcommand"] for r in podman_inv]
                self.assertIn("compose version", subcmds)
                self.assertTrue(
                    any(r["subcommand"] == "compose" and "up" in r["argv"] for r in podman_inv),
                    f"expected `podman compose ... up` invocation: {podman_inv}",
                )

    @r1_r4_meta(tier=1, req="R1", feature_id="F2", test_id="T1-R1-F2-04")
    def test_docker_cli_e2e_py_against_local_selfware_and_mock_server(self) -> None:
        selfware_bin = resolve_selfware_bin()
        with IsolatedEnv("t1_r1_f2_04") as env:
            receipt_path = env.workdir / "docker_cli_e2e_receipt.json"
            res = run_python_script(
                "tests/docker_cli_e2e.py",
                ["--binary", str(selfware_bin), "--json-out", str(receipt_path)],
                env=env,
                timeout_s=120.0,
            )
            res.assert_ok("tests/docker_cli_e2e.py failed against local selfware binary")
            self.assertTrue(receipt_path.is_file(), "docker_cli_e2e.py did not emit receipt JSON")
            receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
            self.assertEqual(receipt["overall_status"], "pass", receipt)
            self.assertEqual(receipt["summary"]["failed"], 0, receipt)
            self.assertGreaterEqual(receipt["summary"]["passed"], 9, receipt)
            check_names = {c["name"] for c in receipt.get("checks", [])}
            for expected in (
                "os_and_linkage",
                "mcp_server_stdio_jsonrpc",
                "headless_agent_tool_write",
                "safety_secret_read_blocked",
                "interactive_chat_pty_repl",
            ):
                self.assertIn(expected, check_names)

    @r1_r4_meta(tier=1, req="R1", feature_id="F2", test_id="T1-R1-F2-05")
    def test_run_containerenv_podman_containment_detection_contract(self) -> None:
        # 1. Verify tests/boundary_runtime.rs explicitly recognizes Podman `/run/.containerenv`
        br_src = (REPO_ROOT / "tests" / "boundary_runtime.rs").read_text(encoding="utf-8")
        self.assertIn("/.dockerenv", br_src)
        self.assertIn("/run/.containerenv", br_src)

        # 2. Exercise scripts/tests/test_docker_cli_e2e.py + scripts/boundary_lab/runtime_cli.py
        #    Podman detection, rootless/memory-swap, and socket paths (`podman.sock`).
        with IsolatedEnv("t1_r1_f2_05") as env:
            run_python_script(
                "scripts/tests/test_docker_cli_e2e.py",
                [],
                env=env,
                isolated_python=False,
                timeout_s=30.0,
            ).assert_ok("scripts/tests/test_docker_cli_e2e.py failed")

            with FakeContainerRuntimeBin(present_bins=("podman",), root_dir=env.root) as rt:
                probe_script = env.workdir / "probe_runtime_cli.py"
                probe_script.write_text(
                    "import json, sys\n"
                    "sys.path.insert(0, str(__import__('pathlib').Path.cwd() / 'scripts'))\n"
                    "from boundary_lab import runtime_cli\n"
                    "out = {\n"
                    "  'detected': runtime_cli.detect_container_runtime(),\n"
                    "  'is_podman': runtime_cli.is_podman('podman'),\n"
                    "  'rootless': runtime_cli.is_rootless_podman('podman'),\n"
                    "  'supports_swap': runtime_cli.supports_memory_swap('podman'),\n"
                    "  'sockets': list(runtime_cli.socket_paths()),\n"
                    "}\n"
                    "print(json.dumps(out))\n",
                    encoding="utf-8",
                )
                extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "auto"})
                res = run_python_script(
                    probe_script,
                    [],
                    env=env,
                    cwd=REPO_ROOT,
                    extra_env=extra,
                    isolated_python=False,
                ).assert_ok("runtime_cli probe failed")
                parsed = json.loads(res.stdout)
                self.assertEqual(parsed["detected"], "podman")
                self.assertTrue(parsed["is_podman"])
                self.assertIn("/run/podman/podman.sock", parsed["sockets"])
                if parsed["rootless"]:
                    self.assertFalse(parsed["supports_swap"])
