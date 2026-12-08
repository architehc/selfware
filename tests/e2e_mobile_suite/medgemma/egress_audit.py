"""Multi-layer 0 B cloud egress & iOS/Android simulator vault-leak auditor."""

from __future__ import annotations

import re
from pathlib import Path
from typing import Any, Dict, List, Optional

from .env import FORBIDDEN_DEVICE_SERIAL, get_env_snapshot, run_scrubbed_cmd
from .ffi_client import MedGemmaFfiClient
from .oracles import scan_vault_for_canaries, verify_swmv_header
from .schemas import validate_privacy_ledger_response


def audit_rust_privacy_ledger(client: MedGemmaFfiClient, handle: int) -> Dict[str, Any]:
    """Verify Rust PrivacyLedger records 0 cloud bytes and airgapped=True."""
    payload = client.privacy_ledger(handle)
    validate_privacy_ledger_response(payload)
    if payload.get("airgapped") is not True:
        raise AssertionError(f"Expected airgapped=True in sovereign mode, got {payload}")
    ledger = payload["ledger"]
    if type(ledger.get("cloud_bytes_sent")) is not int or ledger.get("cloud_bytes_sent") != 0:
        raise AssertionError(f"Cloud egress detected in PrivacyLedger: {ledger}")
    return payload


def audit_vault_directory(
    vault_dir: Path,
    canaries: List[str],
    *,
    expect_empty: bool = False,
) -> None:
    """Verify vault directory contains zero plaintext leaks and valid SWMV blobs."""
    findings = scan_vault_for_canaries(vault_dir, canaries, forbid_plaintext_exts=True)
    if findings:
        raise AssertionError("Vault plaintext/leak findings:\n" + "\n".join(findings))

    enc_files = sorted(vault_dir.rglob("*.enc")) if vault_dir.exists() else []
    if expect_empty and enc_files:
        raise AssertionError(f"Expected 0 encrypted vault files, found: {[str(p) for p in enc_files]}")
    for enc in enc_files:
        ok, detail = verify_swmv_header(enc)
        if not ok:
            raise AssertionError(f"Corrupt/non-SWMV vault blob: {detail}")


def audit_process_sockets(pid: int) -> List[str]:
    """Inspect active TCP/UDP outbound sockets for a live process via lsof."""
    res = run_scrubbed_cmd(["lsof", "-n", "-P", "-i", "-a", "-p", str(pid)], timeout=10.0)
    if res.returncode not in (0, 1):
        raise RuntimeError(f"lsof failed (rc={res.returncode}): {res.stderr}")
    outbound: List[str] = []
    for line in res.stdout.splitlines()[1:]:
        if "->" in line and ("ESTABLISHED" in line or "SYN_SENT" in line or "UDP" in line):
            # Ignore loopback-only remote endpoints (anchor to -> so 127.0.0.10 etc. are not masked)
            if not re.search(r"->(?:127\.0\.0\.1|\[::1\])(?::|\s|$)", line):
                outbound.append(line.strip())
    return outbound


def get_ios_app_container(
    udid: str,
    bundle_id: str = "design.selfware.substrate",
) -> Optional[Path]:
    res = run_scrubbed_cmd(
        ["/usr/bin/xcrun", "simctl", "get_app_container", udid, bundle_id, "data"],
        timeout=10.0,
    )
    if res.returncode != 0:
        return None
    val = res.stdout.strip()
    return Path(val) if val else None


def capture_ios_screenshot(udid: str, out_path: Path) -> Path:
    out_path.parent.mkdir(parents=True, exist_ok=True)
    res = run_scrubbed_cmd(
        ["/usr/bin/xcrun", "simctl", "io", udid, "screenshot", str(out_path)],
        timeout=15.0,
    )
    if res.returncode != 0:
        raise RuntimeError(f"xcrun simctl screenshot failed: {res.stderr}")
    return out_path


def audit_ios_simulator_vault_wiped(
    udid: str,
    bundle_id: str = "design.selfware.substrate",
    canaries: Optional[List[str]] = None,
) -> Dict[str, Any]:
    """Check iOS Simulator app container for zero .selfware-ios-simulator.key and zero vault entries."""
    container = get_ios_app_container(udid, bundle_id)
    if container is None:
        return {"container_found": False, "sim_key_present": False, "enc_count": 0}
    vault_root = container / "Library" / "Application Support" / "SelfwareSubstrate" / "vault"
    sim_key = vault_root / ".selfware-ios-simulator.key"
    enc_files = list(vault_root.rglob("*.enc")) if vault_root.exists() else []
    if canaries and vault_root.exists():
        audit_vault_directory(vault_root, canaries, expect_empty=True)
    return {
        "container_found": True,
        "container": str(container),
        "sim_key_present": sim_key.exists(),
        "enc_count": len(enc_files),
    }


def _assert_not_forbidden_serial(serial: str) -> None:
    if FORBIDDEN_DEVICE_SERIAL in serial:
        raise RuntimeError(f"Refusing to touch forbidden physical device {FORBIDDEN_DEVICE_SERIAL}")


_PACKAGE_UID_RE = re.compile(r"\b(?:userId|appId|uid)=(\d+)\b")
_STANZA_OR_SECTION_BOUNDARY_RE = re.compile(
    r"^\s*(?:Package|Permission|SharedUser) \[|^[A-Za-z][A-Za-z0-9 _-]*:\s*$",
    re.MULTILINE,
)


