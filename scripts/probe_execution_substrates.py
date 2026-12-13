#!/usr/bin/env python3
"""
Selfware Sovereign Execution Substrate & Hypervisor Probe (`WASI` / `Android 15+ AVF pKVM` /
`Paired LAN Podman/vfkit/Firecracker` / `Hardened Desktop`).

100% Python 3.9+ stdlib-only (zero third-party deps) for hermetic CI parity.
Mirrors Lean 4 `HWI1` (HardwareSetupAndHumanPqAttestationBounds.lean) and `ResourceFsm.lean`
zero-zombie teardown invariants.
"""
from __future__ import annotations

import argparse
import json
import os
import platform
import re
import shutil
import subprocess
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

DIGEST_PINNED_IMAGE_RE = re.compile(r"^[a-z0-9._/-]+@sha256:[0-9a-f]{64}$")
FORBIDDEN_CONTAINER_TOKENS = (
    "--privileged",
    "--net=host",
    "--network=host",
    "/var/run/docker.sock",
    "docker.sock",
    "--pid=host",
    "--ipc=host",
)
FORBIDDEN_MOUNT_RE = re.compile(r"(?:^|=|-v\s+)/:(?:/|\S)")


@dataclass(frozen=True)
class DeviceSubstrateProfile:
    device_name: str
    os_kind: str  # "ios" | "android" | "desktop" | "web"
    api_level: int  # Android API level (0 for non-Android)
    avf_pkvm_supported: bool
    avail_ram_mb: int
    thermal_state: int  # 0..4
    battery_pct: int  # 0..100
    plugged_in: bool
    lan_paired_ram_gb: int


@dataclass(frozen=True)
class SubstrateSelection:
    device_name: str
    selected_tier: str
    tier_code: str
    local_dockerd_allowed: bool
    avf_pkvm_allowed: bool
    paired_lan_allowed: bool
    reason: str
    recommended_runtimes: List[str]


def _run_readonly_cmd(cmd: Sequence[str], timeout_sec: float = 3.0) -> Tuple[int, str, str]:
    try:
        proc = subprocess.run(
            list(cmd),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=timeout_sec,
            check=False,
        )
        return proc.returncode, proc.stdout.strip(), proc.stderr.strip()
    except (OSError, subprocess.TimeoutExpired) as exc:
        return 127, "", str(exc)


def probe_host_substrates() -> Dict[str, Any]:
    """Read-only probe of host execution runtimes without starting daemons or mutating state."""
    tools = [
        ("wasmtime", ["wasmtime", "--version"], "wasi"),
        ("wasmer", ["wasmer", "--version"], "wasi"),
        ("podman", ["podman", "--version"], "rootless_container"),
        ("docker", ["docker", "--version"], "container_daemon"),
        ("colima", ["colima", "version"], "macos_vm_runtime"),
        ("limactl", ["limactl", "--version"], "macos_vm_runtime"),
        ("vfkit", ["vfkit", "--version"], "apple_virtualization"),
        ("orbctl", ["orbctl", "version"], "macos_vm_runtime"),
        ("qemu-system-aarch64", ["qemu-system-aarch64", "--version"], "hypervisor"),
        ("firecracker", ["firecracker", "--version"], "microvm_hypervisor"),
    ]
    runtimes: Dict[str, Dict[str, Any]] = {}
    for name, ver_cmd, category in tools:
        path = shutil.which(name)
        if not path:
            runtimes[name] = {
                "category": category,
                "status": "unavailable",
                "binary": None,
                "version": None,
            }
            continue
        rc, out, err = _run_readonly_cmd(ver_cmd)
        first_line = (out or err).splitlines()[0] if (out or err) else ""
        status = "available" if rc == 0 else "installed_error"
        extra: Dict[str, Any] = {}
        if name == "docker" and rc == 0:
            drc, dout, derr = _run_readonly_cmd(["docker", "info", "--format", "{{.ServerVersion}}"], timeout_sec=2.5)
            if drc == 0 and dout:
                status = "available"
                extra["daemon_reachable"] = True
                extra["server_version"] = dout.splitlines()[0]
            else:
                status = "installed_daemon_stopped"
                extra["daemon_reachable"] = False
                extra["daemon_note"] = (derr or "daemon unreachable").splitlines()[0][:140]
        elif name == "podman" and rc == 0:
            prc, _, perr = _run_readonly_cmd(["podman", "info", "--format", "{{.Host.Security.Rootless}}"], timeout_sec=2.5)
            if prc == 0:
                status = "available"
                extra["daemon_reachable"] = True
            else:
                status = "installed_daemon_stopped"
                extra["daemon_reachable"] = False
                extra["daemon_note"] = (perr or "machine stopped").splitlines()[0][:140]
        runtimes[name] = {
            "category": category,
            "status": status,
            "binary": path,
            "version": first_line[:120],
            **extra,
        }

    apple_vz_framework = Path("/System/Library/Frameworks/Virtualization.framework").exists()
    return {
        "os": platform.system(),
        "os_release": platform.release(),
        "arch": platform.machine(),
        "cpu_count": os.cpu_count() or 1,
        "apple_virtualization_framework": apple_vz_framework,
        "runtimes": runtimes,
        "read_only_probe": True,
        "ambient_egress_bytes": 0,
    }


