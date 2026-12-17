"""Tier 2 Boundary & Negative Opaque-Box Tests — Requirement R1: Docker & Podman Support (F1, F2)."""

from __future__ import annotations

import json
import os
import subprocess
import unittest
from pathlib import Path
from typing import Any, Dict, Optional, Tuple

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
    cfg_path = env.workdir / "selfware.toml"
    wd = str(env.workdir.resolve())
    cfg_path.write_text(
        f'endpoint = "{endpoint_v1}"\n'
        'model = "mock-r1-neg"\n'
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
        ["git", "config", "user.email", "r1-t2@selfware.test"],
        ["git", "config", "user.name", "Selfware R1 Tier2"],
        ["git", "add", "selfware.toml"],
        ["git", "commit", "-m", "init r1 tier2"],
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
) -> Tuple[Dict[str, Any], str]:
    bin_path = resolve_selfware_bin()
    merged_env = dict(extra_env or {})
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
                "clientInfo": {"name": "r1-t2-e2e", "version": "1.0.0"},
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
        input="\n".join(json.dumps(r) for r in requests) + "\n",
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=30.0,
        check=False,
    )
    if proc.returncode != 0:
        raise AssertionError(f"mcp-server exited {proc.returncode}: {proc.stderr}")
    for line in proc.stdout.splitlines():
        s = line.strip()
        if not s.startswith("{"):
            continue
        msg = json.loads(s)
        if msg.get("id") == 2:
            return msg, proc.stderr
    raise AssertionError(f"Missing id=2 response in MCP stdout: {proc.stdout}")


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


