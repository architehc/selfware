"""Safe live target orchestration for host Rust/SwiftPM/Gradle, Android emulator-5554,
API 37 Compose isolation, read-only/gated Solana Seeker, iOS Simulator, and BrowserStack REST v2.
"""

from __future__ import annotations

import json
import re
import subprocess
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

from .env import (
    ANDROID_APP_PACKAGE,
    ANDROID_TEST_RUNNER,
    SEEKER_SERIAL,
    build_scrubbed_env,
    get_browserstack_curl_auth_pair,
    get_env_snapshot,
    has_browserstack_creds,
    run_cmd,
)

NON_COMPOSE_ANDROID_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.HardwareProbeInstrumentedTest",
    "design.selfware.substrate.SelfwareNeuralBenchmarkTest",
    "design.selfware.substrate.WorkspaceAndCompatibilityInstrumentedTest",
    "design.selfware.substrate.NativeSubstrateLaunchInstrumentedTest",
)

COMPOSE_ANDROID_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.SelfwareSubstrateInstrumentedTest",
    "design.selfware.substrate.ResponsiveViewportComposeTest",
    "design.selfware.substrate.E2ESubstrateComposeTest",
    "design.selfware.substrate.HealthDiagnosticsInstrumentedTest",
    "design.selfware.substrate.M5SubstrateComposeTest",
)


def parse_android_sdk_int(raw_prop: str) -> Optional[int]:
    val = (raw_prop or "").strip()
    if not val:
        return None
    m = re.match(r"^(\d+)$", val)
    return int(m.group(1)) if m else None


def _extract_indented_section(text: str, header_name: str) -> str:
    """Extract inline and deeper-indented lines belonging to `header_name`."""
    lines = text.splitlines()
    collected: List[str] = []
    in_section = False
    section_indent = 0
    header_re = re.compile(rf"^(\s*){re.escape(header_name)}\b(.*)$")
    for line in lines:
        if not in_section:
            m = header_re.match(line)
            if m:
                in_section = True
                section_indent = len(m.group(1))
                collected.append(line)
        else:
            if not line.strip():
                continue
            indent = len(line) - len(line.lstrip(" \t"))
            if indent <= section_indent:
                in_section = False
                m = header_re.match(line)
                if m:
                    in_section = True
                    section_indent = len(m.group(1))
                    collected.append(line)
            else:
                collected.append(line)
    return "\n".join(collected)


def is_android_screen_locked_from_dumpsys(dumpsys_power: str, dumpsys_window: str) -> bool:
    """Detect locked/sleeping keyguard from read-only dumpsys output."""
    if re.search(r"\bmWakefulness=(?:Asleep|Dozing|Dreaming)\b", dumpsys_power):
        return True
    if re.search(
        r"\b(?:isStatusBarKeyguard|mShowingLockscreen|keyguardShowing|mDreamingLockscreen|mKeyguardShowing|mIsKeyguardShowing)=true\b"
        r"|\bdeviceLocked=1\b"
        r"|\bscreenState=SCREEN_STATE_OFF\b"
        r"|\binteractiveState=INTERACTIVE_STATE_SLEEP\b",
        dumpsys_window,
    ):
        return True
    delegate_section = _extract_indented_section(dumpsys_window, "KeyguardServiceDelegate")
    if delegate_section and re.search(r"\bshowing=true\b", delegate_section):
        return True
    monitor_section = _extract_indented_section(dumpsys_window, "KeyguardStateMonitor")
    if monitor_section and re.search(r"\bmIsShowing=true\b", monitor_section):
        return True
    return False


def probe_android_target_state(
    adb_bin: str,
    serial: str,
    *,
    allow_seeker: bool = False,
) -> Dict[str, Any]:
    sdk_res = run_cmd(
        [adb_bin, "-s", serial, "shell", "getprop", "ro.build.version.sdk"],
        timeout=10.0,
        allow_seeker=allow_seeker,
    )
    sdk_int = parse_android_sdk_int(sdk_res.stdout) if sdk_res.returncode == 0 else None

    power_res = run_cmd(
        [adb_bin, "-s", serial, "shell", "dumpsys", "power"],
        timeout=10.0,
        allow_seeker=allow_seeker,
    )
    win_res = run_cmd(
        [adb_bin, "-s", serial, "shell", "dumpsys", "window", "policy"],
        timeout=10.0,
        allow_seeker=allow_seeker,
    )
    if power_res.returncode != 0 or win_res.returncode != 0:
        locked = True
    else:
        locked = is_android_screen_locked_from_dumpsys(power_res.stdout, win_res.stdout)
    return {
        "serial": serial,
        "sdk_int": sdk_int,
        "screen_locked": locked,
        "compose_supported": not locked and (sdk_int is None or sdk_int < 37),
        "compose_skip_reason": (
            "SKIPPED_LOCKED_SCREEN"
            if locked
            else ("SKIPPED_API37_UPSTREAM_ESPRESSO" if sdk_int is not None and sdk_int >= 37 else None)
        ),
    }


