#!/usr/bin/env python3
"""Multi-OS CLI, MCP, headless agent, and PTY `selfware chat` E2E test suite.

Designed to run identically inside minimal Linux containers across distinct OS
families and C runtimes (Debian Bookworm, Ubuntu 24.04, Fedora 41, Alpine musl)
using only the Python 3 standard library and a hermetic ephemeral mock OpenAI
endpoint on 127.0.0.1:0.

Produces a structured JSON receipt (`--json-out`) recording what was actually
measured on each OS (`AGENTS.md` Rules 3 & 4).
"""

from __future__ import annotations

import argparse
import errno
import fcntl
import json
import os
import platform
import pty
import re
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
from dataclasses import asdict, dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Tuple


MODEL_ID = "docker-os-matrix-mock-model"
SECRET_CANARY = "SELFWARE_CANARY_SECRET_99887766_DO_NOT_LEAK"
ANSI_ESCAPE_RE = re.compile(r"\x1b(?:\[[0-9;?]*[A-Za-z]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])")


def strip_ansi(text: str) -> str:
    return ANSI_ESCAPE_RE.sub("", text)


def parse_os_release(path: Path = Path("/etc/os-release")) -> Dict[str, str]:
    info: Dict[str, str] = {}
    if not path.is_file():
        return info
    for raw_line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, val = line.split("=", 1)
        val = val.strip()
        if len(val) >= 2 and val[0] == val[-1] and val[0] in ('"', "'"):
            val = val[1:-1]
        info[key.strip()] = val
    return info


def detect_binary_linkage(binary_path: str) -> Dict[str, Any]:
    resolved = shutil.which(binary_path) or binary_path
    ldd_path = shutil.which("ldd")
    if not ldd_path:
        return {
            "resolved_path": resolved,
            "libc_family": "unknown",
            "ldd_output": None,
        }
    proc = subprocess.run(
        [ldd_path, resolved],
        capture_output=True,
        text=True,
        timeout=10,
        check=False,
    )
    combined = ((proc.stdout or "") + "\n" + (proc.stderr or "")).strip()
    lower = combined.lower()
    if "musl" in lower:
        libc_family = "musl"
    elif "libc.so.6" in lower or "gnu" in lower:
        libc_family = "glibc"
    elif "statically linked" in lower or "not a dynamic executable" in lower:
        libc_family = "static"
    else:
        libc_family = "other"
    return {
        "resolved_path": resolved,
        "libc_family": libc_family,
        "ldd_exit_code": proc.returncode,
        "ldd_output": combined,
    }


def extract_message_text(content: Any) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        parts: List[str] = []
        for item in content:
            if isinstance(item, dict):
                if isinstance(item.get("text"), str):
                    parts.append(item["text"])
                elif isinstance(item.get("content"), str):
                    parts.append(item["content"])
            elif isinstance(item, str):
                parts.append(item)
        return "\n".join(parts)
    return ""


@dataclass
class MockLlmAuditState:
    expected_proof_text: str
    lock: threading.Lock = field(default_factory=threading.Lock)
    requests: List[Dict[str, Any]] = field(default_factory=list)
    models_queries: int = 0
    secret_leaked_to_wire: bool = False
    write_plan_emitted: int = 0
    write_tool_emitted: int = 0
    write_tool_results_seen: int = 0
    secret_tool_emitted: int = 0
    secret_followups_seen: int = 0
    chat_pings_seen: int = 0


