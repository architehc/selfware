"""Standalone pure-stdlib environment discovery & credential-scrubbed runner.

Strictly isolates `CARGO_TARGET_DIR`, `DEVELOPER_DIR`, `ANDROID_HOME`, `JAVA_HOME`,
`iPhone 17 Pro`, and `emulator-5554` while filtering out physical device
`SM02G4061995835` and never forwarding secret environment variables.
"""

from __future__ import annotations

import json
import os
import platform
import re
import shutil
import subprocess
import time
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

DEFAULT_WORKSPACE_ROOT = Path("/Users/ivo/.cache/selfware-work/release-v0915-mobile")
DEFAULT_REFERENCE_ROOT = Path("/Users/ivo/selfware")
DEFAULT_CARGO_TARGET_DIR = Path("/Users/ivo/.cache/selfware-work/target-mobile")
DEFAULT_DEVELOPER_DIR = Path("/Applications/Xcode.app/Contents/Developer")
DEFAULT_ANDROID_HOME = Path("/opt/homebrew/share/android-commandlinetools")
DEFAULT_JAVA_HOME = Path("/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home")
DEFAULT_GGUF_BOOT_DIR = Path.home() / "Library" / "Application Support" / "selfware" / "boot"

FORBIDDEN_DEVICE_SERIAL = "SM02G4061995835"
PREFERRED_EMULATOR_SERIAL = "emulator-5554"
PREFERRED_IOS_SIM_NAME = "iPhone 17 Pro"

# Strict allowlist of environment variables forwarded to child processes.
SAFE_ENV_KEYS: Tuple[str, ...] = (
    "PATH",
    "HOME",
    "USER",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "CARGO_TARGET_DIR",
    "DEVELOPER_DIR",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "ANDROID_NDK_HOME",
    "ANDROID_SERIAL",
    "JAVA_HOME",
    "SELFWARE_BOOT_DIR",
    "SELFWARE_MOBILE_LIB_DIR",
    "SELFWARE_ENGINE_DEVICE",
    "SIMCTL_CHILD_SELFWARE_SIM_SHEET",
    "RUST_BACKTRACE",
    "TERM",
)


@dataclass
class AdbDeviceInfo:
    serial: str
    state: str
    model: Optional[str] = None
    product: Optional[str] = None
    device: Optional[str] = None
    is_emulator: bool = False
    is_forbidden_physical: bool = False


@dataclass
class IosSimulatorInfo:
    udid: str
    name: str
    state: str
    runtime: str


@dataclass
class CmdResult:
    cmd: List[str]
    returncode: int
    stdout: str
    stderr: str
    duration_ms: float


@dataclass
class EnvironmentSnapshot:
    workspace_root: str
    reference_root: str
    cargo_target_dir: str
    developer_dir: Optional[str]
    android_home: Optional[str]
    java_home: Optional[str]
    gguf_boot_dir: Optional[str]
    gguf_files: List[str] = field(default_factory=list)
    dylib_path: Optional[str] = None
    dylib_stale: bool = False
    dylib_staleness_detail: str = ""
    cargo_bin: Optional[str] = None
    adb_bin: Optional[str] = None
    xcodebuild_bin: Optional[str] = None
    swift_bin: Optional[str] = None
    adb_devices: List[AdbDeviceInfo] = field(default_factory=list)
    ios_simulators_booted: List[IosSimulatorInfo] = field(default_factory=list)

    def to_safe_dict(self) -> Dict[str, Any]:
        return asdict(self)

    def get_emulator(self, preferred_serial: str = PREFERRED_EMULATOR_SERIAL) -> Optional[AdbDeviceInfo]:
        for dev in self.adb_devices:
            if (
                dev.serial == preferred_serial
                and dev.state == "device"
                and not dev.is_forbidden_physical
                and dev.is_emulator
            ):
                return dev
        for dev in self.adb_devices:
            if dev.is_emulator and dev.state == "device" and not dev.is_forbidden_physical:
                return dev
        return None

    def get_booted_iphone_sim(self) -> Optional[IosSimulatorInfo]:
        for sim in self.ios_simulators_booted:
            if PREFERRED_IOS_SIM_NAME in sim.name and sim.state == "Booted":
                return sim
        for sim in self.ios_simulators_booted:
            if "iPhone" in sim.name and sim.state == "Booted":
                return sim
        return self.ios_simulators_booted[0] if self.ios_simulators_booted else None