def run_android_instrumented_isolated(
    adb_bin: str,
    serial: str,
    *,
    sdk_int: Optional[int],
    screen_locked: bool,
    allow_seeker: bool = False,
    classes_present: Optional[List[str]] = None,
) -> Dict[str, Any]:
    """Run non-Compose hardware tests on all targets; isolate Compose on locked or API 37+ targets."""
    non_compose_classes = [
        c for c in NON_COMPOSE_ANDROID_CLASSES if classes_present is None or c in classes_present
    ]
    compose_classes = [
        c for c in COMPOSE_ANDROID_CLASSES if classes_present is None or c in classes_present
    ]

    if not non_compose_classes:
        non_compose_report: Dict[str, Any] = {
            "status": "SKIPPED",
            "reason": "no_classes_selected",
            "classes": [],
            "output_tail": "",
        }
    else:
        non_compose_arg = ",".join(non_compose_classes)
        nc_res = run_cmd(
            [
                adb_bin, "-s", serial, "shell", "am", "instrument", "-w",
                "-e", "class", non_compose_arg, ANDROID_TEST_RUNNER,
            ],
            timeout=240.0,
            allow_seeker=allow_seeker,
        )
        nc_ok = (
            nc_res.returncode == 0
            and re.search(r"\bOK\s+\(([1-9]\d*)\s+tests?\)", nc_res.stdout) is not None
            and "FAILURES!!!" not in nc_res.stdout
        )
        non_compose_report = {
            "status": "PASS" if nc_ok else "FAIL",
            "classes": non_compose_classes,
            "output_tail": (nc_res.stdout + nc_res.stderr)[-800:],
        }

    if screen_locked:
        compose_report: Dict[str, Any] = {
            "status": "SKIPPED",
            "reason": "SKIPPED_LOCKED_SCREEN",
            "passed": 0,
            "failed": 0,
        }
    elif sdk_int is not None and sdk_int >= 37:
        compose_report = {
            "status": "SKIPPED",
            "reason": "SKIPPED_API37_UPSTREAM_ESPRESSO",
            "passed": 0,
            "failed": 0,
        }
    elif not compose_classes:
        compose_report = {
            "status": "SKIPPED",
            "reason": "no_classes_selected",
            "passed": 0,
            "failed": 0,
        }
    else:
        c_res = run_cmd(
            [
                adb_bin, "-s", serial, "shell", "am", "instrument", "-w",
                "-e", "class", ",".join(compose_classes), ANDROID_TEST_RUNNER,
            ],
            timeout=240.0,
            allow_seeker=allow_seeker,
        )
        c_ok = (
            c_res.returncode == 0
            and re.search(r"\bOK\s+\(([1-9]\d*)\s+tests?\)", c_res.stdout) is not None
            and "FAILURES!!!" not in c_res.stdout
        )
        compose_report = {
            "status": "PASS" if c_ok else "FAIL",
            "reason": "ok" if c_ok else "compose_instrumented_failed",
            "passed": 1 if c_ok else 0,
            "failed": 0 if c_ok else 1,
            "output_tail": (c_res.stdout + c_res.stderr)[-800:],
        }

    return {
        "serial": serial,
        "sdk_int": sdk_int,
        "non_compose": non_compose_report,
        "compose": compose_report,
    }