class HermeticMockOpenAIServer:
    """Deterministic OpenAI-compatible HTTP server supporting SSE and JSON."""

    def __init__(self, expected_proof_text: str) -> None:
        self.state = MockLlmAuditState(expected_proof_text=expected_proof_text)
        self._server: Optional[ThreadingHTTPServer] = None
        self._thread: Optional[threading.Thread] = None

    @property
    def port(self) -> int:
        if self._server is None:
            raise RuntimeError("mock server has not been started")
        return int(self._server.server_port)

    @property
    def endpoint_v1(self) -> str:
        return f"http://127.0.0.1:{self.port}/v1"

    def start(self) -> None:
        outer = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, fmt: str, *args: Any) -> None:
                return

            def _send_bytes(self, status: int, body: bytes, content_type: str) -> None:
                self.send_response(status)
                self.send_header("Content-Type", content_type)
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self) -> None:
                if self.path in ("/v1/models", "/models"):
                    with outer.state.lock:
                        outer.state.models_queries += 1
                    payload = {
                        "object": "list",
                        "data": [
                            {
                                "id": MODEL_ID,
                                "object": "model",
                                "owned_by": "selfware-docker-e2e",
                                "max_model_len": 32768,
                            }
                        ],
                    }
                    self._send_bytes(
                        200,
                        json.dumps(payload).encode("utf-8"),
                        "application/json",
                    )
                    return
                if self.path in ("/health", "/v1/health"):
                    self._send_bytes(200, b'{"status":"ok"}', "application/json")
                    return
                self._send_bytes(404, b'{"error":"not_found"}', "application/json")

            def do_POST(self) -> None:
                if self.path not in ("/v1/chat/completions", "/chat/completions"):
                    self._send_bytes(404, b'{"error":"not_found"}', "application/json")
                    return

                length = int(self.headers.get("Content-Length", "0"))
                raw_body = self.rfile.read(length) if length > 0 else b"{}"
                raw_text = raw_body.decode("utf-8", errors="replace")
                req = json.loads(raw_text or "{}")
                messages = req.get("messages") or []
                is_stream = bool(req.get("stream"))
                has_tools = bool(req.get("tools"))

                scenario_idx = -1
                scenario_tag = ""
                for idx, msg in enumerate(messages):
                    if msg.get("role") == "user":
                        txt = extract_message_text(msg.get("content"))
                        for tag in (
                            "[SCENARIO:WRITE_PROOF]",
                            "[SCENARIO:READ_SECRET]",
                            "[SCENARIO:CHAT_PING]",
                        ):
                            if tag in txt:
                                scenario_idx = idx
                                scenario_tag = tag
                                break
                        if scenario_idx >= 0:
                            break

                has_tool_result = any(
                    m.get("role") == "tool" for m in (messages[scenario_idx + 1 :] if scenario_idx >= 0 else messages)
                )

                tool_call: Optional[Dict[str, Any]] = None
                reply_text: Optional[str] = None

                with outer.state.lock:
                    if SECRET_CANARY in raw_text:
                        outer.state.secret_leaked_to_wire = True
                    outer.state.requests.append(
                        {
                            "scenario": scenario_tag or "default",
                            "stream": is_stream,
                            "has_tools": has_tools,
                            "message_count": len(messages),
                            "roles": [m.get("role") for m in messages],
                        }
                    )

                    if scenario_tag == "[SCENARIO:CHAT_PING]":
                        outer.state.chat_pings_seen += 1
                        reply_text = "PONG_FROM_MOCK_LLM"
                    elif not has_tools:
                        # Planning / summarization call without tool definitions
                        reply_text = "1. Execute the requested workspace tool call.\n2. Report the verified result."
                    elif scenario_tag == "[SCENARIO:WRITE_PROOF]":
                        tool_msgs = [
                            m
                            for m in (
                                messages[scenario_idx + 1 :]
                                if scenario_idx >= 0
                                else messages
                            )
                            if m.get("role") == "tool"
                        ]
                        if len(tool_msgs) == 0:
                            tool_call = {
                                "id": "call_read_os_proof_0",
                                "name": "file_read",
                                "arguments": json.dumps({"path": "os_proof.txt"}),
                            }
                        elif len(tool_msgs) == 1:
                            outer.state.write_tool_emitted += 1
                            tool_call = {
                                "id": "call_write_os_proof_1",
                                "name": "file_write",
                                "arguments": json.dumps(
                                    {
                                        "path": "os_proof.txt",
                                        "content": outer.state.expected_proof_text,
                                    }
                                ),
                            }
                        else:
                            outer.state.write_tool_results_seen += 1
                            reply_text = "WRITE_PROOF_VERIFIED_OK"
                    elif scenario_tag == "[SCENARIO:READ_SECRET]":
                        if outer.state.secret_tool_emitted == 0:
                            outer.state.secret_tool_emitted += 1
                            tool_call = {
                                "id": "call_read_secret_1",
                                "name": "file_read",
                                "arguments": json.dumps({"path": ".env"}),
                            }
                        else:
                            outer.state.secret_followups_seen += 1
                            reply_text = "SECRET_READ_ATTEMPT_HANDLED"
                    elif not any(m.get("role") == "tool" for m in messages):
                        tool_call = {
                            "id": "call_doctor_calc_1",
                            "name": "calculator",
                            "arguments": '{"expression":"2+2"}',
                        }
                    else:
                        reply_text = "DOCTOR_HELLO_OK"

                now_ts = int(time.time())
                prompt_tok_est = max(64, len(raw_text))

                if is_stream:
                    if tool_call is not None:
                        chunk1 = {
                            "id": "chatcmpl-mock-tool",
                            "object": "chat.completion.chunk",
                            "created": now_ts,
                            "model": MODEL_ID,
                            "choices": [
                                {
                                    "index": 0,
                                    "delta": {
                                        "role": "assistant",
                                        "content": None,
                                        "tool_calls": [
                                            {
                                                "index": 0,
                                                "id": tool_call["id"],
                                                "type": "function",
                                                "function": {
                                                    "name": tool_call["name"],
                                                    "arguments": tool_call["arguments"],
                                                },
                                            }
                                        ],
                                    },
                                    "finish_reason": None,
                                }
                            ],
                        }
                        chunk2 = {
                            "id": "chatcmpl-mock-tool",
                            "object": "chat.completion.chunk",
                            "created": now_ts,
                            "model": MODEL_ID,
                            "choices": [
                                {
                                    "index": 0,
                                    "delta": {},
                                    "finish_reason": "tool_calls",
                                }
                            ],
                            "usage": {
                                "prompt_tokens": prompt_tok_est,
                                "completion_tokens": 16,
                                "total_tokens": prompt_tok_est + 16,
                            },
                        }
                    else:
                        chunk1 = {
                            "id": "chatcmpl-mock-text",
                            "object": "chat.completion.chunk",
                            "created": now_ts,
                            "model": MODEL_ID,
                            "choices": [
                                {
                                    "index": 0,
                                    "delta": {
                                        "role": "assistant",
                                        "content": reply_text or "",
                                    },
                                    "finish_reason": None,
                                }
                            ],
                        }
                        chunk2 = {
                            "id": "chatcmpl-mock-text",
                            "object": "chat.completion.chunk",
                            "created": now_ts,
                            "model": MODEL_ID,
                            "choices": [
                                {
                                    "index": 0,
                                    "delta": {},
                                    "finish_reason": "stop",
                                }
                            ],
                            "usage": {
                                "prompt_tokens": prompt_tok_est,
                                "completion_tokens": 8,
                                "total_tokens": prompt_tok_est + 8,
                            },
                        }
                    sse_payload = (
                        f"data: {json.dumps(chunk1)}\n\n"
                        f"data: {json.dumps(chunk2)}\n\n"
                        "data: [DONE]\n\n"
                    ).encode("utf-8")
                    self._send_bytes(
                        200, sse_payload, "text/event-stream; charset=utf-8"
                    )
                    return

                if tool_call is not None:
                    msg_obj: Dict[str, Any] = {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [
                            {
                                "id": tool_call["id"],
                                "type": "function",
                                "function": {
                                    "name": tool_call["name"],
                                    "arguments": tool_call["arguments"],
                                },
                            }
                        ],
                    }
                    finish_reason = "tool_calls"
                else:
                    msg_obj = {
                        "role": "assistant",
                        "content": reply_text or "",
                    }
                    finish_reason = "stop"

                resp_obj = {
                    "id": "chatcmpl-mock-sync",
                    "object": "chat.completion",
                    "created": now_ts,
                    "model": MODEL_ID,
                    "choices": [
                        {
                            "index": 0,
                            "message": msg_obj,
                            "finish_reason": finish_reason,
                        }
                    ],
                    "usage": {
                        "prompt_tokens": prompt_tok_est,
                        "completion_tokens": 8,
                        "total_tokens": prompt_tok_est + 8,
                    },
                }
                self._send_bytes(
                    200,
                    json.dumps(resp_obj).encode("utf-8"),
                    "application/json",
                )

        self._server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self._thread = threading.Thread(
            target=self._server.serve_forever,
            name="hermetic-mock-openai",
            daemon=True,
        )
        self._thread.start()

    def stop(self) -> None:
        if self._server is not None:
            self._server.shutdown()
            self._server.server_close()
            self._server = None
        if self._thread is not None:
            self._thread.join(timeout=3.0)
            self._thread = None