def select_execution_substrate(profile: DeviceSubstrateProfile) -> SubstrateSelection:
    """
    4-Tier OS-Honest Execution Substrate Selector (strict parity with Core Lean 4 `HWI1`):
      - Tier 0: InProcessWasi (always available on all OSes, 0 B network, <=128 MiB)
      - Tier 1: AndroidAvfPkvmPodman (ONLY Android API >= 35 && avf_pkvm && avail_ram >= 2400 && thermal <= 2 && power ok)
      - Tier 2: PairedLanMicroVm (mTLS/PQ RFC-1918/Tailscale LAN workstation >= 8 GB RAM)
      - Tier 3: DesktopWorkstationHypervisor (desktop macOS/Linux only; NEVER mobile!)
    """
    os_kind = profile.os_kind.lower().strip()
    local_dockerd_allowed = os_kind == "desktop"
    power_ok = profile.plugged_in or profile.battery_pct >= 15
    thermal_ok = profile.thermal_state <= 2
    avf_allowed = (
        os_kind == "android"
        and profile.api_level >= 35
        and profile.avf_pkvm_supported
        and profile.avail_ram_mb >= 2400
        and thermal_ok
        and power_ok
    )
    lan_allowed = profile.lan_paired_ram_gb >= 8

    if os_kind == "desktop":
        return SubstrateSelection(
            device_name=profile.device_name,
            selected_tier="Tier 3 — Desktop Workstation Hypervisor",
            tier_code="desktop_workstation_hypervisor",
            local_dockerd_allowed=True,
            avf_pkvm_allowed=False,
            paired_lan_allowed=lan_allowed,
            reason="Desktop workstation supports rootless podman, vfkit/Firecracker micro-VMs, hardened dockerd, and local WASI.",
            recommended_runtimes=["in_process_wasi", "rootless_podman", "vfkit_or_firecracker", "hardened_dockerd"],
        )

    if lan_allowed:
        return SubstrateSelection(
            device_name=profile.device_name,
            selected_tier="Tier 2 — Paired LAN Micro-VM (Firecracker / vfkit / Rootless Podman)",
            tier_code="paired_lan_microvm",
            local_dockerd_allowed=False,
            avf_pkvm_allowed=avf_allowed,
            paired_lan_allowed=True,
            reason=(
                f"Paired RFC-1918/PQ LAN workstation ({profile.lan_paired_ram_gb} GB) handles full Linux sandboxes "
                f"with 0 B internet egress while {profile.device_name} stays cool on WASI locally."
            ),
            recommended_runtimes=(
                ["in_process_wasi", "android_avf_pkvm_podman", "paired_lan_microvm"]
                if avf_allowed
                else ["in_process_wasi", "paired_lan_microvm"]
            ),
        )

    if avf_allowed:
        return SubstrateSelection(
            device_name=profile.device_name,
            selected_tier="Tier 1 — Android 15/16 AVF pKVM Micro-VM + Rootless Podman",
            tier_code="android_avf_pkvm_podman",
            local_dockerd_allowed=False,
            avf_pkvm_allowed=True,
            paired_lan_allowed=False,
            reason=(
                f"Android API {profile.api_level} with pKVM AVF ({profile.avail_ram_mb} MiB avail, "
                f"therm={profile.thermal_state}) safely runs isolated micro-VM rootless podman + WASI."
            ),
            recommended_runtimes=["in_process_wasi", "android_avf_pkvm_podman"],
        )

    if os_kind == "android" and profile.api_level >= 35 and profile.avf_pkvm_supported and (not thermal_ok or not power_ok):
        reason = (
            f"AVF pKVM deferred due to thermal={profile.thermal_state} / battery={profile.battery_pct}% "
            f"(plugged_in={profile.plugged_in}); safely downshifted to In-Process WASI."
        )
    elif os_kind == "ios":
        reason = "iOS sandbox forbids local dockerd/KVM; runs In-Process WASM/WASI locally (pair LAN node for Linux containers)."
    elif os_kind == "android":
        reason = f"Android API {profile.api_level} (avf={profile.avf_pkvm_supported}) cannot run local dockerd/AVF; runs In-Process WASI locally."
    else:
        reason = "Browser sandbox executes In-Process WASM/WASI locally (pair LAN node for container builds)."

    return SubstrateSelection(
        device_name=profile.device_name,
        selected_tier="Tier 0 — In-Process WASM / WASI Sandbox",
        tier_code="in_process_wasi",
        local_dockerd_allowed=False,
        avf_pkvm_allowed=False,
        paired_lan_allowed=False,
        reason=reason,
        recommended_runtimes=["in_process_wasi"],
    )


