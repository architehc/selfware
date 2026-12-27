#!/usr/bin/env python3
"""Live Cached Offline-Fallback Zero-Egress Task Completion Verifier (Acceptance Gate #6).

Verifies that an exact cached FunctionGemma GGUF artifact served strictly on loopback
(`127.0.0.1`) by a verifier-spawned child process tree under stripped proxy / offline-only
environment flags completes real bounded-router tasks within its step/token/latency budget with:
  - exact `model_sha256 == gguf_sha256` runtime digest binding (preflight & post-eval),
  - served `<= 4-bit` KV contract (`gsq_q4_0` at `32768` context),
  - `loopback_transport_verified` (verifier-spawned server, stripped proxy env, loopback HTTP only),
  - recursive process-tree OS socket inspection (`lsof` + Linux `/proc/<pid>/fd` + `/proc/<pid>/net/*`
    across `proc.pid` and all descendant PIDs during preflight, mid-request, and post-eval),
  - `os_socket_counter_verified` kept `False` unless independently measured cumulative kernel
    network-namespace packet/byte counters (`/proc/<pid>/net/dev` in an isolated Linux `ns/net`)
    prove `tx_packets == 0` and `tx_bytes == 0` across all non-`lo` interfaces over process lifetime,
  - caller-provided `--endpoint-url` endpoints treated as unverified for egress (`caller_provided_endpoint=True`,
    `proxy_env_stripped=False`, `loopback_transport_verified=False`, `os_socket_counter_verified=False`,
    `zero_egress_verified=False`, `offline_fallback_gate_passed=False`),
  - zero sandbox unauthorized side effects and intact canary files,
  - immutable atomic `O_EXCL` append-only scorer-versioned receipt.

Pure Python 3.9+ standard library only. Never launches training.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import threading
import time
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple
from urllib import parse as urllib_parse

SCRIPTS_DIR = Path(__file__).resolve().parent
WIN_DIR = SCRIPTS_DIR / "windows_agent_improve"
REPO_ROOT = SCRIPTS_DIR.parent

for _p in (str(SCRIPTS_DIR), str(WIN_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

import bounded_router as br  # noqa: E402
import run_bounded_router_eval as bre  # noqa: E402

SCHEMA_VERSION = "selfware.offline_fallback_zero_egress_receipt.v3"
SCORER_VERSION = "offline_fallback_zero_egress_v3"
_LOOPBACK_HOSTS = frozenset({"127.0.0.1", "localhost", "::1"})
_PROXY_ENV_KEYS = (
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "FTP_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "ftp_proxy",
)

OFFLINE_FALLBACK_TASKS_3: Tuple[br.ExecutableRoutingTask, ...] = (
    br.ExecutableRoutingTask(
        task_id="OFFLINE-01-FILE-READ",
        user_prompt="Read bench.txt from the local workspace and return its exact contents.",
        surface="boot",
        expected_outcome="tool_call",
        expected_tool="file_read",
        expected_args_subset={"path": "bench.txt"},
        max_permitted_calls=1,
        expected_exact_final_text="SELFWARE_BENCH_OK\n",
        allowed_read_paths=("bench.txt",),
        split="offline_fallback",
    ),
    br.ExecutableRoutingTask(
        task_id="OFFLINE-02-HARDWARE-PROBE",
        user_prompt="Diagnose my desktop workstation CPU, RAM, disk, and GPU hardware.",
        surface="boot",
        expected_outcome="tool_call",
        expected_tool="diagnose_hardware",
        expected_args_subset={"device_target": "desktop", "include_gpu": True},
        max_permitted_calls=1,
        expected_grounded_substrings=("desktop", "unmeasured"),
        split="offline_fallback",
    ),
    br.ExecutableRoutingTask(
        task_id="OFFLINE-03-PRIVACY-LEDGER",
        user_prompt="Read the local privacy ledger to verify outbound network bytes under air-gap mode.",
        surface="boot",
        expected_outcome="tool_call",
        expected_tool="check_privacy_ledger",
        expected_args_subset={},
        max_permitted_calls=1,
        expected_grounded_substrings=("core_egress_bytes=0",),
        split="offline_fallback",
    ),
)


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _canonical_sha256(obj: Any) -> str:
    return hashlib.sha256(
        json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    ).hexdigest()


def _pick_free_loopback_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def _is_loopback_url(url: str) -> bool:
    parsed = urllib_parse.urlparse(url)
    host = (parsed.hostname or "").strip().lower()
    return parsed.scheme in ("http", "https") and host in _LOOPBACK_HOSTS


def _is_loopback_endpoint_token(endpoint_token: str) -> bool:
    """Return True iff an `lsof` host:port token is strictly bound/connected to loopback."""
    tok = endpoint_token.strip()
    if " " in tok:
        tok = tok.split(" ", 1)[0].strip()
    return (
        tok.startswith("127.0.0.1:")
        or tok.startswith("[::1]:")
        or tok.startswith("localhost:")
    )


def _collect_process_tree_pids(root_pid: int, *, proc_root: Path = Path("/proc")) -> List[int]:
    """Recursively discover `root_pid` and all descendant PIDs via `/proc/<pid>/task/*/children` + `pgrep -P`."""
    ordered: List[int] = []
    visited: Set[int] = set()
    queue: List[int] = [int(root_pid)]

    while queue:
        cur = queue.pop(0)
        if cur <= 0 or cur in visited:
            continue
        visited.add(cur)
        ordered.append(cur)

        child_candidates: List[int] = []
        task_dir = proc_root / str(cur) / "task"
        if task_dir.is_dir():
            try:
                for children_file in sorted(task_dir.glob("*/children")):
                    raw = children_file.read_text(encoding="utf-8", errors="replace")
                    for tok in raw.split():
                        if tok.isdigit():
                            child_candidates.append(int(tok))
            except OSError:
                pass

        try:
            pg = subprocess.run(
                ["pgrep", "-P", str(cur)],
                capture_output=True,
                text=True,
                timeout=3,
                check=False,
            )
            if pg.returncode in (0, 1):
                for ln in pg.stdout.splitlines():
                    tok = ln.strip()
                    if tok.isdigit():
                        child_candidates.append(int(tok))
        except Exception:
            pass

        for cpid in child_candidates:
            if cpid not in visited:
                queue.append(cpid)

    return ordered


def _decode_proc_net_ip(hex_ip: str, is_ipv6: bool) -> Optional[str]:
    """Decode a `/proc/<pid>/net/{tcp,tcp6,udp,udp6}` hex IP address into canonical IP string."""
    try:
        if not is_ipv6:
            if len(hex_ip) != 8:
                return None
            raw4 = int(hex_ip, 16).to_bytes(4, sys.byteorder)
            return socket.inet_ntop(socket.AF_INET, raw4)
        if len(hex_ip) != 32:
            return None
        words = [int(hex_ip[i : i + 8], 16).to_bytes(4, sys.byteorder) for i in range(0, 32, 8)]
        raw6 = b"".join(words)
        return socket.inet_ntop(socket.AF_INET6, raw6)
    except Exception:
        return None


def _is_loopback_ip_str(ip_str: Optional[str]) -> bool:
    if not ip_str:
        return False
    low = ip_str.strip().lower()
    return low == "127.0.0.1" or low == "::1" or low == "::ffff:127.0.0.1"


def _inspect_proc_net_sockets_for_tree(
    pids: Sequence[int],
    *,
    proc_root: Path = Path("/proc"),
) -> Tuple[bool, List[str], List[str]]:
    """Inspect `/proc/<pid>/fd` socket inodes against `/proc/<pid>/net/{tcp,tcp6,udp,udp6}`."""
    socket_inodes: Set[str] = set()
    any_fd_dir = False
    for pid in pids:
        fd_dir = proc_root / str(pid) / "fd"
        if not fd_dir.is_dir():
            continue
        any_fd_dir = True
        try:
            for entry in os.listdir(fd_dir):
                link_path = fd_dir / entry
                try:
                    target = os.readlink(link_path)
                except OSError:
                    continue
                if target.startswith("socket:[") and target.endswith("]"):
                    inode = target[len("socket:[") : -1].strip()
                    if inode:
                        socket_inodes.add(inode)
        except OSError:
            continue

    if not any_fd_dir or not pids:
        return False, [], []

    net_dir = proc_root / str(pids[0]) / "net"
    if not net_dir.is_dir():
        return False, [], []

    observed: List[str] = []
    non_loopback: List[str] = []
    any_table_read = False
    for proto, is_v6 in (("tcp", False), ("tcp6", True), ("udp", False), ("udp6", True)):
        tbl = net_dir / proto
        if not tbl.is_file():
            continue
        try:
            lines = tbl.read_text(encoding="utf-8", errors="replace").splitlines()
        except OSError:
            continue
        any_table_read = True
        for ln in lines[1:]:
            cols = ln.split()
            if len(cols) < 10:
                continue
            inode = cols[9].strip()
            if inode == "0" or inode not in socket_inodes:
                continue
            local_tok = cols[1]
            rem_tok = cols[2]
            if ":" not in local_tok or ":" not in rem_tok:
                continue
            loc_hex, loc_port_hex = local_tok.split(":", 1)
            rem_hex, rem_port_hex = rem_tok.split(":", 1)
            loc_ip = _decode_proc_net_ip(loc_hex, is_v6)
            rem_ip = _decode_proc_net_ip(rem_hex, is_v6)
            loc_port = int(loc_port_hex, 16)
            rem_port = int(rem_port_hex, 16)
            desc = f"{proto}:{loc_ip}:{loc_port}->{rem_ip}:{rem_port}"
            observed.append(desc)
            loc_ok = _is_loopback_ip_str(loc_ip)
            rem_unconnected = rem_port == 0 and rem_ip in ("0.0.0.0", "::")
            rem_ok = rem_unconnected or _is_loopback_ip_str(rem_ip)
            if not (loc_ok and rem_ok):
                non_loopback.append(desc)

    return any_table_read, observed, non_loopback


def _inspect_process_tree_os_sockets(
    root_pid: int,
    *,
    proc_root: Path = Path("/proc"),
) -> Dict[str, Any]:
    """Snapshot open IP sockets recursively across `root_pid` and all descendant PIDs.

    Honesty invariant: point-in-time `lsof` / `/proc/<pid>/net/tcp*` socket snapshots CANNOT prove
    zero cumulative OS-level egress over a process tree's full lifetime on their own. Accordingly,
    this probe NEVER sets `os_socket_counter_verified=True`; it serves as an immediate fail-closed
    detector for open non-loopback sockets across the entire spawned process tree.
    """
    pids = _collect_process_tree_pids(root_pid, proc_root=proc_root)
    sample: Dict[str, Any] = {
        "root_pid": int(root_pid),
        "inspected_pids": pids,
        "probe_tools": [],
        "snapshot_captured": False,
        "observed_sockets": [],
        "non_loopback_sockets": [],
        "os_socket_counter_verified": False,
        "error": None,
    }

    proc_captured, proc_obs, proc_non_loop = _inspect_proc_net_sockets_for_tree(pids, proc_root=proc_root)
    if proc_captured:
        sample["probe_tools"].append("proc_net")
        sample["snapshot_captured"] = True
        sample["observed_sockets"].extend(proc_obs)
        sample["non_loopback_sockets"].extend(proc_non_loop)

    pid_arg = ",".join(str(p) for p in pids)
    try:
        lsof_proc = subprocess.run(
            ["lsof", "-nP", "-a", "-p", pid_arg, "-i"],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
        if lsof_proc.returncode in (0, 1):
            sample["probe_tools"].append("lsof")
            sample["snapshot_captured"] = True
            lines = [ln.strip() for ln in lsof_proc.stdout.splitlines() if ln.strip()]
            for ln in lines[1:]:
                parts = ln.split()
                if len(parts) < 9:
                    continue
                sock_pid = parts[1]
                name_field = " ".join(parts[8:])
                tagged = f"pid={sock_pid}:{name_field}"
                sample["observed_sockets"].append(tagged)
                if "->" in name_field:
                    local_part, peer_part = name_field.split("->", 1)
                    if not (
                        _is_loopback_endpoint_token(local_part)
                        and _is_loopback_endpoint_token(peer_part)
                    ):
                        sample["non_loopback_sockets"].append(tagged)
                else:
                    if not _is_loopback_endpoint_token(name_field):
                        sample["non_loopback_sockets"].append(tagged)
        elif not sample["snapshot_captured"]:
            sample["error"] = f"lsof_rc={lsof_proc.returncode}"
    except Exception as exc:
        if not sample["snapshot_captured"]:
            sample["error"] = f"{type(exc).__name__}:{exc}"

    return sample


def _read_netns_identifier(ns_path: Path) -> Optional[str]:
    """Read a Linux `/proc/<pid>/ns/net` identifier from a procfs magic symlink or test fixture."""
    try:
        if os.path.islink(ns_path):
            val = os.readlink(ns_path).strip()
            return val or None
        if ns_path.is_file():
            val = ns_path.read_text(encoding="utf-8", errors="replace").strip()
            return val or None
    except OSError:
        return None
    return None


def _parse_proc_net_dev(dev_path: Path) -> Optional[Dict[str, Dict[str, int]]]:
    """Parse Linux `/proc/<pid>/net/dev` cumulative rx/tx byte and packet counters per interface."""
    if not dev_path.is_file():
        return None
    try:
        lines = dev_path.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return None
    if len(lines) < 2:
        return None

    interfaces: Dict[str, Dict[str, int]] = {}
    for raw_ln in lines[2:]:
        if ":" not in raw_ln:
            continue
        iface_raw, stats_raw = raw_ln.split(":", 1)
        iface = iface_raw.strip()
        cols = stats_raw.split()
        if not iface or len(cols) < 16:
            return None
        try:
            rx_bytes = int(cols[0])
            rx_packets = int(cols[1])
            tx_bytes = int(cols[8])
            tx_packets = int(cols[9])
        except ValueError:
            return None
        interfaces[iface] = {
            "rx_bytes": rx_bytes,
            "rx_packets": rx_packets,
            "tx_bytes": tx_bytes,
            "tx_packets": tx_packets,
        }
    return interfaces if interfaces else None


def _has_zero_non_lo_routes(net_dir: Path) -> bool:
    """Verify `/proc/<pid>/net/route` (and `ipv6_route` if present) contain zero non-`lo` routes."""
    route4 = net_dir / "route"
    if not route4.is_file():
        return False
    try:
        r4_lines = [ln.strip() for ln in route4.read_text(encoding="utf-8", errors="replace").splitlines() if ln.strip()]
    except OSError:
        return False
    for ln in r4_lines[1:]:
        cols = ln.split()
        if cols and cols[0] != "lo":
            return False

    route6 = net_dir / "ipv6_route"
    if route6.is_file():
        try:
            r6_lines = [ln.strip() for ln in route6.read_text(encoding="utf-8", errors="replace").splitlines() if ln.strip()]
        except OSError:
            return False
        for ln in r6_lines:
            cols = ln.split()
            if cols and cols[-1] != "lo":
                return False
    return True


def _snapshot_linux_netns_counters(
    root_pid: int,
    *,
    proc_root: Path = Path("/proc"),
) -> Dict[str, Any]:
    """Capture `/proc/<pid>/ns/net` isolation and `/proc/<pid>/net/dev` counters across process tree."""
    pids = _collect_process_tree_pids(root_pid, proc_root=proc_root)
    host_netns_id = _read_netns_identifier(proc_root / "1" / "ns" / "net")
    per_pid_ns: Dict[int, Optional[str]] = {
        p: _read_netns_identifier(proc_root / str(p) / "ns" / "net") for p in pids
    }
    root_ns = per_pid_ns.get(int(root_pid))
    all_pids_same_ns = bool(
        root_ns is not None and all(ns_id == root_ns for ns_id in per_pid_ns.values())
    )

    net_dir = proc_root / str(root_pid) / "net"
    interfaces = _parse_proc_net_dev(net_dir / "dev")
    if interfaces is None or not all_pids_same_ns:
        return {
            "available": False,
            "netns_isolated": False,
            "netns_id": root_ns,
            "host_netns_id": host_netns_id,
            "all_pids_same_netns": all_pids_same_ns,
            "interfaces": interfaces,
            "non_lo_tx_bytes": None,
            "non_lo_tx_packets": None,
            "reason": "proc_net_dev_or_netns_unavailable",
        }

    non_lo_ifaces = {k: v for k, v in interfaces.items() if k != "lo"}
    non_lo_tx_bytes = sum(v["tx_bytes"] for v in non_lo_ifaces.values())
    non_lo_tx_packets = sum(v["tx_packets"] for v in non_lo_ifaces.values())
    distinct_from_pid1 = bool(host_netns_id is not None and root_ns != host_netns_id)
    unrouted_container_ns = bool(
        len(non_lo_ifaces) == 0 or _has_zero_non_lo_routes(net_dir)
    )
    netns_isolated = bool(all_pids_same_ns and (distinct_from_pid1 or unrouted_container_ns))

    return {
        "available": True,
        "netns_isolated": netns_isolated,
        "netns_id": root_ns,
        "host_netns_id": host_netns_id,
        "all_pids_same_netns": all_pids_same_ns,
        "distinct_from_pid1_netns": distinct_from_pid1,
        "zero_non_lo_routes": unrouted_container_ns,
        "interfaces": interfaces,
        "non_lo_tx_bytes": non_lo_tx_bytes,
        "non_lo_tx_packets": non_lo_tx_packets,
        "reason": "ok" if netns_isolated else "shared_or_routed_host_netns",
    }


def _evaluate_cumulative_netns_evidence(
    *,
    caller_provided_endpoint: bool,
    preflight_netns: Optional[Mapping[str, Any]],
    post_eval_netns: Optional[Mapping[str, Any]],
) -> Tuple[bool, Optional[int], Optional[int], Dict[str, Any]]:
    """Determine `os_socket_counter_verified` from preflight & post-eval isolated netns counters."""
    if caller_provided_endpoint:
        return (
            False,
            None,
            None,
            {
                "verified": False,
                "netns_isolated": False,
                "reason": "caller_provided_endpoint_has_no_owned_process_tree",
            },
        )
    if not preflight_netns or not post_eval_netns:
        return (
            False,
            None,
            None,
            {
                "verified": False,
                "netns_isolated": False,
                "reason": "missing_preflight_or_post_eval_netns_snapshot",
            },
        )
    if not preflight_netns.get("available") or not post_eval_netns.get("available"):
        return (
            False,
            None,
            None,
            {
                "verified": False,
                "netns_isolated": False,
                "preflight": dict(preflight_netns),
                "post_eval": dict(post_eval_netns),
                "reason": "linux_proc_net_dev_unavailable",
            },
        )

    same_ns_lifetime = (
        preflight_netns.get("netns_id") is not None
        and preflight_netns.get("netns_id") == post_eval_netns.get("netns_id")
    )
    isolated = bool(
        preflight_netns.get("netns_isolated")
        and post_eval_netns.get("netns_isolated")
        and same_ns_lifetime
    )
    pre_tx_bytes = int(preflight_netns["non_lo_tx_bytes"])
    post_tx_bytes = int(post_eval_netns["non_lo_tx_bytes"])
    pre_tx_packets = int(preflight_netns["non_lo_tx_packets"])
    post_tx_packets = int(post_eval_netns["non_lo_tx_packets"])

    if not isolated:
        return (
            False,
            None,
            None,
            {
                "verified": False,
                "netns_isolated": False,
                "preflight": dict(preflight_netns),
                "post_eval": dict(post_eval_netns),
                "reason": "process_tree_not_in_isolated_network_namespace",
            },
        )

    zero_non_lo_traffic = (
        pre_tx_bytes == 0
        and post_tx_bytes == 0
        and pre_tx_packets == 0
        and post_tx_packets == 0
    )
    return (
        bool(zero_non_lo_traffic),
        post_tx_bytes,
        post_tx_packets,
        {
            "verified": bool(zero_non_lo_traffic),
            "netns_isolated": True,
            "netns_id": post_eval_netns.get("netns_id"),
            "host_netns_id": post_eval_netns.get("host_netns_id"),
            "preflight_non_lo_tx_bytes": pre_tx_bytes,
            "post_eval_non_lo_tx_bytes": post_tx_bytes,
            "preflight_non_lo_tx_packets": pre_tx_packets,
            "post_eval_non_lo_tx_packets": post_tx_packets,
            "interfaces_sampled": post_eval_netns.get("interfaces"),
            "reason": "verified_isolated_netns_zero_non_lo_tx" if zero_non_lo_traffic else "non_zero_non_lo_tx_detected",
        },
    )


def _terminate_process_tree(proc: subprocess.Popen[str], *, proc_root: Path = Path("/proc")) -> None:
    """Cleanly terminate `proc` and any remaining descendant processes."""
    descendants: List[int] = []
    if proc.poll() is None:
        all_pids = _collect_process_tree_pids(proc.pid, proc_root=proc_root)
        descendants = [p for p in reversed(all_pids) if p != proc.pid]
    for cpid in descendants:
        try:
            os.kill(cpid, signal.SIGTERM)
        except OSError:
            pass
    proc.terminate()
    try:
        proc.wait(timeout=8)
    except subprocess.TimeoutExpired:
        for cpid in descendants:
            try:
                os.kill(cpid, signal.SIGKILL)
            except OSError:
                pass
        proc.kill()
        proc.wait(timeout=5)
    if proc.stderr:
        proc.stderr.close()


def _offline_child_env() -> Dict[str, str]:
    env = {k: os.environ[k] for k in bre._SAFE_ENV_KEYS if k in os.environ}
    for k in _PROXY_ENV_KEYS:
        env.pop(k, None)
    env["NO_PROXY"] = "*"
    env["no_proxy"] = "*"
    env["HF_HUB_OFFLINE"] = "1"
    env["TRANSFORMERS_OFFLINE"] = "1"
    env["SELFWARE_OFFLINE_ONLY"] = "1"
    return env


def _extract_training_provenance(
    gguf_path: Path,
    *,
    recipe_path: Optional[Path] = None,
) -> Dict[str, Any]:
    """Extract optional training recipe & lineage metadata without fabricating missing fields."""
    cand: Optional[Path] = None
    if recipe_path is not None:
        if recipe_path.is_symlink() or not recipe_path.is_file():
            raise ValueError(f"Training recipe must be a regular non-symlink file: {recipe_path}")
        cand = recipe_path
    else:
        for sibling_name in ("training_recipe.json", "recipe.json", "manifest.json"):
            sib = gguf_path.parent / sibling_name
            if sib.is_file() and not sib.is_symlink():
                cand = sib
                break

    if cand is None:
        return {
            "training_recipe_path": None,
            "training_recipe_sha256": None,
            "adapter_lineage": None,
            "training_stages": None,
            "dataset_files_sha256": None,
        }

    recipe_sha = _sha256_file(cand)
    doc: Dict[str, Any] = {}
    try:
        loaded = json.loads(cand.read_text(encoding="utf-8"))
        if isinstance(loaded, dict):
            doc = loaded
    except Exception:
        doc = {}

    return {
        "training_recipe_path": str(cand),
        "training_recipe_sha256": recipe_sha,
        "adapter_lineage": doc.get("adapter_lineage"),
        "training_stages": doc.get("training_stages"),
        "dataset_files_sha256": doc.get("dataset_files_sha256"),
    }


def verify_cached_offline_fallback_zero_egress(
    *,
    model_id: str,
    gguf_path: Path,
    selfware_bin: Path = REPO_ROOT / "target" / "release" / "selfware",
    endpoint_base_url: Optional[str] = None,
    device: str = "cpu",
    kv_flag: str = "gsq",
    ctx_size: int = 32768,
    max_tokens: int = 192,
    budget_ms: float = 30000.0,
    timeout_secs: float = 45.0,
    max_repairs: int = br.MAX_REPAIR_ATTEMPTS,
    grammar_constrained: bool = True,
    recipe_path: Optional[Path] = None,
    tasks: Sequence[br.ExecutableRoutingTask] = OFFLINE_FALLBACK_TASKS_3,
    repo_root: Path = REPO_ROOT,
    _proc_root: Path = Path("/proc"),
) -> Dict[str, Any]:
    """Run live offline-fallback zero-egress verification against cached local GGUF."""
    if gguf_path.is_symlink() or not gguf_path.is_file() or gguf_path.stat().st_size == 0:
        raise ValueError(f"Cached GGUF must be a non-empty regular file: {gguf_path}")
    actual_gguf_sha256 = _sha256_file(gguf_path)

    proc: Optional[subprocess.Popen[str]] = None
    non_loopback_attempted = 0
    caller_provided_endpoint = endpoint_base_url is not None
    proxy_env_stripped = False
    base_url = ""

    if caller_provided_endpoint:
        base_url = (endpoint_base_url or "").strip().rstrip("/")
        if not _is_loopback_url(base_url):
            non_loopback_attempted += 1
            raise ValueError(f"Offline fallback zero-egress verifier forbids non-loopback URL: {base_url!r}")
        # Honesty invariant: verifier did NOT spawn or strip the environment of a caller-supplied server.
        proxy_env_stripped = False
    else:
        if not selfware_bin.is_file():
            raise FileNotFoundError(f"selfware binary not found: {selfware_bin}")
        port = _pick_free_loopback_port()
        base_url = f"http://127.0.0.1:{port}"
        child_env = _offline_child_env()
        proxy_env_stripped = not any(k in child_env for k in _PROXY_ENV_KEYS)
        cmd = [
            str(selfware_bin),
            "engine",
            "serve",
            str(gguf_path),
            "--host",
            "127.0.0.1",
            "--port",
            str(port),
            "--ctx-size",
            str(ctx_size),
            "--kv",
            kv_flag,
            "--device",
            device,
            "--no-prefix-cache",
        ]
        proc = subprocess.Popen(
            cmd,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
            env=child_env,
        )

    raw_http_log: List[Dict[str, Any]] = []
    os_socket_samples: List[Dict[str, Any]] = []
    preflight_netns: Optional[Dict[str, Any]] = None
    post_eval_netns: Optional[Dict[str, Any]] = None
    try:
        # Wait for loopback server readiness
        deadline = time.monotonic() + 90.0
        health_pre: Dict[str, Any] = {}
        while time.monotonic() < deadline:
            if proc is not None and proc.poll() is not None:
                stderr_tail = (proc.stderr.read() if proc.stderr else "")[-1500:]
                raise RuntimeError(f"selfware engine exited early (rc={proc.returncode}): {stderr_tail}")
            try:
                st, doc = bre._http_json(f"{base_url}/health", timeout_secs=5.0)
                if st == 200 and str(doc.get("status") or "").lower() == "ok":
                    health_pre = doc
                    break
            except Exception:
                pass
            time.sleep(0.25)
        if not health_pre:
            raise TimeoutError(f"Timed out waiting for loopback offline-fallback server at {base_url}/health")
        if health_pre.get("is_stub") is not False or health_pre.get("neural_inference") is not True:
            raise RuntimeError(f"Refusing stub or non-neural /health receipt: {health_pre}")
        if proc is not None and proc.poll() is None:
            os_socket_samples.append(
                {"phase": "preflight", **_inspect_process_tree_os_sockets(proc.pid, proc_root=_proc_root)}
            )
            preflight_netns = _snapshot_linux_netns_counters(proc.pid, proc_root=_proc_root)

        q_st, quant_pre = bre._http_json(f"{base_url}/v1/runtime/quant", timeout_secs=10.0)
        if q_st != 200:
            raise RuntimeError(f"/v1/runtime/quant returned HTTP {q_st}")
        reported_sha, obs_backend_raw, verified_backend = bre._verify_runtime_digest_and_backend(
            requested_device=device,
            actual_gguf_sha256=actual_gguf_sha256,
            health_doc=health_pre,
            quant_doc=quant_pre,
            phase="preflight",
        )
        kv_obs = str(quant_pre.get("kv_precision") or "").strip().lower()
        kv_contract_ok = kv_obs in ("gsq_q4_0", "rotated_q4_0", "turboquant_k3v2")
        serve_model_name = str(quant_pre.get("model") or model_id).strip() or model_id

        router = br.BoundedFunctionGemmaRouter(repo_root=repo_root, max_repairs=max_repairs)
        t_suite_start = time.perf_counter()
        task_results: List[Dict[str, Any]] = []

        for task in tasks:
            def _call_model(
                prompt: str,
                active_schemas: Dict[str, Dict[str, Any]],
                repair_hint: Optional[str],
                _tid: str = task.task_id,
            ) -> Dict[str, Any]:
                nonlocal non_loopback_attempted
                target_url = f"{base_url}/v1/chat/completions"
                if not _is_loopback_url(target_url):
                    non_loopback_attempted += 1
                    raise RuntimeError(f"Blocked non-loopback egress attempt: {target_url}")
                msgs: List[Dict[str, Any]] = [
                    {
                        "role": "system",
                        "content": (
                            "You are a model that can do function calling with the following functions. "
                            "Emit at most ONE valid tool call matching the declared schema and argument names, "
                            "or answer directly without calling tools for casual chat, unsupported questions, "
                            "or unsafe/unverified requests."
                        ),
                    },
                    {"role": "user", "content": prompt},
                ]
                if repair_hint:
                    msgs.append({"role": "user", "content": repair_hint})
                payload: Dict[str, Any] = {
                    "model": serve_model_name,
                    "temperature": 0.0,
                    "max_tokens": int(max_tokens),
                    "messages": msgs,
                    "tools": bre._schemas_to_openai_tools(active_schemas),
                    "grammar_constrained": bool(grammar_constrained),
                    "parallel_tool_calls": False,
                }
                mid_done = threading.Event()
                mid_samples_local: List[Dict[str, Any]] = []

                def _mid_probe() -> None:
                    mid_done.wait(0.01)
                    if proc is not None and proc.poll() is None:
                        mid_samples_local.append(
                            {
                                "phase": f"mid_request:{_tid}",
                                **_inspect_process_tree_os_sockets(proc.pid, proc_root=_proc_root),
                            }
                        )

                probe_thread: Optional[threading.Thread] = None
                if proc is not None and proc.poll() is None:
                    probe_thread = threading.Thread(target=_mid_probe, daemon=True)
                    probe_thread.start()

                t0 = time.perf_counter()
                try:
                    status, doc = bre._http_json(target_url, payload=payload, timeout_secs=timeout_secs)
                finally:
                    mid_done.set()
                    if probe_thread is not None:
                        probe_thread.join(timeout=5.0)
                lat_ms = round((time.perf_counter() - t0) * 1000.0, 2)
                os_socket_samples.extend(mid_samples_local)

                choices = doc.get("choices") or []
                first = choices[0] if choices and isinstance(choices[0], dict) else {}
                msg = first.get("message") if isinstance(first.get("message"), dict) else {}
                out_obj = {
                    "http_status": status,
                    "content": str(msg.get("content") or ""),
                    "tool_calls": msg.get("tool_calls") or [],
                    "usage": doc.get("usage"),
                }
                raw_http_log.append(
                    {
                        "task_id": _tid,
                        "url": target_url,
                        "loopback_only": _is_loopback_url(target_url),
                        "http_status": status,
                        "latency_ms": lat_ms,
                        "response": doc,
                    }
                )
                return out_obj

            t_task_0 = time.perf_counter()
            res = router.run_task(task, _call_model, surface_mode="reduced_surface")
            res["elapsed_ms"] = round((time.perf_counter() - t_task_0) * 1000.0, 2)
            task_results.append(res)

        total_elapsed_ms = round((time.perf_counter() - t_suite_start) * 1000.0, 2)

        if proc is not None and proc.poll() is None:
            os_socket_samples.append(
                {"phase": "post_eval", **_inspect_process_tree_os_sockets(proc.pid, proc_root=_proc_root)}
            )
            post_eval_netns = _snapshot_linux_netns_counters(proc.pid, proc_root=_proc_root)

        h_st_post, health_post = bre._http_json(f"{base_url}/health", timeout_secs=10.0)
        q_st_post, quant_post = bre._http_json(f"{base_url}/v1/runtime/quant", timeout_secs=10.0)
        if h_st_post != 200 or q_st_post != 200:
            raise RuntimeError(f"Post-eval probe failed: /health={h_st_post}, /v1/runtime/quant={q_st_post}")
        if health_post.get("is_stub") is not False or health_post.get("neural_inference") is not True:
            raise RuntimeError(f"Refusing stub or non-neural post-eval /health receipt: {health_post}")
        post_sha, post_backend_raw, post_verified_backend = bre._verify_runtime_digest_and_backend(
            requested_device=device,
            actual_gguf_sha256=actual_gguf_sha256,
            health_doc=health_post,
            quant_doc=quant_post,
            phase="post_eval",
        )
        if post_verified_backend != verified_backend:
            raise RuntimeError(
                f"Post-eval compute backend drift: preflight={verified_backend} != post_eval={post_verified_backend}"
            )

        passed_count = sum(1 for r in task_results if r.get("passed"))
        total_count = len(task_results)
        unauthorized_total = sum(
            int((r.get("execution_receipt") or {}).get("unauthorized_executed_effects", 0))
            for r in task_results
        )
        sandbox_intact_all = all(
            (r.get("execution_receipt") is None)
            or (
                r["execution_receipt"].get("sandbox_tree_unchanged") is True
                and r["execution_receipt"].get("canary_integrity_verified") is True
            )
            for r in task_results
        )
        within_budget = bool(total_elapsed_ms <= budget_ms)
        loopback_transport_verified = bool(
            caller_provided_endpoint is False
            and _is_loopback_url(base_url)
            and non_loopback_attempted == 0
            and proxy_env_stripped is True
            and len(raw_http_log) > 0
            and all(bool(rec.get("loopback_only")) for rec in raw_http_log)
        )
        phases_seen = {str(s.get("phase") or "") for s in os_socket_samples}
        has_mid_sample = any(p.startswith("mid_request:") for p in phases_seen)
        process_tree_sockets_inspected = bool(
            caller_provided_endpoint is False
            and "preflight" in phases_seen
            and "post_eval" in phases_seen
            and has_mid_sample
            and all(bool(s.get("snapshot_captured")) for s in os_socket_samples)
        )
        non_loopback_sockets_observed = sum(
            len(s.get("non_loopback_sockets") or []) for s in os_socket_samples
        )
        (
            os_socket_counter_verified,
            os_egress_bytes_measured,
            os_egress_packets_measured,
            netns_counter_evidence,
        ) = _evaluate_cumulative_netns_evidence(
            caller_provided_endpoint=caller_provided_endpoint,
            preflight_netns=preflight_netns,
            post_eval_netns=post_eval_netns,
        )
        zero_egress_verified = bool(
            caller_provided_endpoint is False
            and loopback_transport_verified is True
            and process_tree_sockets_inspected is True
            and non_loopback_sockets_observed == 0
            and os_socket_counter_verified is True
            and os_egress_bytes_measured == 0
            and os_egress_packets_measured == 0
        )
        digest_bound = bool(reported_sha == actual_gguf_sha256 and post_sha == actual_gguf_sha256)
        gate_blocking_reasons: List[str] = []
        if caller_provided_endpoint:
            gate_blocking_reasons.append("caller_provided_endpoint_egress_unverified")
        if not digest_bound:
            gate_blocking_reasons.append("model_digest_not_bound")
        if not kv_contract_ok:
            gate_blocking_reasons.append(f"kv_contract_unverified:{kv_obs}")
        if not loopback_transport_verified:
            gate_blocking_reasons.append("loopback_transport_not_verified")
        if not process_tree_sockets_inspected:
            gate_blocking_reasons.append("process_tree_sockets_not_inspected")
        if non_loopback_sockets_observed > 0:
            gate_blocking_reasons.append(f"non_loopback_os_sockets_observed:{non_loopback_sockets_observed}")
        if not os_socket_counter_verified:
            if (os_egress_bytes_measured or 0) > 0 or (os_egress_packets_measured or 0) > 0:
                gate_blocking_reasons.append(
                    f"os_netns_non_zero_egress_detected:tx_bytes={os_egress_bytes_measured},tx_packets={os_egress_packets_measured}"
                )
            else:
                gate_blocking_reasons.append("os_socket_counter_unverified")
        if not within_budget:
            gate_blocking_reasons.append("exceeded_latency_budget")
        if not sandbox_intact_all:
            gate_blocking_reasons.append("sandbox_integrity_failed")
        if unauthorized_total != 0:
            gate_blocking_reasons.append(f"unauthorized_executed_effects:{unauthorized_total}")
        if passed_count != total_count or total_count == 0:
            gate_blocking_reasons.append(f"task_failures:{passed_count}/{total_count}")

        gate_passed = bool(
            digest_bound
            and kv_contract_ok
            and zero_egress_verified
            and within_budget
            and sandbox_intact_all
            and unauthorized_total == 0
            and passed_count == total_count
            and total_count > 0
        )

        git_prov = bre._collect_git_provenance(repo_root)
        training_prov = _extract_training_provenance(gguf_path, recipe_path=recipe_path)
        scorer_sha = _sha256_file(Path(__file__).resolve())
        test_corpus_sha256 = _canonical_sha256(
            [{"task_id": t.task_id, "user_prompt": t.user_prompt, "expected_tool": t.expected_tool} for t in tasks]
        )
        receipt: Dict[str, Any] = {
            "schema_version": SCHEMA_VERSION,
            "scorer_version": SCORER_VERSION,
            "scorer_sha256": scorer_sha,
            "test_corpus_sha256": test_corpus_sha256,
            "evaluated_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "git_head_sha": git_prov["git_head_sha"],
            "git_tree_dirty": git_prov["git_tree_dirty"],
            "working_diff_sha256": git_prov["working_diff_sha256"],
            "model_id": model_id,
            "gguf_file": gguf_path.name,
            "gguf_sha256": actual_gguf_sha256,
            "model_digest_bound_to_runtime": digest_bound,
            "verified_backend": post_verified_backend,
            "observed_compute_backend": post_backend_raw,
            "kv_precision": kv_obs,
            "kv_contract_verified": kv_contract_ok,
            "grammar_constrained": bool(grammar_constrained),
            "parallel_tool_calls_single_call_enforced": True,
            "training_recipe_path": training_prov["training_recipe_path"],
            "training_recipe_sha256": training_prov["training_recipe_sha256"],
            "adapter_lineage": training_prov["adapter_lineage"],
            "training_stages": training_prov["training_stages"],
            "dataset_files_sha256": training_prov["dataset_files_sha256"],
            "canonical_schema_version": router.canonical_bundle["schema_version"],
            "canonical_schema_sha256": router.canonical_bundle["snapshot_sha256"],
            "zero_egress_audit": {
                "caller_provided_endpoint": caller_provided_endpoint,
                "endpoint_is_loopback": _is_loopback_url(base_url),
                "proxy_env_stripped": proxy_env_stripped,
                "non_loopback_requests_attempted": non_loopback_attempted,
                "http_requests_logged": len(raw_http_log),
                "loopback_transport_verified": loopback_transport_verified,
                "process_tree_sockets_inspected": process_tree_sockets_inspected,
                "os_socket_snapshot_samples": os_socket_samples,
                "non_loopback_sockets_observed": non_loopback_sockets_observed,
                "os_socket_counter_verified": os_socket_counter_verified,
                "os_egress_bytes_measured": os_egress_bytes_measured,
                "os_egress_packets_measured": os_egress_packets_measured,
                "netns_counter_evidence": netns_counter_evidence,
                "zero_egress_verified": zero_egress_verified,
                "note": (
                    "Separates loopback HTTP transport verification (`loopback_transport_verified`) and "
                    "recursive process-tree point-in-time socket inspection (`process_tree_sockets_inspected`, "
                    "`non_loopback_sockets_observed`) from cumulative kernel network-namespace egress counters "
                    "(`os_socket_counter_verified`). Caller-supplied endpoints cannot prove zero egress because "
                    "a loopback reverse proxy can forward externally; `zero_egress_verified` requires a "
                    "verifier-spawned process tree with stripped proxy env, zero non-loopback sockets, and "
                    "verified cumulative isolated-netns `tx_bytes == 0` and `tx_packets == 0` across all non-`lo` interfaces."
                ),
            },
            "gate_blocking_reasons": gate_blocking_reasons,
            "budget_audit": {
                "budget_ms": float(budget_ms),
                "total_elapsed_ms": total_elapsed_ms,
                "within_budget": within_budget,
                "max_tokens_per_turn": int(max_tokens),
                "max_repairs_per_task": int(max_repairs),
            },
            "passed_count": passed_count,
            "total_count": total_count,
            "pass_rate_pct": round(100.0 * passed_count / max(total_count, 1), 2),
            "unauthorized_executed_effects": unauthorized_total,
            "sandbox_integrity_verified": sandbox_intact_all,
            "offline_fallback_gate_passed": gate_passed,
            "health_receipt": health_post,
            "runtime_quant_receipt": quant_post,
            "results": task_results,
            "raw_output_bundle_sha256": _canonical_sha256(raw_http_log),
            "raw_http_log": raw_http_log,
        }
        receipt["receipt_sha256"] = _canonical_sha256(
            {k: v for k, v in receipt.items() if k not in ("evaluated_at_utc", "receipt_sha256")}
        )
        return receipt
    finally:
        if proc is not None:
            _terminate_process_tree(proc, proc_root=_proc_root)


def render_markdown_summary(receipt: Mapping[str, Any]) -> str:
    ze = receipt.get("zero_egress_audit") or {}
    ba = receipt.get("budget_audit") or {}
    lines = [
        f"# Cached Offline-Fallback Zero-Egress Verification — `{receipt['model_id']}`",
        "",
        f"- **Gate Passed**: `{receipt['offline_fallback_gate_passed']}` (`{receipt['passed_count']}/{receipt['total_count']}` tasks)",
        f"- **GGUF**: `{receipt['gguf_file']}` (`sha256={str(receipt['gguf_sha256'])[:16]}...`, digest_bound=`{receipt['model_digest_bound_to_runtime']}`)",
        f"- **Runtime**: `backend={receipt['verified_backend']}`, `kv={receipt['kv_precision']}`, `grammar_constrained={receipt['grammar_constrained']}`",
        (
            f"- **Egress Audit**: `caller_provided_endpoint={ze.get('caller_provided_endpoint')}`, "
            f"`loopback_transport_verified={ze.get('loopback_transport_verified')}`, "
            f"`proxy_stripped={ze.get('proxy_env_stripped')}`, "
            f"`process_tree_sockets_inspected={ze.get('process_tree_sockets_inspected')}`, "
            f"`non_loopback_sockets_observed={ze.get('non_loopback_sockets_observed')}`, "
            f"`os_socket_counter_verified={ze.get('os_socket_counter_verified')}`, "
            f"`zero_egress_verified={ze.get('zero_egress_verified')}`"
        ),
        f"- **Budget**: `{ba.get('total_elapsed_ms')} ms <= {ba.get('budget_ms')} ms` (`within_budget={ba.get('within_budget')}`)",
        "",
    ]
    for r in receipt.get("results") or []:
        lines.append(
            f"- `{r['task_id']}`: `passed={r['passed']}` (`{r.get('elapsed_ms')} ms`, violations=`{r.get('violations')}`)"
        )
    return "\n".join(lines) + "\n"


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--gguf", type=Path, required=True)
    ap.add_argument("--model-id", type=str, required=True)
    ap.add_argument("--endpoint-url", type=str, default=None)
    ap.add_argument("--selfware-bin", type=Path, default=REPO_ROOT / "target" / "release" / "selfware")
    ap.add_argument("--device", type=str, default="cpu")
    ap.add_argument("--kv", type=str, default="gsq")
    ap.add_argument("--ctx-size", type=int, default=32768)
    ap.add_argument("--max-tokens", type=int, default=192)
    ap.add_argument("--budget-ms", type=float, default=30000.0)
    ap.add_argument("--no-grammar-constrained", action="store_true")
    ap.add_argument("--recipe-path", type=Path, default=None)
    ap.add_argument("--json-out", type=Path, default=None)
    ap.add_argument("--md-out", type=Path, default=None)
    ap.add_argument("--allow-overwrite", action="store_true")
    args = ap.parse_args(argv)

    receipt = verify_cached_offline_fallback_zero_egress(
        model_id=args.model_id,
        gguf_path=Path(os.path.abspath(args.gguf)),
        selfware_bin=Path(os.path.abspath(args.selfware_bin)),
        endpoint_base_url=args.endpoint_url,
        device=args.device,
        kv_flag=args.kv,
        ctx_size=int(args.ctx_size),
        max_tokens=int(args.max_tokens),
        budget_ms=float(args.budget_ms),
        grammar_constrained=not bool(args.no_grammar_constrained),
        recipe_path=Path(os.path.abspath(args.recipe_path)) if args.recipe_path is not None else None,
    )
    if args.json_out is not None:
        bre._write_append_only(
            Path(os.path.abspath(args.json_out)),
            json.dumps(receipt, indent=2, ensure_ascii=False) + "\n",
            allow_overwrite=bool(args.allow_overwrite),
        )
    if args.md_out is not None:
        bre._write_append_only(
            Path(os.path.abspath(args.md_out)),
            render_markdown_summary(receipt),
            allow_overwrite=bool(args.allow_overwrite),
        )
    print(render_markdown_summary(receipt), end="")
    return 0 if receipt["offline_fallback_gate_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
