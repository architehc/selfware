"""Shared Docker / Podman container runtime detection & compatibility helpers."""

from __future__ import annotations

import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
from typing import Mapping


CONTAINER_RUNTIME_OVERRIDE_ENV = "SELFWARE_CONTAINER_RUNTIME"


def _probe_runtime(rt: str, *, timeout: float = 5.0, env: Mapping[str, str] | None = None) -> bool:
    search_path = (env if env is not None else os.environ).get("PATH")
    exe = shutil.which(rt, path=search_path)
    if not exe:
        return False
    try:
        res = subprocess.run(
            [exe, "info"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=timeout,
            check=False,
            env=dict(env) if env is not None else None,
        )
        return res.returncode == 0
    except (OSError, subprocess.SubprocessError):
        return False


def detect_container_runtime(env: Mapping[str, str] | None = None) -> str:
    """Resolve an active container runtime (`docker` or `podman`) via `<rt> info`.

    Honors `SELFWARE_CONTAINER_RUNTIME=auto|docker|podman` (empty/unset -> `auto`).
    Fails closed (raises RuntimeError) on unknown values or unresponsive pinned runtimes.
    """
    source_env = env if env is not None else os.environ
    raw = source_env.get(CONTAINER_RUNTIME_OVERRIDE_ENV, "auto")
    requested = (raw or "").strip().lower() or "auto"

    if requested == "auto":
        for candidate in ("docker", "podman"):
            if _probe_runtime(candidate, env=env):
                return candidate
        raise RuntimeError(
            "container runtime unavailable: neither 'docker info' nor 'podman info' succeeded"
        )
    if requested in ("docker", "podman"):
        if _probe_runtime(requested, env=env):
            return requested
        raise RuntimeError(
            f"container runtime '{requested}' unavailable: '{requested} info' failed"
        )
    raise RuntimeError(
        f"unsupported {CONTAINER_RUNTIME_OVERRIDE_ENV}='{requested}' (expected auto, docker, or podman)"
    )


def is_podman(runtime: str) -> bool:
    return Path(runtime).name == "podman"


def is_rootless_podman(runtime: str, *, env: Mapping[str, str] | None = None) -> bool:
    if not is_podman(runtime):
        return False
    try:
        res = subprocess.run(
            [runtime, "info", "--format", "{{.Host.Security.Rootless}}"],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
            env=dict(env) if env is not None else None,
        )
        if res.returncode == 0:
            val = res.stdout.strip().lower()
            if val == "true":
                return True
            if val == "false":
                return False
    except (OSError, subprocess.SubprocessError):
        pass
    return os.geteuid() != 0 if hasattr(os, "geteuid") else False


def supports_memory_swap(runtime: str, *, env: Mapping[str, str] | None = None) -> bool:
    if not is_podman(runtime):
        return True
    if is_rootless_podman(runtime, env=env):
        return False
    try:
        res = subprocess.run(
            [runtime, "info", "--format", "json"],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
            env=dict(env) if env is not None else None,
        )
        if res.returncode != 0:
            return False
        info = json.loads(res.stdout)
        host = info.get("host") or {}
        swap_total = host.get("swapTotal") or host.get("swapFree") or 0
        return int(swap_total) > 0
    except (OSError, subprocess.SubprocessError, ValueError, TypeError):
        return False


def selinux_enforcing() -> bool:
    if platform.system() != "Linux":
        return False
    enforce_path = Path("/sys/fs/selinux/enforce")
    try:
        return enforce_path.read_text(encoding="utf-8").strip() == "1"
    except OSError:
        return False


def socket_paths(env: Mapping[str, str] | None = None) -> tuple[str, ...]:
    paths = [
        "/var/run/docker.sock",
        "/run/docker.sock",
        "/run/podman/podman.sock",
    ]
    source_env = env if env is not None else os.environ
    xdg = source_env.get("XDG_RUNTIME_DIR")
    if xdg:
        paths.append(str(Path(xdg) / "podman" / "podman.sock"))
    return tuple(paths)


def resolve_target_platform(explicit: str | None = None) -> dict[str, object]:
    raw = (explicit or platform.machine() or "arm64").strip().lower()
    if raw in ("arm64", "aarch64", "linux/arm64"):
        return {
            "platform": "linux/arm64",
            "docker_arches": ("arm64", "aarch64"),
            "rust_arch": "aarch64",
            "elf_machine": b"\xb7\x00",
        }
    if raw in ("x86_64", "amd64", "linux/amd64"):
        return {
            "platform": "linux/amd64",
            "docker_arches": ("amd64", "x86_64"),
            "rust_arch": "x86_64",
            "elf_machine": b"\x3e\x00",
        }
    raise ValueError(f"Unsupported target container architecture: {raw}")