def build_hardened_container_cmd(
    *,
    runtime: str = "podman",
    image_digest_ref: str,
    workspace_mount_dir: str,
    command: Sequence[str],
    memory_mb: int = 512,
    cpus: int = 2,
    pids_limit: int = 64,
    tmpfs_mb: int = 64,
) -> List[str]:
    """Build a hardened, zero-egress, zero-zombie (`--rm`) rootless container invocation."""
    rt = runtime.strip().lower()
    if rt not in ("podman", "docker"):
        raise ValueError(f"Unsupported container runtime: {runtime!r}")
    if not DIGEST_PINNED_IMAGE_RE.match(image_digest_ref):
        raise ValueError(
            f"Image must be immutable digest-pinned (`repo@sha256:<64-hex>`); got {image_digest_ref!r}"
        )
    ws = workspace_mount_dir.strip()
    if not ws or ws in ("/", "/etc", "/var", "/var/run", "/root"):
        raise ValueError(f"Refusing unsafe workspace mount path: {workspace_mount_dir!r}")
    if not command:
        raise ValueError("Container command must not be empty")
    if memory_mb < 64 or memory_mb > 8192:
        raise ValueError(f"memory_mb out of safe bounds [64, 8192]: {memory_mb}")
    if pids_limit < 8 or pids_limit > 512:
        raise ValueError(f"pids_limit out of safe bounds [8, 512]: {pids_limit}")

    return [
        rt,
        "run",
        "--rm",
        "--init",
        "--network=none",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges:true",
        "--read-only",
        f"--tmpfs=/tmp:rw,noexec,nosuid,size={tmpfs_mb}m",
        f"--pids-limit={pids_limit}",
        f"--memory={memory_mb}m",
        f"--cpus={max(1, min(cpus, 8))}",
        "--user=65534:65534",
        f"--volume={ws}:/workspace:ro",
        "--workdir=/workspace",
        image_digest_ref,
        *command,
    ]