def run_ios_swiftpm_tests() -> Dict[str, Any]:
    snap = get_env_snapshot()
    if not snap.swift_bin:
        return {"status": "SKIPPED", "reason": "SWIFT_MISSING"}
    pkg_dir = Path(snap.workspace_root) / "mobile" / "ios" / "SelfwareSubstrate"
    lib_dir = str(Path(snap.cargo_target_dir) / "release")
    if not (Path(lib_dir) / "libselfware_mobile.a").is_file():
        lib_dir = str(Path(snap.cargo_target_dir) / "debug")
    res = run_cmd(
        [snap.swift_bin, "test"],
        cwd=pkg_dir,
        env_overrides={"SELFWARE_MOBILE_LIB_DIR": lib_dir},
        timeout=240.0,
    )
    ok = res.returncode == 0
    return {
        "status": "PASS" if ok else "FAIL",
        "returncode": res.returncode,
        "output_tail": (res.stdout + res.stderr)[-800:],
    }


def run_ios_simulator_xcodebuild(udid: str) -> Dict[str, Any]:
    snap = get_env_snapshot()
    if not snap.xcodebuild_bin:
        return {"status": "SKIPPED", "reason": "XCODEBUILD_MISSING"}
    proj = Path(snap.workspace_root) / "mobile" / "ios" / "SelfwareSubstrateApp" / "SelfwareSubstrate.xcodeproj"
    if not proj.exists():
        return {"status": "SKIPPED", "reason": "XCODEPROJ_MISSING"}
    res = run_cmd(
        [
            snap.xcodebuild_bin,
            "-project", str(proj),
            "-scheme", "SelfwareSubstrate",
            "-destination", f"platform=iOS Simulator,id={udid}",
            "CODE_SIGNING_ALLOWED=NO",
            "-only-testing:SelfwareSubstrateTests",
            "test",
        ],
        timeout=300.0,
    )
    ok = res.returncode == 0
    return {
        "status": "PASS" if ok else "FAIL",
        "udid": udid,
        "returncode": res.returncode,
        "output_tail": (res.stdout + res.stderr)[-800:],
    }


def _has_ctrl_chars(val: str) -> bool:
    return any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in val)


def _escape_curl_cfg_value(val: str) -> str:
    return val.replace("\\", "\\\\").replace('"', '\\"')


def invoke_browserstack_rest_v2(endpoint_url: str, payload: Optional[Dict[str, Any]] = None) -> Dict[str, Any]:
    """Call BrowserStack App Automate REST v2 strictly via `curl -K -` stdin (no creds in args/logs)."""
    if not has_browserstack_creds():
        return {"status": "SKIPPED", "reason": "SKIPPED_NO_BROWSERSTACK_CREDS"}
    pair = get_browserstack_curl_auth_pair()
    assert pair is not None
    user, key = pair
    if _has_ctrl_chars(user) or _has_ctrl_chars(key) or _has_ctrl_chars(endpoint_url):
        return {"status": "FAIL", "reason": "invalid_browserstack_control_chars"}
    if not endpoint_url.startswith("https://"):
        return {"status": "FAIL", "reason": "invalid_browserstack_url"}

    # Enforce privacy-safe BrowserStack session options when posting build payload
    if payload is not None:
        payload = dict(payload)
        payload["video"] = False
        payload["networkLogs"] = False
        payload["deviceLogs"] = True

    quoted_user = _escape_curl_cfg_value(f"{user}:{key}")
    quoted_url = _escape_curl_cfg_value(endpoint_url)
    cfg_lines = [f'user = "{quoted_user}"', f'url = "{quoted_url}"', "silent", "show-error"]
    cmd = ["curl", "-K", "-", "-w", "\n%{http_code}"]
    if payload is not None:
        cmd.extend(["-H", "Content-Type: application/json", "-d", json.dumps(payload)])
    proc = subprocess.run(
        cmd,
        input="\n".join(cfg_lines) + "\n",
        env=build_scrubbed_env(),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=30.0,
        check=False,
    )
    if proc.returncode != 0:
        return {"status": "FAIL", "reason": f"curl_error_{proc.returncode}"}
    raw_out = proc.stdout.rstrip("\r\n")
    body, sep, code_str = raw_out.rpartition("\n")
    if not sep:
        body, code_str = "", raw_out.strip()
    else:
        code_str = code_str.strip()
    if not code_str.isdigit():
        return {"status": "FAIL", "reason": "invalid_http_status"}
    http_status = int(code_str)
    if http_status < 200 or http_status >= 300:
        return {"status": "FAIL", "reason": f"http_error_{http_status}", "http_status": http_status}
    try:
        data = json.loads(body)
    except json.JSONDecodeError:
        return {"status": "FAIL", "reason": "invalid_browserstack_json", "http_status": http_status}
    return {"status": "PASS", "http_status": http_status, "response": data}