def parse_android_package_uid(
    raw_output: str,
    package: str = "design.selfware.substrate",
) -> Optional[int]:
    """Extract UID from `dumpsys package` output across Android 14+ (appId/uid) and legacy (userId)."""
    if not raw_output:
        return None
    normalized = raw_output.replace("\r", "")
    pkg_match = re.search(
        rf"^\s*Package \[{re.escape(package)}\](?:\s|\(|:|$)",
        normalized,
        re.MULTILINE,
    )
    if pkg_match is not None:
        rest = normalized[pkg_match.end():]
        next_boundary = _STANZA_OR_SECTION_BOUNDARY_RE.search(rest)
        stanza = rest[: next_boundary.start()] if next_boundary is not None else rest
        m = _PACKAGE_UID_RE.search(stanza)
        return int(m.group(1)) if m else None
    if _STANZA_OR_SECTION_BOUNDARY_RE.search(normalized):
        return None
    m = _PACKAGE_UID_RE.search(normalized)
    return int(m.group(1)) if m else None


def get_android_package_uid(adb_bin: str, serial: str, package: str = "design.selfware.substrate") -> Optional[int]:
    _assert_not_forbidden_serial(serial)
    res = run_scrubbed_cmd([adb_bin, "-s", serial, "shell", "dumpsys", "package", package], timeout=10.0)
    if res.returncode != 0:
        return None
    return parse_android_package_uid(res.stdout, package)


def is_android_package_installed(adb_bin: str, serial: str, package: str = "design.selfware.substrate") -> bool:
    _assert_not_forbidden_serial(serial)
    res = run_scrubbed_cmd([adb_bin, "-s", serial, "shell", "pm", "list", "packages", package], timeout=10.0)
    if res.returncode != 0:
        return False
    return re.search(rf"^package:{re.escape(package)}$", res.stdout.replace("\r", ""), re.MULTILINE) is not None


_IDENT_UID_LINE_RE = re.compile(r"^\s*ident=\[.*?\]\s+.*?\buid=(-?\d+)\b")
_BUCKET_TB_RE = re.compile(r"^\s+(?:st|rb|bucketStart)=\d+\b.*?\btb=(\d+)\b")


def parse_android_netstats_uid_tx(raw_output: str, uid: int) -> List[int]:
    """Extract all tb= byte counts from ident=[...] uid=<uid> NetworkStatsHistory stanzas."""
    tx_values: List[int] = []
    in_target_block = False
    target_indent = 0
    for line in raw_output.splitlines():
        if line.lstrip().startswith("ident=["):
            m = _IDENT_UID_LINE_RE.match(line)
            if m and int(m.group(1)) == uid:
                in_target_block = True
                target_indent = len(line) - len(line.lstrip())
            else:
                in_target_block = False
            continue
        if in_target_block:
            if not line.strip():
                in_target_block = False
                continue
            indent = len(line) - len(line.lstrip())
            if indent <= target_indent:
                in_target_block = False
                continue
            tb_match = _BUCKET_TB_RE.match(line)
            if tb_match:
                tx_values.append(int(tb_match.group(1)))
    return tx_values


def audit_android_emulator_netstats(
    adb_bin: str,
    serial: str,
    uid: int,
) -> Dict[str, Any]:
    """Inspect kernel netstats on emulator-5554 for UID TX bytes == 0."""
    _assert_not_forbidden_serial(serial)
    res = run_scrubbed_cmd([adb_bin, "-s", serial, "shell", "dumpsys", "netstats", "detail"], timeout=12.0)
    if res.returncode != 0:
        raise RuntimeError(f"dumpsys netstats failed: {res.stderr}")
    tx_values = parse_android_netstats_uid_tx(res.stdout, uid)
    total_tx = sum(tx_values)
    if total_tx > 0:
        raise AssertionError(f"Non-zero Android UID {uid} TX bytes detected in netstats: {total_tx}")
    return {"uid": uid, "tx_bytes": total_tx, "samples": len(tx_values)}


def audit_android_emulator_vault(
    adb_bin: str,
    serial: str,
    package: str = "design.selfware.substrate",
) -> Dict[str, Any]:
    """Inspect app-private files/ and no_backup/ on emulator-5554 via run-as."""
    _assert_not_forbidden_serial(serial)
    res = run_scrubbed_cmd(
        [adb_bin, "-s", serial, "shell", "run-as", package, "find", "files", "no_backup", "-type", "f"],
        timeout=10.0,
    )
    files = [line.strip() for line in res.stdout.splitlines() if line.strip() and "No such file" not in line]
    bad = [f for f in files if f.endswith((".json", ".txt", ".swl", ".db", ".sqlite", ".key"))]
    if bad:
        raise AssertionError(f"Plaintext/unencrypted files found in Android sandbox: {bad}")
    return {"files": files, "enc_files": [f for f in files if f.endswith(".enc")]}


def capture_android_screenshot(adb_bin: str, serial: str, out_path: Path) -> Path:
    _assert_not_forbidden_serial(serial)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    snap = get_env_snapshot()
    import subprocess
    from .env import build_scrubbed_env

    proc = subprocess.run(
        [adb_bin, "-s", serial, "exec-out", "screencap", "-p"],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=build_scrubbed_env(workspace_root=Path(snap.workspace_root)),
        timeout=15.0,
        check=False,
    )
    if proc.returncode != 0 or not proc.stdout.startswith(b"\x89PNG"):
        raise RuntimeError(f"Android screencap failed (rc={proc.returncode})")
    out_path.write_bytes(proc.stdout)
    return out_path