def audit_container_spec(argv: Sequence[str]) -> Dict[str, Any]:
    """Fail-closed security & zero-zombie auditor for any proposed container CLI invocation."""
    violations: List[str] = []
    joined = " ".join(argv)
    tokens = list(argv)

    for bad in FORBIDDEN_CONTAINER_TOKENS:
        if bad in joined:
            violations.append(f"forbidden_flag_or_socket:{bad}")

    if FORBIDDEN_MOUNT_RE.search(joined):
        violations.append("forbidden_host_root_mount")

    if "--network=none" not in tokens and "--net=none" not in tokens:
        violations.append("missing_zero_egress_network_none")
    if "--cap-drop=ALL" not in tokens:
        violations.append("missing_cap_drop_all")
    if "--read-only" not in tokens:
        violations.append("missing_read_only_rootfs")
    if "--rm" not in tokens:
        violations.append("missing_zero_zombie_rm")
    if not any(t.startswith("--pids-limit=") for t in tokens):
        violations.append("missing_pids_limit")
    if not any(t.startswith("--memory=") for t in tokens):
        violations.append("missing_memory_limit")
    if not any("no-new-privileges:true" in t for t in tokens):
        violations.append("missing_no_new_privileges")

    # Locate image argument (first non-flag token after `run`)
    image_token: Optional[str] = None
    if "run" in tokens:
        run_idx = tokens.index("run")
        i = run_idx + 1
        while i < len(tokens):
            tok = tokens[i]
            if tok.startswith("-"):
                if "=" not in tok and tok in ("-v", "--volume", "-w", "--workdir", "-u", "--user", "--network", "--net", "--memory", "--cpus", "--pids-limit", "--tmpfs", "--cap-drop", "--security-opt"):
                    i += 2
                else:
                    i += 1
                continue
            image_token = tok
            break

    if not image_token:
        violations.append("missing_image_reference")
    elif ":latest" in image_token or not DIGEST_PINNED_IMAGE_RE.match(image_token):
        violations.append(f"unpinned_or_mutable_image:{image_token}")

    return {
        "ok": len(violations) == 0,
        "image": image_token,
        "violations": violations,
        "egress_bytes_policy": 0 if "missing_zero_egress_network_none" not in violations else None,
    }


CANONICAL_DEVICE_PROFILES: Tuple[DeviceSubstrateProfile, ...] = (
    DeviceSubstrateProfile("iPhone X (3 GB, iOS 16.7)", "ios", 0, False, 1500, 0, 82, False, 0),
    DeviceSubstrateProfile("iPhone 17 Pro (8 GB, iOS 26.6)", "ios", 0, False, 3400, 0, 88, False, 0),
    DeviceSubstrateProfile("iPad Pro 13 (16 GB + Paired LAN 96 GB)", "ios", 0, False, 5100, 0, 91, True, 96),
    DeviceSubstrateProfile("Galaxy S20 (Android 10, API 29)", "android", 29, False, 1600, 0, 74, False, 0),
    DeviceSubstrateProfile("Pixel 8 (Android 14, API 34)", "android", 34, False, 3200, 0, 80, False, 0),
    DeviceSubstrateProfile("Pixel 10 Pro (Android 16, API 36, AVF)", "android", 36, True, 4800, 0, 86, False, 0),
    DeviceSubstrateProfile("Galaxy S26 (Android 16, API 36, AVF, therm=3)", "android", 36, True, 5100, 3, 70, False, 0),
    DeviceSubstrateProfile("Apple M2 Max Workstation (96 GB)", "desktop", 0, False, 40960, 0, 100, True, 0),
)