_ENV_CACHE: Optional[EnvironmentSnapshot] = None
_CMD_CACHE: Dict[Tuple[str, ...], CmdResult] = {}


def resolve_workspace_root() -> Path:
    here = Path(__file__).resolve().parents[3]
    if (here / "Cargo.toml").is_file():
        return here
    return DEFAULT_WORKSPACE_ROOT


def resolve_cargo_target_dir() -> Path:
    env_val = os.environ.get("CARGO_TARGET_DIR", "").strip()
    if env_val:
        return Path(env_val)
    if DEFAULT_CARGO_TARGET_DIR.exists():
        return DEFAULT_CARGO_TARGET_DIR
    return resolve_workspace_root() / "target"


def resolve_developer_dir() -> Optional[Path]:
    env_val = os.environ.get("DEVELOPER_DIR", "").strip()
    if env_val and Path(env_val).is_dir():
        return Path(env_val)
    if DEFAULT_DEVELOPER_DIR.is_dir():
        return DEFAULT_DEVELOPER_DIR
    return None


def resolve_android_home() -> Optional[Path]:
    for key in ("ANDROID_HOME", "ANDROID_SDK_ROOT"):
        val = os.environ.get(key, "").strip()
        if val and Path(val).is_dir():
            return Path(val)
    if DEFAULT_ANDROID_HOME.is_dir():
        return DEFAULT_ANDROID_HOME
    return None


def resolve_java_home() -> Optional[Path]:
    if DEFAULT_JAVA_HOME.is_dir():
        return DEFAULT_JAVA_HOME
    env_val = os.environ.get("JAVA_HOME", "").strip()
    if env_val and Path(env_val).is_dir():
        return Path(env_val)
    return None


def resolve_gguf_boot_dir() -> Optional[Path]:
    env_val = os.environ.get("SELFWARE_BOOT_DIR", "").strip()
    if env_val and Path(env_val).is_dir():
        return Path(env_val)
    if DEFAULT_GGUF_BOOT_DIR.is_dir():
        return DEFAULT_GGUF_BOOT_DIR
    return None


def resolve_dylib_path(target_dir: Optional[Path] = None) -> Optional[Path]:
    tdir = target_dir or resolve_cargo_target_dir()
    ext = "dylib" if platform.system() == "Darwin" else "so"
    candidates = [
        tdir / "release" / f"libselfware_mobile.{ext}",
        tdir / "debug" / f"libselfware_mobile.{ext}",
    ]
    existing = [p for p in candidates if p.is_file()]
    if not existing:
        return None
    existing.sort(key=lambda p: p.stat().st_mtime, reverse=True)
    return existing[0]


def check_dylib_staleness(
    dylib_path: Optional[Path],
    workspace_root: Optional[Path] = None,
) -> Tuple[bool, str]:
    if dylib_path is None or not dylib_path.is_file():
        return False, "dylib_missing"
    ws = workspace_root or resolve_workspace_root()
    dylib_mtime = dylib_path.stat().st_mtime
    watched = [
        ws / "crates" / "selfware-mobile" / "src" / "ffi.rs",
        ws / "crates" / "selfware-mobile" / "include" / "selfware_mobile.h",
        ws / "crates" / "selfware-mobile" / "src" / "health_diagnostics.rs",
    ]
    newer: List[str] = []
    for src in watched:
        if src.is_file() and src.stat().st_mtime > dylib_mtime:
            newer.append(src.name)
    if newer:
        return True, f"{dylib_path.name} is older than {', '.join(newer)}; rebuild selfware-mobile"
    return False, "up_to_date"


def build_scrubbed_env(
    overrides: Optional[Dict[str, str]] = None,
    *,
    workspace_root: Optional[Path] = None,
) -> Dict[str, str]:
    env = {k: v for k, v in os.environ.items() if k in SAFE_ENV_KEYS}
    env.setdefault("CARGO_TARGET_DIR", str(resolve_cargo_target_dir()))
    dev_dir = resolve_developer_dir()
    if dev_dir:
        env.setdefault("DEVELOPER_DIR", str(dev_dir))
    android_home = resolve_android_home()
    if android_home:
        env.setdefault("ANDROID_HOME", str(android_home))
    java_home = resolve_java_home()
    if java_home:
        env["JAVA_HOME"] = str(java_home)
    gguf_dir = resolve_gguf_boot_dir()
    if gguf_dir:
        env.setdefault("SELFWARE_BOOT_DIR", str(gguf_dir))
    if workspace_root is not None:
        env.setdefault("PWD", str(workspace_root))
    if overrides:
        for k, v in overrides.items():
            if k in SAFE_ENV_KEYS or k.startswith("SW_") or k.startswith("SELFWARE_"):
                env[k] = v
    return env