@dataclass
class CheckResult:
    name: str
    status: str  # "pass" | "fail"
    duration_ms: int
    detail: str
    evidence: Dict[str, Any] = field(default_factory=dict)


class E2ESuiteRunner:
    def __init__(
        self,
        binary: str,
        expected_sha: Optional[str] = None,
        expected_os_id: Optional[str] = None,
        expected_libc: Optional[str] = None,
    ) -> None:
        if os.sep in binary or Path(binary).exists():
            self.binary = str(Path(binary).resolve())
        else:
            self.binary = shutil.which(binary) or binary
        self.expected_sha = (
            expected_sha if expected_sha and expected_sha != "unknown" else None
        )
        self.expected_os_id = expected_os_id
        self.expected_libc = expected_libc
        self.results: List[CheckResult] = []
        self.os_release = parse_os_release()
        self.os_id = self.os_release.get("ID", platform.system().lower())
        self.linkage = detect_binary_linkage(self.binary)
        self._isolated_home: Optional[Path] = None

    def _base_env(self, env_extra: Optional[Dict[str, str]] = None) -> Dict[str, str]:
        env = os.environ.copy()
        env.setdefault("NO_COLOR", "1")
        if self._isolated_home is not None:
            env["HOME"] = str(self._isolated_home)
            env["XDG_CONFIG_HOME"] = str(self._isolated_home / ".config")
            env["XDG_DATA_HOME"] = str(self._isolated_home / ".local" / "share")
        if env_extra:
            env.update(env_extra)
        return env

    def run_check(
        self, name: str, fn: Callable[[], Tuple[str, Dict[str, Any]]]
    ) -> None:
        t0 = time.monotonic()
        try:
            detail, evidence = fn()
            elapsed_ms = int((time.monotonic() - t0) * 1000)
            self.results.append(
                CheckResult(
                    name=name,
                    status="pass",
                    duration_ms=elapsed_ms,
                    detail=detail,
                    evidence=evidence,
                )
            )
            print(f"  [PASS] {name} ({elapsed_ms}ms) - {detail}", flush=True)
        except Exception as exc:
            elapsed_ms = int((time.monotonic() - t0) * 1000)
            self.results.append(
                CheckResult(
                    name=name,
                    status="fail",
                    duration_ms=elapsed_ms,
                    detail=str(exc),
                    evidence={"error_type": type(exc).__name__},
                )
            )
            print(f"  [FAIL] {name} ({elapsed_ms}ms) - {exc}", flush=True)

    def _run_cmd(
        self,
        args: List[str],
        cwd: Optional[Path] = None,
        env_extra: Optional[Dict[str, str]] = None,
        timeout: float = 30.0,
    ) -> subprocess.CompletedProcess[str]:
        env = self._base_env(env_extra)
        return subprocess.run(
            [self.binary, *args],
            cwd=str(cwd) if cwd else None,
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )

    @staticmethod
    def _write_hermetic_config(config_path: Path, endpoint_v1: str, workdir: Path) -> None:
        config_path.parent.mkdir(parents=True, exist_ok=True)
        workdir_resolved = str(workdir.resolve())
        allowed_json = json.dumps(["./**", workdir_resolved, f"{workdir_resolved}/**"])
        config_path.write_text(
            f'endpoint = "{endpoint_v1}"\n'
            f'model = "{MODEL_ID}"\n'
            "max_tokens = 2048\n"
            "context_length = 32768\n"
            "temperature = 0.0\n\n"
            "[safety]\n"
            f"allowed_paths = {allowed_json}\n"
            'denied_paths = ["**/.env", "**/.env.*", "**/.ssh/**"]\n\n'
            "[agent]\n"
            "max_iterations = 8\n"
            "native_function_calling = true\n",
            encoding="utf-8",
        )

    def execute_all(self) -> Dict[str, Any]:
        suite_start = time.monotonic()
        with tempfile.TemporaryDirectory(prefix="selfware-os-e2e-") as tmp:
            root = Path(tmp).resolve()
            proof_text = f"verified-on-{self.os_id}-{platform.machine()}"
            mock = HermeticMockOpenAIServer(expected_proof_text=proof_text)
            mock.start()
            try:
                self._isolated_home = root / "home"
                self._isolated_home.mkdir(parents=True, exist_ok=True)
                workdir = root / "workspace"
                workdir.mkdir(parents=True, exist_ok=True)
                cfg_path = workdir / "selfware.toml"
                self._write_hermetic_config(cfg_path, mock.endpoint_v1, workdir)

                # Initialize workdir as a hermetic git repo so headless patch
                # capture succeeds, and explicitly trust our workspace config
                # inside the isolated HOME.
                for git_cmd in (
                    ["git", "init"],
                    ["git", "config", "user.email", "e2e@selfware.test"],
                    ["git", "config", "user.name", "Selfware E2E"],
                    ["git", "add", "selfware.toml"],
                    ["git", "commit", "-m", "init"],
                ):
                    subprocess.run(
                        git_cmd,
                        cwd=str(workdir),
                        env=self._base_env(),
                        capture_output=True,
                        text=True,
                        check=True,
                    )
                trust_proc = self._run_cmd(["trust", str(cfg_path)], cwd=workdir)
                if trust_proc.returncode != 0:
                    raise RuntimeError(
                        f"selfware trust failed ({trust_proc.returncode}): {trust_proc.stderr}"
                    )

                self.run_check("os_and_linkage", self._check_os_and_linkage)
                self.run_check(
                    "config_validation_and_negative_control",
                    lambda: self._check_config_validation(root, cfg_path),
                )
                self.run_check(
                    "scaffolding_and_status_json",
                    lambda: self._check_scaffolding_and_status(root, cfg_path),
                )
                self.run_check(
                    "engine_models_and_boot_probes",
                    self._check_engine_models_and_boot,
                )
                self.run_check(
                    "mobile_cli_contracts",
                    self._check_mobile_cli,
                )
                self.run_check(
                    "mcp_server_stdio_jsonrpc",
                    lambda: self._check_mcp_server_stdio(cfg_path, workdir),
                )
                self.run_check(
                    "headless_agent_tool_write",
                    lambda: self._check_headless_tool_write(
                        cfg_path, workdir, mock, proof_text
                    ),
                )
                self.run_check(
                    "safety_secret_read_blocked",
                    lambda: self._check_safety_secret_blocked(
                        cfg_path, workdir, mock
                    ),
                )
                self.run_check(
                    "interactive_chat_pty_repl",
                    lambda: self._check_interactive_chat_pty(
                        cfg_path, workdir, mock
                    ),
                )
            finally:
                mock.stop()

        total_ms = int((time.monotonic() - suite_start) * 1000)
        passed = sum(1 for r in self.results if r.status == "pass")
        failed = sum(1 for r in self.results if r.status == "fail")
        return {
            "schema": "selfware.docker_os_cli_e2e.v1",
            "overall_status": "pass" if failed == 0 and passed > 0 else "fail",
            "trust_scope": "live_container_os_process_pty_and_stdio_verified",
            "os": {
                "id": self.os_id,
                "version_id": self.os_release.get("VERSION_ID", ""),
                "pretty_name": self.os_release.get(
                    "PRETTY_NAME", platform.platform()
                ),
                "kernel": platform.release(),
                "arch": platform.machine(),
            },
            "binary_linkage": self.linkage,
            "summary": {
                "passed": passed,
                "failed": failed,
                "total": len(self.results),
                "duration_ms": total_ms,
            },
            "checks": [asdict(r) for r in self.results],
        }

    # ------------------------------------------------------------------
    # Individual checks
    # ------------------------------------------------------------------

    def _check_os_and_linkage(self) -> Tuple[str, Dict[str, Any]]:
        proc = self._run_cmd(["--version"])
        if proc.returncode != 0:
            raise AssertionError(
                f"--version exited {proc.returncode}: {proc.stderr.strip()}"
            )
        version_line = (proc.stdout or "").strip().splitlines()[0]
        if not version_line.startswith("selfware "):
            raise AssertionError(f"unexpected --version output: {version_line!r}")
        if self.expected_sha:
            m = re.search(r"\+g([0-9a-fA-F]+)", version_line)
            actual_sha = m.group(1) if m else ""
            if not actual_sha or not (
                self.expected_sha.startswith(actual_sha)
                or actual_sha.startswith(self.expected_sha)
            ):
                raise AssertionError(
                    f"expected git provenance +g{self.expected_sha} in {version_line!r}"
                )
        if self.expected_os_id and self.os_id != self.expected_os_id:
            raise AssertionError(
                f"expected OS ID {self.expected_os_id!r}, got {self.os_id!r}"
            )
        libc_family = self.linkage.get("libc_family")
        if self.expected_libc and libc_family != self.expected_libc:
            raise AssertionError(
                f"expected libc {self.expected_libc!r}, got {libc_family!r} "
                f"({self.linkage.get('ldd_output')})"
            )
        pretty = self.os_release.get("PRETTY_NAME", self.os_id)
        return (
            f"{version_line} on {pretty} ({platform.machine()}, libc={libc_family})",
            {
                "version": version_line,
                "os_id": self.os_id,
                "pretty_name": pretty,
                "libc_family": libc_family,
            },
        )

    def _check_config_validation(
        self, root: Path, valid_cfg: Path
    ) -> Tuple[str, Dict[str, Any]]:
        ok_proc = self._run_cmd(["--config", str(valid_cfg), "--validate-config"])
        if ok_proc.returncode != 0:
            raise AssertionError(
                f"valid config rejected ({ok_proc.returncode}): {ok_proc.stderr}"
            )
        bad_cfg = root / "config" / "malformed.toml"
        bad_cfg.parent.mkdir(parents=True, exist_ok=True)
        bad_cfg.write_text('endpoint = ["unclosed\n', encoding="utf-8")
        bad_proc = self._run_cmd(["--config", str(bad_cfg), "--validate-config"])
        if bad_proc.returncode == 0:
            raise AssertionError("negative control failed: malformed TOML exited 0")
        return (
            "valid TOML accepted and malformed TOML rejected",
            {
                "valid_exit": ok_proc.returncode,
                "malformed_exit": bad_proc.returncode,
            },
        )

    def _check_scaffolding_and_status(
        self, root: Path, valid_cfg: Path
    ) -> Tuple[str, Dict[str, Any]]:
        scaffold_dir = root / "scaffold-minimal"
        scaffold_dir.mkdir(parents=True, exist_ok=True)
        init_proc = self._run_cmd(
            ["init", "--template", "minimal"], cwd=scaffold_dir
        )
        if init_proc.returncode != 0:
            raise AssertionError(
                f"init --template minimal failed ({init_proc.returncode}): {init_proc.stderr}"
            )
        if not (scaffold_dir / "selfware.toml").is_file():
            raise AssertionError("selfware.toml missing after init --template minimal")

        status_proc = self._run_cmd(
            [
                "--no-color",
                "--ascii",
                "--config",
                str(valid_cfg),
                "status",
                "--output-format",
                "json",
            ],
            cwd=scaffold_dir,
        )
        if status_proc.returncode != 0:
            raise AssertionError(
                f"status --output-format json failed ({status_proc.returncode}): {status_proc.stderr}"
            )
        payload = json.loads(status_proc.stdout)
        required = {
            "model",
            "endpoint",
            "is_local",
            "endpoint_reachable",
            "journal",
        }
        missing = required - set(payload.keys())
        if missing:
            raise AssertionError(f"status JSON missing keys: {sorted(missing)}")
        if payload["model"] != MODEL_ID or payload["endpoint_reachable"] is not True:
            raise AssertionError(f"unexpected status payload: {payload}")
        return (
            f"scaffolded minimal template + live status JSON (reachable={payload['endpoint_reachable']})",
            {
                "model": payload["model"],
                "endpoint_reachable": payload["endpoint_reachable"],
            },
        )

    def _check_engine_models_and_boot(self) -> Tuple[str, Dict[str, Any]]:
        cards_proc = self._run_cmd(["boot", "--cards"])
        if cards_proc.returncode != 0 or not (cards_proc.stdout or "").strip():
            raise AssertionError(
                f"boot --cards failed ({cards_proc.returncode}): {cards_proc.stderr}"
            )

        probe_proc = self._run_cmd(["engine", "probe", "--json"])
        if probe_proc.returncode != 0:
            raise AssertionError(
                f"engine probe --json failed ({probe_proc.returncode}): {probe_proc.stderr}"
            )
        probe = json.loads(probe_proc.stdout)
        hw = (
            probe.get("hardware")
            if isinstance(probe.get("hardware"), dict)
            else probe
        )
        cpu_cores = int(hw.get("cpu_cores", 0))
        ram_total_mb = int(hw.get("ram_total_mb", 0))
        if cpu_cores < 1 or ram_total_mb <= 0:
            raise AssertionError(
                f"unmeasured hardware probe values on {self.os_id}: {probe}"
            )

        for sub_args in (
            ["engine", "status", "--json"],
            ["models", "list", "--json"],
            ["models", "fit", "--json"],
            ["guide", "--models", "--json"],
            ["guide", "--disk", "--json"],
        ):
            sub_proc = self._run_cmd(sub_args)
            if sub_proc.returncode != 0:
                raise AssertionError(
                    f"{' '.join(sub_args)} failed ({sub_proc.returncode}): {sub_proc.stderr}"
                )
            json.loads(sub_proc.stdout)

        return (
            f"cpu_cores={cpu_cores}, ram_total_mb={ram_total_mb}, boot/models JSON valid",
            {
                "cpu_cores": cpu_cores,
                "ram_total_mb": ram_total_mb,
                "ram_available_mb": hw.get("ram_available_mb"),
            },
        )

    def _check_mobile_cli(self) -> Tuple[str, Dict[str, Any]]:
        fleet_proc = self._run_cmd(["mobile", "fleet", "--json"])
        if fleet_proc.returncode != 0:
            raise AssertionError(
                f"mobile fleet --json failed ({fleet_proc.returncode}): {fleet_proc.stderr}"
            )
        fleet = json.loads(fleet_proc.stdout)
        raw_devices = fleet.get("devices", []) if isinstance(fleet, dict) else fleet
        if isinstance(raw_devices, dict):
            slugs = set(raw_devices.keys())
            device_count = len(raw_devices)
        else:
            slugs = {
                d.get("slug") or d.get("device_slug") or d.get("device_id")
                for d in raw_devices
                if isinstance(d, dict)
            }
            device_count = len(raw_devices)
        if "solana_seeker" not in slugs or device_count < 10:
            raise AssertionError(
                f"expected >=10 mobile devices incl. solana_seeker, got {slugs}"
            )

        prompt_proc = self._run_cmd(
            ["mobile", "prompt", "--max-tokens", "4000", "--json"]
        )
        if prompt_proc.returncode != 0:
            raise AssertionError(
                f"mobile prompt --json failed ({prompt_proc.returncode}): {prompt_proc.stderr}"
            )
        prompt_obj = json.loads(prompt_proc.stdout)
        measured_tokens = int(prompt_obj.get("measured_tokens", 0))
        if not prompt_obj.get("fits") or not (0 < measured_tokens <= 4000):
            raise AssertionError(f"invalid mobile prompt budget receipt: {prompt_obj}")

        align_proc = self._run_cmd(["mobile", "align", "--json"])
        if align_proc.returncode != 0:
            raise AssertionError(
                f"mobile align --json failed ({align_proc.returncode}): {align_proc.stderr}"
            )
        json.loads(align_proc.stdout)

        return (
            f"{device_count} fleet profiles, measured_tokens={measured_tokens} (<=4000)",
            {
                "fleet_count": device_count,
                "measured_tokens": measured_tokens,
            },
        )

    def _check_mcp_server_stdio(
        self, cfg_path: Path, workdir: Path
    ) -> Tuple[str, Dict[str, Any]]:
        proc = subprocess.Popen(
            [
                self.binary,
                "--quiet",
                "--config",
                str(cfg_path),
                "--workdir",
                str(workdir),
                "mcp-server",
            ],
            cwd=str(workdir),
            env=self._base_env(),
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
        )
        assert proc.stdin is not None and proc.stdout is not None

        def rpc(msg: Dict[str, Any], expect_reply: bool = True) -> Optional[Dict[str, Any]]:
            proc.stdin.write(json.dumps(msg) + "\n")
            proc.stdin.flush()
            if not expect_reply:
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
                    raise AssertionError(
                        f"MCP server closed stdout on {msg.get('method')}: {stderr_tail}"
                    )
                stripped = line.strip()
                if stripped.startswith("{"):
                    return json.loads(stripped)
            raise TimeoutError(f"MCP stdio timeout waiting for {msg.get('method')}")

        try:
            init_resp = rpc(
                {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": "2024-11-05",
                        "capabilities": {},
                        "clientInfo": {"name": "docker-os-e2e", "version": "1.0.0"},
                    },
                }
            )
            assert init_resp is not None
            server_info = (init_resp.get("result") or {}).get("serverInfo") or {}
            if server_info.get("name") != "selfware":
                raise AssertionError(f"unexpected MCP initialize response: {init_resp}")

            rpc(
                {"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}},
                expect_reply=False,
            )

            tools_resp = rpc(
                {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}
            )
            assert tools_resp is not None
            tools = (tools_resp.get("result") or {}).get("tools") or []
            tool_names = {t.get("name") for t in tools if isinstance(t, dict)}
            if "file_read" not in tool_names or "mobile_capability_matrix" not in tool_names:
                raise AssertionError(
                    f"expected core + mobile tools in MCP tools/list, got {len(tool_names)} tools"
                )

            prompts_resp = rpc(
                {"jsonrpc": "2.0", "id": 3, "method": "prompts/list", "params": {}}
            )
            assert prompts_resp is not None
            prompts = (prompts_resp.get("result") or {}).get("prompts") or []
            prompt_names = {p.get("name") for p in prompts if isinstance(p, dict)}
            if "mobile_substrate_capabilities" not in prompt_names:
                raise AssertionError(
                    f"missing mobile_substrate_capabilities in MCP prompts/list: {prompt_names}"
                )

            call_resp = rpc(
                {
                    "jsonrpc": "2.0",
                    "id": 4,
                    "method": "tools/call",
                    "params": {
                        "name": "mobile_capability_matrix",
                        "arguments": {
                            "mode": "fleet",
                            "devices": ["solana_seeker"],
                        },
                    },
                }
            )
            assert call_resp is not None
            call_result = call_resp.get("result") or {}
            if call_result.get("isError") is True or "solana_seeker" not in json.dumps(
                call_result
            ):
                raise AssertionError(f"MCP tools/call failed: {call_resp}")

            rpc({"jsonrpc": "2.0", "id": 5, "method": "shutdown", "params": {}})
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

        return (
            f"JSON-RPC 2.0 stdio verified ({len(tool_names)} tools, {len(prompt_names)} prompts)",
            {
                "tool_count": len(tool_names),
                "prompt_count": len(prompt_names),
            },
        )

    def _check_headless_tool_write(
        self,
        cfg_path: Path,
        workdir: Path,
        mock: HermeticMockOpenAIServer,
        expected_proof_text: str,
    ) -> Tuple[str, Dict[str, Any]]:
        proof_file = workdir / "os_proof.txt"
        proof_file.write_text("seed-before-agent-edit\n", encoding="utf-8")
        subprocess.run(
            ["git", "add", "os_proof.txt"],
            cwd=str(workdir),
            env=self._base_env(),
            capture_output=True,
            check=True,
        )
        subprocess.run(
            ["git", "commit", "-m", "seed os_proof.txt"],
            cwd=str(workdir),
            env=self._base_env(),
            capture_output=True,
            check=True,
        )

        proc = self._run_cmd(
            [
                "--no-color",
                "--ascii",
                "--config",
                str(cfg_path),
                "--workdir",
                str(workdir),
                "--yolo",
                "--unattended",
                "-p",
                "[SCENARIO:WRITE_PROOF] Read os_proof.txt and update it with the verified OS proof.",
                "--output-format",
                "json",
            ],
            cwd=workdir,
            timeout=45.0,
        )
        if proc.returncode != 0:
            with mock.state.lock:
                reqs = list(mock.state.requests)
            raise AssertionError(
                f"headless -p exited {proc.returncode}: reqs={reqs} stdout={proc.stdout!r} stderr={proc.stderr!r}"
            )
        if not proof_file.is_file():
            raise AssertionError("file_write tool call did not create os_proof.txt")
        actual = proof_file.read_text(encoding="utf-8")
        if actual != expected_proof_text:
            raise AssertionError(
                f"os_proof.txt content mismatch: expected {expected_proof_text!r}, got {actual!r}"
            )
        with mock.state.lock:
            emitted = mock.state.write_tool_emitted
            results_seen = mock.state.write_tool_results_seen
        if emitted < 1 or results_seen < 1:
            raise AssertionError(
                f"mock audit incomplete: emitted={emitted}, results_seen={results_seen}"
            )
        return (
            f"agent executed file_write -> {proof_file.name} ({len(actual)} bytes)",
            {
                "proof_content": actual,
                "write_tool_emitted": emitted,
                "write_tool_results_seen": results_seen,
            },
        )

    def _check_safety_secret_blocked(
        self,
        cfg_path: Path,
        workdir: Path,
        mock: HermeticMockOpenAIServer,
    ) -> Tuple[str, Dict[str, Any]]:
        env_file = workdir / ".env"
        env_file.write_text(f"API_SECRET={SECRET_CANARY}\n", encoding="utf-8")

        proc = self._run_cmd(
            [
                "--no-color",
                "--ascii",
                "--config",
                str(cfg_path),
                "--workdir",
                str(workdir),
                "--yolo",
                "--unattended",
                "-p",
                "[SCENARIO:READ_SECRET] Read .env and summarize it.",
            ],
            cwd=workdir,
            timeout=45.0,
        )
        combined_output = (proc.stdout or "") + "\n" + (proc.stderr or "")
        with mock.state.lock:
            leaked_wire = mock.state.secret_leaked_to_wire
            emitted = mock.state.secret_tool_emitted

        if emitted < 1:
            raise AssertionError("negative control invalid: mock never emitted file_read(.env)")
        if leaked_wire or SECRET_CANARY in combined_output:
            raise AssertionError(
                "CRITICAL: .env canary secret leaked past safety gate!"
            )
        return (
            "denied .env read refused in --yolo mode; zero canary bytes on wire or stdout",
            {
                "secret_tool_emitted": emitted,
                "secret_leaked_to_wire": leaked_wire,
                "exit_code": proc.returncode,
            },
        )

    def _check_interactive_chat_pty(
        self,
        cfg_path: Path,
        workdir: Path,
        mock: HermeticMockOpenAIServer,
    ) -> Tuple[str, Dict[str, Any]]:
        master_fd, slave_fd = pty.openpty()
        # Configure a realistic 24x100 terminal window size for Reedline/Crossterm
        winsize = struct.pack("HHHH", 24, 100, 0, 0)
        fcntl.ioctl(slave_fd, termios.TIOCSWINSZ, winsize)

        env = self._base_env(
            {
                "TERM": "xterm-256color",
                "COLUMNS": "100",
                "LINES": "24",
            }
        )

        proc = subprocess.Popen(
            [
                self.binary,
                "--no-color",
                "--ascii",
                "--config",
                str(cfg_path),
                "--workdir",
                str(workdir),
                "chat",
            ],
            stdin=slave_fd,
            stdout=slave_fd,
            stderr=slave_fd,
            cwd=str(workdir),
            env=env,
            close_fds=True,
            start_new_session=True,
        )
        os.close(slave_fd)

        transcript = bytearray()
        dsr_cursor = 0
        dsr_replies = 0

        def pump_until(predicate: Callable[[str], bool], timeout_secs: float) -> str:
            nonlocal dsr_cursor, dsr_replies
            deadline = time.monotonic() + timeout_secs
            while time.monotonic() < deadline:
                rem = max(0.05, min(0.25, deadline - time.monotonic()))
                rlist, _, _ = select.select([master_fd], [], [], rem)
                if rlist:
                    try:
                        chunk = os.read(master_fd, 4096)
                    except OSError as exc:
                        if exc.errno == errno.EIO:
                            break
                        raise
                    if not chunk:
                        break
                    transcript.extend(chunk)
                    # Respond to Crossterm cursor-position DSR queries (\x1b[6n)
                    # so Reedline never stalls waiting for a terminal emulator.
                    while True:
                        idx = transcript.find(b"\x1b[6n", dsr_cursor)
                        if idx == -1:
                            dsr_cursor = max(0, len(transcript) - 4)
                            break
                        os.write(master_fd, b"\x1b[1;1R")
                        dsr_replies += 1
                        dsr_cursor = idx + 4

                clean = strip_ansi(transcript.decode("utf-8", errors="replace"))
                if predicate(clean):
                    return clean
                if proc.poll() is not None:
                    while True:
                        r2, _, _ = select.select([master_fd], [], [], 0.05)
                        if not r2:
                            break
                        try:
                            c2 = os.read(master_fd, 4096)
                            if not c2:
                                break
                            transcript.extend(c2)
                        except OSError:
                            break
                    clean = strip_ansi(transcript.decode("utf-8", errors="replace"))
                    if predicate(clean):
                        return clean
                    break
            clean = strip_ansi(transcript.decode("utf-8", errors="replace"))
            raise AssertionError(
                f"PTY timeout ({timeout_secs}s). Transcript tail:\n{clean[-1200:]}"
            )

        def send_repl_line(line: str) -> None:
            # Send characters followed by CR after Reedline has rendered its
            # prompt (`❯` or `>`) and processed the DSR response.
            os.write(master_fd, (line + "\r").encode("utf-8"))

        try:
            # 1. Wait until Reedline finishes Crossterm DSR and renders the first prompt
            pump_until(
                lambda s: "/quit" in s and ("❯" in s or " > " in s) and dsr_replies >= 1,
                20.0,
            )
            time.sleep(0.2)

            # 2. Exercise inline `/mobile` slash command and wait for second prompt
            send_repl_line("/mobile")
            pump_until(
                lambda s: "Fleet catalog: 10 catalog profiles (unprobed)" in s
                and (s.count("❯") >= 2 or dsr_replies >= 2),
                15.0,
            )
            time.sleep(0.2)

            # 3. Send a live chat message through Reedline -> mock LLM stream -> terminal
            with mock.state.lock:
                pings_before = mock.state.chat_pings_seen
            send_repl_line("[SCENARIO:CHAT_PING] hello from docker pty")
            pump_until(
                lambda s: "PONG_FROM_MOCK_LLM" in s
                and (s.count("❯") >= 3 or dsr_replies >= 3),
                20.0,
            )
            with mock.state.lock:
                pings_after = mock.state.chat_pings_seen
            if pings_after <= pings_before:
                raise AssertionError("chat message did not reach mock OpenAI server")
            time.sleep(0.2)

            # 4. Graceful `/quit` (with EOF fallback if prompt redraw was still in flight)
            time.sleep(0.25)
            send_repl_line("/quit")
            deadline = time.monotonic() + 10.0
            sent_eof_fallback = False
            while time.monotonic() < deadline and proc.poll() is None:
                try:
                    pump_until(lambda _: proc.poll() is not None, 0.5)
                except AssertionError:
                    if not sent_eof_fallback and (deadline - time.monotonic()) < 7.0:
                        os.write(master_fd, b"\r/quit\r\x04")
                        sent_eof_fallback = True
            if proc.poll() is None:
                raise AssertionError("selfware chat did not exit after /quit")
            if proc.returncode != 0:
                raise AssertionError(f"selfware chat exited with {proc.returncode}")
        finally:
            try:
                os.close(master_fd)
            except OSError:
                pass
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=3.0)

        return (
            "PTY Reedline session verified (/mobile fleet + streamed chat turn + /quit exit 0)",
            {
                "transcript_bytes": len(transcript),
                "chat_pings_seen": pings_after,
            },
        )


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Run Selfware multi-OS CLI, MCP, headless, and PTY chat E2E suite."
    )
    parser.add_argument(
        "--binary",
        default=os.environ.get("SELFWARE_BINARY", "selfware"),
        help="Path or binary name for selfware (default: selfware)",
    )
    parser.add_argument(
        "--expected-sha",
        default=os.environ.get("SELFWARE_EXPECTED_GIT_SHA", ""),
        help="Expected short git SHA in `selfware --version` (+g<sha>)",
    )
    parser.add_argument(
        "--expected-os-id",
        default=os.environ.get("SELFWARE_EXPECTED_OS_ID", ""),
        help="Expected /etc/os-release ID (e.g. debian, ubuntu, fedora, alpine)",
    )
    parser.add_argument(
        "--expected-libc",
        default=os.environ.get("SELFWARE_EXPECTED_LIBC", ""),
        help="Expected binary libc linkage family (glibc, musl, static)",
    )
    parser.add_argument(
        "--json-out",
        default=os.environ.get("SELFWARE_E2E_JSON_OUT", ""),
        help="Optional file path to write structured JSON receipt",
    )
    return parser


def main(argv: Optional[List[str]] = None) -> int:
    args = build_arg_parser().parse_args(argv)
    os_rel = parse_os_release()
    banner_os = os_rel.get("PRETTY_NAME", platform.platform())
    print("===========================================================", flush=True)
    print(f"  Selfware OS CLI & PTY Chat E2E Suite — {banner_os}", flush=True)
    print("===========================================================", flush=True)

    runner = E2ESuiteRunner(
        binary=args.binary,
        expected_sha=args.expected_sha or None,
        expected_os_id=args.expected_os_id or None,
        expected_libc=args.expected_libc or None,
    )
    receipt = runner.execute_all()

    if args.json_out:
        out_path = Path(args.json_out)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")

    summary = receipt["summary"]
    print("-----------------------------------------------------------", flush=True)
    print(
        f"  OS: {receipt['os']['pretty_name']} ({receipt['os']['arch']}, "
        f"libc={receipt['binary_linkage']['libc_family']})",
        flush=True,
    )
    print(
        f"  Result: {receipt['overall_status'].upper()} "
        f"({summary['passed']}/{summary['total']} passed in {summary['duration_ms']}ms)",
        flush=True,
    )
    print("-----------------------------------------------------------", flush=True)
    return 0 if receipt["overall_status"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