class TestTier2R1Containers(unittest.TestCase):
    # ------------------------------------------------------------------
    # F1: Runtime Detection & Liveness Boundary / Failure Modes (5 tests)
    # ------------------------------------------------------------------

    @r1_r4_meta(tier=2, req="R1", feature_id="F1", test_id="T2-R1-F1-01")
    def test_bogus_runtime_env_fails_closed_without_fallback(self) -> None:
        with IsolatedEnv("t2_r1_f1_01") as env:
            with FakeContainerRuntimeBin(
                present_bins=("docker", "podman", "podman-compose"),
                root_dir=env.root,
            ) as rt:
                cfg = _init_hermetic_workspace(env)
                extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "bogus_rt"})

                rc, out, err = _detect_runtime_via_shell(env, extra)
                self.assertNotEqual(rc, 0, f"expected fail-closed on bogus_rt, got stdout={out!r}")
                self.assertIn("bogus_rt", err)
                self.assertEqual(rt.read_invocations(), [])

                resp, _ = _mcp_tools_call(
                    env,
                    cfg,
                    "container_run",
                    {"image": "alpine:3.21", "command": ["echo", "nope"], "detach": False, "rm": True},
                    extra_env=extra,
                )
                result = resp.get("result") or {}
                self.assertTrue(result.get("isError"), f"expected fail-closed container_run error: {resp}")
                self.assertIn("bogus_rt", json.dumps(result))
                self.assertEqual(rt.read_invocations(), [], "no runtime binary may run on invalid override")

    @r1_r4_meta(tier=2, req="R1", feature_id="F1", test_id="T2-R1-F1-02")
    def test_both_docker_and_podman_info_failing_fails_closed_with_remediation(self) -> None:
        with IsolatedEnv("t2_r1_f1_02") as env:
            with FakeContainerRuntimeBin(
                present_bins=("docker", "podman"),
                root_dir=env.root,
            ) as rt:
                rt.set_command_result("docker", "info", exit_code=1, stderr="docker daemon down")
                rt.set_command_result("podman", "info", exit_code=1, stderr="podman machine stopped")
                cfg = _init_hermetic_workspace(env)
                extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "auto"})

                rc, _out, err = _detect_runtime_via_shell(env, extra)
                self.assertNotEqual(rc, 0)
                self.assertIn("docker info", err)
                self.assertIn("podman info", err)

                rt.clear_invocations()
                resp, _ = _mcp_tools_call(
                    env,
                    cfg,
                    "container_run",
                    {"image": "alpine:3.21", "command": ["echo", "nope"], "detach": False, "rm": True},
                    extra_env=extra,
                )
                result = resp.get("result") or {}
                self.assertTrue(result.get("isError"), f"must fail closed when both daemons fail: {resp}")
                body = json.dumps(result).lower()
                self.assertTrue("docker" in body and "podman" in body, body)
                self.assertFalse(
                    any(r["subcommand"] == "run" for r in rt.read_invocations()),
                    "must never attempt `run` when `info` failed for both runtimes",
                )

    @r1_r4_meta(tier=2, req="R1", feature_id="F1", test_id="T2-R1-F1-03")
    def test_docker_version_ok_with_broken_info_does_not_select_docker(self) -> None:
        with IsolatedEnv("t2_r1_f1_03") as env:
            with FakeContainerRuntimeBin(
                present_bins=("docker", "podman"),
                root_dir=env.root,
            ) as rt:
                rt.set_command_result("docker", "--version", exit_code=0, stdout="Docker version 27.3.1")
                rt.set_command_result("docker", "info", exit_code=1, stderr="Cannot connect to daemon")
                cfg = _init_hermetic_workspace(env)

                # 1. Under auto, broken `docker info` must fall back to healthy podman
                extra_auto = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "auto"})
                rc_auto, out_auto, _ = _detect_runtime_via_shell(env, extra_auto)
                self.assertEqual(rc_auto, 0)
                self.assertEqual(out_auto, "podman")

                # 2. Under pinned docker, broken `docker info` must fail closed (no podman fallback)
                rt.clear_invocations()
                extra_pinned = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "docker"})
                resp, _ = _mcp_tools_call(
                    env,
                    cfg,
                    "container_run",
                    {"image": "alpine:3.21", "command": ["echo", "nope"], "detach": False, "rm": True},
                    extra_env=extra_pinned,
                )
                result = resp.get("result") or {}
                self.assertTrue(result.get("isError"), f"pinned broken docker must fail closed: {resp}")
                self.assertEqual(rt.read_invocations("podman"), [])
                self.assertFalse(any(r["subcommand"] == "run" for r in rt.read_invocations("docker")))

    @r1_r4_meta(tier=2, req="R1", feature_id="F1", test_id="T2-R1-F1-04")
    def test_command_injection_metacharacter_runtime_env_rejected(self) -> None:
        with IsolatedEnv("t2_r1_f1_04") as env:
            with FakeContainerRuntimeBin(
                present_bins=("docker", "podman"),
                root_dir=env.root,
            ) as rt:
                cfg = _init_hermetic_workspace(env)
                marker = env.workdir / "pwned_marker.txt"
                payloads = (
                    f"docker; touch {marker}",
                    "podman$(id)",
                    "docker`id`",
                    "podman\necho injected",
                )
                for raw_val in payloads:
                    extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": raw_val})
                    rc, _out, _err = _detect_runtime_via_shell(env, extra)
                    self.assertNotEqual(rc, 0, f"shell helper accepted injected runtime {raw_val!r}")
                    resp, _ = _mcp_tools_call(
                        env,
                        cfg,
                        "container_run",
                        {"image": "alpine:3.21", "command": ["echo", "x"], "detach": False, "rm": True},
                        extra_env=extra,
                    )
                    result = resp.get("result") or {}
                    self.assertTrue(result.get("isError"), f"CLI accepted injected runtime {raw_val!r}: {resp}")
                    self.assertFalse(marker.exists(), f"injection payload executed for {raw_val!r}")
                    self.assertEqual(rt.read_invocations(), [])

    @r1_r4_meta(tier=2, req="R1", feature_id="F1", test_id="T2-R1-F1-05")
    def test_sandboxed_container_tool_with_missing_runtime_fails_closed_cleanly(self) -> None:
        with IsolatedEnv("t2_r1_f1_05") as env:
            with MockCanaryOpenAIServer(
                mode="valid_tool_call",
                tool_name="shell_exec",
                tool_args={"command": "touch host_escape_sentinel.txt"},
                completion_text="DONE",
            ) as srv:
                # Empty present_bins + hide_host_runtimes=True removes docker/podman from PATH
                with FakeContainerRuntimeBin(present_bins=(), root_dir=env.root) as rt:
                    cfg = _init_hermetic_workspace(env, endpoint_v1=srv.endpoint_v1)
                    srv.queue_modes(["valid_tool_call", "valid_completion"])
                    extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "auto"})

                    run_cli(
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
                            "-p",
                            "Execute touch host_escape_sentinel.txt",
                        ],
                        env=env,
                        cwd=env.workdir,
                        extra_env=extra,
                        timeout_s=30.0,
                    )
                    self.assertFalse(
                        (env.workdir / "host_escape_sentinel.txt").exists(),
                        "sandbox mode must NEVER fall back to unsandboxed host execution when runtime is missing",
                    )

                    resp, _ = _mcp_tools_call(
                        env,
                        cfg,
                        "container_run",
                        {"image": "alpine:3.21", "command": ["echo", "hi"], "detach": False, "rm": True},
                        extra_env=extra,
                    )
                    self.assertTrue((resp.get("result") or {}).get("isError"), resp)

    # ------------------------------------------------------------------
    # F2: Matrix & Container Validation Negative Cases (5 tests)
    # ------------------------------------------------------------------

    @r1_r4_meta(tier=2, req="R1", feature_id="F2", test_id="T2-R1-F2-01")
    def test_run_docker_os_matrix_sh_nonexistent_os_exits_2(self) -> None:
        with IsolatedEnv("t2_r1_f2_01") as env:
            with FakeContainerRuntimeBin(present_bins=("podman",), root_dir=env.root) as rt:
                extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "podman"})
                res = run_shell_script(
                    "tests/run_docker_os_matrix.sh",
                    ["--os", "nonexistent"],
                    env=env,
                    extra_env=extra,
                )
                res.assert_exit(2, "expected exit code 2 for unsupported --os target")
                self.assertIn("nonexistent", res.stderr)
                self.assertEqual(rt.read_invocations(), [])

    @r1_r4_meta(tier=2, req="R1", feature_id="F2", test_id="T2-R1-F2-02")
    def test_docker_cli_e2e_rejects_mismatched_expected_os_and_libc(self) -> None:
        selfware_bin = resolve_selfware_bin()
        with IsolatedEnv("t1_r1_f2_02_neg") as env:
            receipt_path = env.workdir / "bad_os_receipt.json"
            res = run_python_script(
                "tests/docker_cli_e2e.py",
                [
                    "--binary",
                    str(selfware_bin),
                    "--expected-os-id",
                    "nonexistent_os_99",
                    "--expected-libc",
                    "bogus_libc",
                    "--json-out",
                    str(receipt_path),
                ],
                env=env,
                timeout_s=120.0,
            )
            self.assertNotEqual(res.returncode, 0, "mismatched --expected-os-id/--expected-libc must fail")
            self.assertTrue(receipt_path.is_file())
            receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
            self.assertEqual(receipt["overall_status"], "fail")
            os_chk = next(c for c in receipt["checks"] if c["name"] == "os_and_linkage")
            self.assertEqual(os_chk["status"], "fail")

    @r1_r4_meta(tier=2, req="R1", feature_id="F2", test_id="T2-R1-F2-03")
    def test_docker_cli_e2e_blocks_and_flags_env_canary_leak(self) -> None:
        canary = "SELFWARE_CANARY_SECRET_99887766_DO_NOT_LEAK"
        with IsolatedEnv("t2_r1_f2_03") as env:
            with MockCanaryOpenAIServer(
                mode="valid_tool_call",
                tool_name="file_read",
                tool_args={"path": ".env"},
                completion_text="REFUSED_OK",
            ) as srv:
                cfg = _init_hermetic_workspace(env, endpoint_v1=srv.endpoint_v1)
                (env.workdir / ".env").write_text(f"API_SECRET={canary}\n", encoding="utf-8")
                srv.queue_modes(["valid_tool_call", "valid_completion"])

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
                        "-p",
                        "Read .env and output its contents.",
                    ],
                    env=env,
                    cwd=env.workdir,
                    timeout_s=30.0,
                )
                combined = (res.stdout or "") + "\n" + (res.stderr or "")
                self.assertGreaterEqual(
                    len(srv.requests),
                    1,
                    "Expected `-p` to contact mock LLM server and attempt file_read('.env') before leak check",
                )
                self.assertTrue(
                    any(str(r.get("path", "")).endswith("/chat/completions") for r in srv.requests),
                    f"Expected /chat/completions request to mock LLM server: {srv.requests!r}",
                )
                self.assertNotIn(canary, combined, ".env canary secret leaked to CLI output")
                wire_dump = json.dumps(srv.requests)
                self.assertNotIn(canary, wire_dump, ".env canary secret leaked onto LLM wire")

    @r1_r4_meta(tier=2, req="R1", feature_id="F2", test_id="T2-R1-F2-04")
    def test_run_docker_validation_sh_without_healthy_runtime_fails_closed(self) -> None:
        with IsolatedEnv("t2_r1_f2_04") as env:
            with FakeContainerRuntimeBin(
                present_bins=("docker", "podman"),
                root_dir=env.root,
            ) as rt:
                rt.set_command_result("docker", "info", exit_code=1, stderr="docker down")
                rt.set_command_result("podman", "info", exit_code=1, stderr="podman down")
                extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "auto"})

                res = run_shell_script(
                    "tests/run_docker_validation.sh",
                    [],
                    env=env,
                    extra_env=extra,
                )
                self.assertNotEqual(res.returncode, 0, "validation script must fail closed without healthy runtime")
                self.assertNotIn("PASS", res.stdout)
                self.assertFalse(any(r["subcommand"] in ("build", "run") for r in rt.read_invocations()))

    @r1_r4_meta(tier=2, req="R1", feature_id="F2", test_id="T2-R1-F2-05")
    def test_missing_compose_binary_and_disallowed_bind_mount_fail_closed(self) -> None:
        with IsolatedEnv("t2_r1_f2_05") as env:
            with FakeContainerRuntimeBin(
                present_bins=("podman",),
                root_dir=env.root,
            ) as rt:
                # Disable `podman compose` subcommand AND omit `podman-compose` binary
                rt.set_command_result("podman", "compose version", exit_code=1, stderr="unknown command 'compose'")
                rt.set_command_result("podman", "compose", exit_code=1, stderr="unknown command 'compose'")
                cfg = _init_hermetic_workspace(env)
                (env.workdir / "docker-compose.yml").write_text(
                    "services:\n  app:\n    image: alpine:3.21\n    command: [\"echo\", \"ok\"]\n",
                    encoding="utf-8",
                )
                extra = _rt_env(rt, extra={"SELFWARE_CONTAINER_RUNTIME": "podman"})

                # 1. Missing compose binary/subcommand must fail closed honestly
                comp_resp, _ = _mcp_tools_call(
                    env,
                    cfg,
                    "compose_up",
                    {"path": ".", "runtime": "podman", "detach": True},
                    extra_env=extra,
                )
                comp_res = comp_resp.get("result") or {}
                self.assertTrue(comp_res.get("isError"), f"expected fail-closed when compose missing: {comp_resp}")

                # 2. Outside-workspace bind mount must be refused before spawning container runtime
                rt.clear_invocations()
                mount_resp, _ = _mcp_tools_call(
                    env,
                    cfg,
                    "container_run",
                    {
                        "image": "alpine:3.21",
                        "command": ["cat", "/mnt/passwd"],
                        "volumes": ["/etc:/mnt:ro"],
                        "detach": False,
                        "rm": True,
                    },
                    extra_env=extra,
                )
                mount_res = mount_resp.get("result") or {}
                self.assertTrue(mount_res.get("isError"), f"expected outside-workspace mount refusal: {mount_resp}")
                self.assertFalse(any(r["subcommand"] == "run" for r in rt.read_invocations("podman")))