def _run_ro_cmd(
    cmd: Sequence[str],
    env_overrides: Optional[Dict[str, str]] = None,
    timeout: float = 8.0,
) -> Optional[str]:
    env = build_scrubbed_env(overrides=env_overrides)
    try:
        proc = subprocess.run(
            list(cmd),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=timeout,
            env=env,
            check=False,
        )
        if proc.returncode == 0:
            return proc.stdout
        return proc.stdout + "\n" + proc.stderr
    except (OSError, subprocess.TimeoutExpired):
        return None


def probe_adb_devices(adb_bin: Optional[str] = None) -> List[AdbDeviceInfo]:
    adb = adb_bin or shutil.which("adb")
    if not adb:
        ah = resolve_android_home()
        if ah and (ah / "platform-tools" / "adb").is_file():
            adb = str(ah / "platform-tools" / "adb")
    if not adb:
        return []
    out = _run_ro_cmd([adb, "devices", "-l"], timeout=6.0)
    if not out:
        return []
    devices: List[AdbDeviceInfo] = []
    for raw_line in out.splitlines():
        line = raw_line.strip()
        if not line or line.startswith("List of devices") or line.startswith("*"):
            continue
        parts = line.split()
        if len(parts) < 2:
            continue
        serial, state = parts[0], parts[1]
        meta: Dict[str, str] = {}
        for token in parts[2:]:
            if ":" in token:
                k, v = token.split(":", 1)
                meta[k] = v
        is_forbidden = serial == FORBIDDEN_DEVICE_SERIAL
        is_emu = (
            not is_forbidden
            and (serial.startswith("emulator-") or "sdk_gphone" in meta.get("model", ""))
        )
        devices.append(
            AdbDeviceInfo(
                serial=serial,
                state=state,
                model=meta.get("model"),
                product=meta.get("product"),
                device=meta.get("device"),
                is_emulator=is_emu,
                is_forbidden_physical=is_forbidden,
            )
        )
    return devices


def probe_ios_simulators(developer_dir: Optional[Path] = None) -> List[IosSimulatorInfo]:
    if platform.system() != "Darwin":
        return []
    dev_dir = developer_dir or resolve_developer_dir()
    overrides = {"DEVELOPER_DIR": str(dev_dir)} if dev_dir else None
    out = _run_ro_cmd(
        ["/usr/bin/xcrun", "simctl", "list", "devices", "booted", "-j"],
        env_overrides=overrides,
        timeout=8.0,
    )
    if not out:
        return []
    try:
        parsed = json.loads(out)
    except json.JSONDecodeError:
        return []
    sims: List[IosSimulatorInfo] = []
    for runtime, entries in parsed.get("devices", {}).items():
        if not isinstance(entries, list):
            continue
        for entry in entries:
            if entry.get("state") == "Booted":
                sims.append(
                    IosSimulatorInfo(
                        udid=str(entry.get("udid", "")),
                        name=str(entry.get("name", "")),
                        state="Booted",
                        runtime=str(runtime),
                    )
                )
    return sims


def discover_environment() -> EnvironmentSnapshot:
    ws = resolve_workspace_root()
    tdir = resolve_cargo_target_dir()
    dev_dir = resolve_developer_dir()
    android_home = resolve_android_home()
    java_home = resolve_java_home()
    gguf_dir = resolve_gguf_boot_dir()
    gguf_files: List[str] = []
    if gguf_dir and gguf_dir.is_dir():
        gguf_files = sorted(p.name for p in gguf_dir.glob("*.gguf"))

    dylib_path = resolve_dylib_path(tdir)
    stale, stale_detail = check_dylib_staleness(dylib_path, ws)

    adb_bin = shutil.which("adb")
    if not adb_bin and android_home:
        cand = android_home / "platform-tools" / "adb"
        if cand.is_file():
            adb_bin = str(cand)

    xcodebuild_bin: Optional[str] = None
    if dev_dir and (dev_dir / "usr" / "bin" / "xcodebuild").is_file():
        xcodebuild_bin = str(dev_dir / "usr" / "bin" / "xcodebuild")
    else:
        xcodebuild_bin = shutil.which("xcodebuild")

    return EnvironmentSnapshot(
        workspace_root=str(ws),
        reference_root=str(DEFAULT_REFERENCE_ROOT),
        cargo_target_dir=str(tdir),
        developer_dir=str(dev_dir) if dev_dir else None,
        android_home=str(android_home) if android_home else None,
        java_home=str(java_home) if java_home else None,
        gguf_boot_dir=str(gguf_dir) if gguf_dir else None,
        gguf_files=gguf_files,
        dylib_path=str(dylib_path) if dylib_path else None,
        dylib_stale=stale,
        dylib_staleness_detail=stale_detail,
        cargo_bin=shutil.which("cargo"),
        adb_bin=adb_bin,
        xcodebuild_bin=xcodebuild_bin,
        swift_bin=shutil.which("swift"),
        adb_devices=probe_adb_devices(adb_bin),
        ios_simulators_booted=probe_ios_simulators(dev_dir),
    )