def run_full_probe(
    *,
    report_md: Optional[Path] = None,
    report_json: Optional[Path] = None,
) -> Dict[str, Any]:
    host = probe_host_substrates()
    matrix = [asdict(select_execution_substrate(p)) for p in CANONICAL_DEVICE_PROFILES]
    sample_img = "ghcr.io/selfware/sandbox-rust@sha256:" + ("a" * 64)
    sample_cmd = build_hardened_container_cmd(
        runtime="podman",
        image_digest_ref=sample_img,
        workspace_mount_dir="/Users/ivo/workspace/ws_demo",
        command=["cargo", "test", "--offline"],
    )
    sample_audit = audit_container_spec(sample_cmd)

    report: Dict[str, Any] = {
        "ok": sample_audit["ok"] and all(
            (not m["local_dockerd_allowed"]) for m in matrix if m["tier_code"] != "desktop_workstation_hypervisor"
        ),
        "host_probe": host,
        "device_substrate_matrix": matrix,
        "hardened_container_sample": {
            "argv": sample_cmd,
            "audit": sample_audit,
        },
    }

    if report_json is not None:
        report_json.parent.mkdir(parents=True, exist_ok=True)
        report_json.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    if report_md is not None:
        lines = [
            "# Sovereign Execution Substrate & Hypervisor Probe Report",
            "",
            f"- **Host:** `{host['os']} {host['os_release']} ({host['arch']}, {host['cpu_count']} cores)` | Apple `Virtualization.framework`: `{host['apple_virtualization_framework']}` | `0 B` egress",
            "",
            "## Live Read-Only Host Runtime Availability",
            "| Runtime | Category | Status | Version / Note |",
            "|---|---|---|---|",
        ]
        for rname, info in sorted(host["runtimes"].items()):
            note = info.get("version") or info.get("daemon_note") or "—"
            lines.append(f"| `{rname}` | `{info['category']}` | `{info['status']}` | {note} |")

        lines.extend([
            "",
            "## 4-Tier OS-Honest Device Substrate Matrix (Lean `HWI1` Parity)",
            "| Device | Selected Tier | Local `dockerd`? | Android AVF pKVM? | Paired LAN? | Honest Rationale |",
            "|---|---|---|---|---|---|",
        ])
        for m in matrix:
            lines.append(
                f"| {m['device_name']} | **{m['selected_tier']}** | `{m['local_dockerd_allowed']}` | "
                f"`{m['avf_pkvm_allowed']}` | `{m['paired_lan_allowed']}` | {m['reason']} |"
            )

        lines.extend([
            "",
            "## Hardened Zero-Egress Container Policy (`ResourceFsm.lean` + `PS1`)",
            f"- **Audit Verdict:** `{'PASS' if sample_audit['ok'] else 'FAIL'}` (`egress_bytes_policy=0`, zero-zombie `--rm --init`, `--network=none`, `--cap-drop=ALL`, `--read-only`, `--pids-limit=64`, digest-pinned `@sha256:...`)",
            "```bash",
            " ".join(sample_cmd),
            "```",
        ])
        report_md.parent.mkdir(parents=True, exist_ok=True)
        report_md.write_text("\n".join(lines) + "\n", encoding="utf-8")

    return report


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="Probe Sovereign Execution Substrates & validate hardened sandbox policies.")
    ap.add_argument("--probe-host", action="store_true")
    ap.add_argument("--report-md", type=Path, default=None)
    ap.add_argument("--report-json", type=Path, default=None)
    args = ap.parse_args(argv)
    rep = run_full_probe(report_md=args.report_md, report_json=args.report_json)
    print(json.dumps({
        "ok": rep["ok"],
        "host_os": rep["host_probe"]["os"],
        "host_arch": rep["host_probe"]["arch"],
        "apple_vz": rep["host_probe"]["apple_virtualization_framework"],
        "runtimes_detected": {k: v["status"] for k, v in rep["host_probe"]["runtimes"].items() if v["status"] != "unavailable"},
        "devices_evaluated": len(rep["device_substrate_matrix"]),
        "sample_audit_ok": rep["hardened_container_sample"]["audit"]["ok"],
    }, indent=2))
    return 0 if rep["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