def get_env_snapshot(refresh: bool = False) -> EnvironmentSnapshot:
    global _ENV_CACHE
    if _ENV_CACHE is None or refresh:
        _ENV_CACHE = discover_environment()
    return _ENV_CACHE


def run_scrubbed_cmd(
    cmd: Sequence[str],
    *,
    cwd: Optional[Path] = None,
    env_overrides: Optional[Dict[str, str]] = None,
    timeout: float = 180.0,
    cache_key: Optional[Tuple[str, ...]] = None,
) -> CmdResult:
    # Safety guardrail: never invoke adb against the physical Seeker device.
    cmd_list = list(cmd)
    for arg in cmd_list:
        if (
            arg == FORBIDDEN_DEVICE_SERIAL
            or arg == f"-s{FORBIDDEN_DEVICE_SERIAL}"
            or arg == f"--serial={FORBIDDEN_DEVICE_SERIAL}"
            or FORBIDDEN_DEVICE_SERIAL in arg
        ):
            raise RuntimeError(f"Refusing to run command targeting forbidden physical device {FORBIDDEN_DEVICE_SERIAL}")
    if env_overrides:
        for k, v in env_overrides.items():
            if FORBIDDEN_DEVICE_SERIAL in str(v) or (k == "ANDROID_SERIAL" and str(v).strip() == FORBIDDEN_DEVICE_SERIAL):
                raise RuntimeError(f"Refusing to set env targeting forbidden physical device {FORBIDDEN_DEVICE_SERIAL}")

    if cache_key is not None and cache_key in _CMD_CACHE:
        return _CMD_CACHE[cache_key]

    snap = get_env_snapshot()
    env = build_scrubbed_env(overrides=env_overrides, workspace_root=Path(snap.workspace_root))
    work_cwd = str(cwd or Path(snap.workspace_root))
    t0 = time.perf_counter()
    proc = subprocess.run(
        cmd_list,
        cwd=work_cwd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=timeout,
        check=False,
    )
    dt_ms = (time.perf_counter() - t0) * 1000.0
    res = CmdResult(
        cmd=cmd_list,
        returncode=proc.returncode,
        stdout=proc.stdout,
        stderr=proc.stderr,
        duration_ms=dt_ms,
    )
    if cache_key is not None:
        _CMD_CACHE[cache_key] = res
    return res


def cached_cargo_test_lib(
    package: Optional[str] = "selfware-mobile",
    test_filter: Optional[str] = None,
    *,
    exact: bool = False,
) -> Tuple[CmdResult, Dict[str, str]]:
    snap = get_env_snapshot()
    if not snap.cargo_bin:
        raise FileNotFoundError("cargo not found on PATH")
    cmd = [snap.cargo_bin, "test"]
    if package:
        cmd.extend(["-p", package])
    cmd.append("--lib")
    if test_filter:
        cmd.append(test_filter)
    if exact:
        cmd.extend(["--", "--exact"])
    ck = ("cargo_test_lib", package or "workspace", test_filter or "all", "exact" if exact else "filter")
    res = run_scrubbed_cmd(cmd, cwd=Path(snap.workspace_root), timeout=120.0, cache_key=ck)
    outcomes: Dict[str, str] = {}
    for line in res.stdout.splitlines():
        m = re.match(r"^test\s+(\S+)\s+\.\.\.\s+(\w+)", line.strip())
        if m:
            outcomes[m.group(1)] = m.group(2)
    return res, outcomes
