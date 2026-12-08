"""Read-only environment & live device auto-discovery for the mobile E2E suite.

Discovers Cargo target dir, Xcode DEVELOPER_DIR, Android SDK ANDROID_HOME,
ADB devices (distinguishing physical Solana Seeker vs emulator-5554),
Darwin IOUSB Solana Seeker presence, booted iOS Simulator (iPhone 17 Pro),
local GGUF boot directory, and presence-only BrowserStack credential status
(never reading, storing, or printing secret values).
"""

from __future__ import annotations

import json
import os
import platform
import re
import shutil
import subprocess
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any, Dict, List, Optional

DEFAULT_WORKSPACE_ROOT = Path("/Users/ivo/.cache/selfware-work/release-v0915-mobile")
DEFAULT_REFERENCE_ROOT = Path("/Users/ivo/selfware")
DEFAULT_CARGO_TARGET_DIR = Path("/Users/ivo/.cache/selfware-work/target-mobile")
DEFAULT_DEVELOPER_DIR = Path("/Applications/Xcode.app/Contents/Developer")
DEFAULT_ANDROID_HOME = Path("/opt/homebrew/share/android-commandlinetools")
DEFAULT_JAVA_HOME = Path("/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home")
DEFAULT_GGUF_BOOT_DIR = Path.home() / "Library" / "Application Support" / "selfware" / "boot"


@dataclass
class AdbDeviceInfo:
    serial: str
    state: str
    model: Optional[str] = None
    product: Optional[str] = None
    device: Optional[str] = None
    is_emulator: bool = False
    ro_product_model: Optional[str] = None
    ro_product_manufacturer: Optional[str] = None
    ro_board_platform: Optional[str] = None
    ro_hardware: Optional[str] = None
    android_sdk: Optional[int] = None

    @property
    def is_physical_seeker_candidate(self) -> bool:
        if self.is_emulator or self.serial.startswith("emulator-"):
            return False
        if self.state != "device":
            return False
        return True


@dataclass
class UsbSeekerInfo:
    detected_on_usb: bool = False
    product_name: Optional[str] = None
    vendor_name: Optional[str] = None
    serial: Optional[str] = None


@dataclass
class IosSimulatorInfo:
    udid: str
    name: str
    state: str
    runtime: str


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
    cargo_bin: Optional[str] = None
    gradle_bin: Optional[str] = None
    adb_bin: Optional[str] = None
    xcodebuild_bin: Optional[str] = None
    swift_bin: Optional[str] = None
    adb_devices: List[AdbDeviceInfo] = field(default_factory=list)
    usb_seeker: UsbSeekerInfo = field(default_factory=UsbSeekerInfo)
    ios_simulators_booted: List[IosSimulatorInfo] = field(default_factory=list)
    browserstack_creds_present: bool = False

    def to_safe_dict(self) -> Dict[str, Any]:
        """Return a JSON-serializable summary free of any credentials."""
        return asdict(self)

    def get_emulator(self, preferred_serial: str = "emulator-5554") -> Optional[AdbDeviceInfo]:
        for dev in self.adb_devices:
            if dev.serial == preferred_serial and dev.state == "device":
                return dev
        for dev in self.adb_devices:
            if dev.is_emulator and dev.state == "device":
                return dev
        return None

    def get_physical_seeker(self) -> Optional[AdbDeviceInfo]:
        for dev in self.adb_devices:
            if dev.is_physical_seeker_candidate:
                return dev
        return None

    def get_booted_iphone_sim(self) -> Optional[IosSimulatorInfo]:
        for sim in self.ios_simulators_booted:
            if "iPhone" in sim.name and sim.state == "Booted":
                return sim
        return self.ios_simulators_booted[0] if self.ios_simulators_booted else None


def resolve_workspace_root() -> Path:
    here = Path(__file__).resolve().parents[2]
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
    # AGP 8.x / Kotlin 2.0 requires JDK 17 (or 21), whereas host PATH may point to JDK 26/27.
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
    # Prefer the most recently modified dylib so newly rebuilt debug/release matches workspace source.
    existing.sort(key=lambda p: p.stat().st_mtime, reverse=True)
    return existing[0]


def _run_ro_cmd(
    cmd: List[str],
    env_overrides: Optional[Dict[str, str]] = None,
    timeout: float = 8.0,
) -> Optional[str]:
    env = {
        k: v
        for k, v in os.environ.items()
        if k in ("PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR", "DEVELOPER_DIR", "ANDROID_HOME")
    }
    if env_overrides:
        env.update(env_overrides)
    try:
        proc = subprocess.run(
            cmd,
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


def _adb_getprop(adb_bin: str, serial: str, prop: str) -> Optional[str]:
    out = _run_ro_cmd([adb_bin, "-s", serial, "shell", "getprop", prop], timeout=5.0)
    if out is None:
        return None
    val = out.strip()
    return val if val else None


def probe_adb_devices(adb_bin: Optional[str] = None) -> List[AdbDeviceInfo]:
    adb = adb_bin or shutil.which("adb")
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
        is_emu = serial.startswith("emulator-") or "sdk_gphone" in meta.get("model", "")
        info = AdbDeviceInfo(
            serial=serial,
            state=state,
            model=meta.get("model"),
            product=meta.get("product"),
            device=meta.get("device"),
            is_emulator=is_emu,
        )
        if state == "device":
            info.ro_product_model = _adb_getprop(adb, serial, "ro.product.model")
            info.ro_product_manufacturer = _adb_getprop(adb, serial, "ro.product.manufacturer")
            info.ro_board_platform = _adb_getprop(adb, serial, "ro.board.platform")
            info.ro_hardware = _adb_getprop(adb, serial, "ro.hardware")
            sdk_raw = _adb_getprop(adb, serial, "ro.build.version.sdk")
            if sdk_raw and sdk_raw.isdigit():
                info.android_sdk = int(sdk_raw)
        devices.append(info)
    return devices


def probe_darwin_usb_seeker() -> UsbSeekerInfo:
    if platform.system() != "Darwin":
        return UsbSeekerInfo(detected_on_usb=False)
    ioreg = shutil.which("ioreg") or "/usr/sbin/ioreg"
    if not Path(ioreg).exists():
        return UsbSeekerInfo(detected_on_usb=False)
    out = _run_ro_cmd([ioreg, "-p", "IOUSB", "-l", "-w", "0"], timeout=6.0)
    if not out:
        return UsbSeekerInfo(detected_on_usb=False)
    # Search USB device blocks mentioning Solana Mobile or Seeker.
    blocks = re.split(r"\+-o\s+", out)
    for blk in blocks:
        if '"Seeker"' in blk or "Solana Mobile" in blk:
            prod_m = re.search(r'"USB Product Name"\s*=\s*"([^"]+)"', blk)
            vend_m = re.search(r'"USB Vendor Name"\s*=\s*"([^"]+)"', blk)
            ser_m = re.search(r'"USB Serial Number"\s*=\s*"([^"]+)"', blk)
            return UsbSeekerInfo(
                detected_on_usb=True,
                product_name=prod_m.group(1) if prod_m else "Seeker",
                vendor_name=vend_m.group(1) if vend_m else "Solana Mobile Inc.",
                serial=ser_m.group(1) if ser_m else None,
            )
    return UsbSeekerInfo(detected_on_usb=False)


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
                        runtime=runtime,
                    )
                )
    return sims


def check_browserstack_creds_present() -> bool:
    """Presence-only check for BS_USER / BS_KEY. Never reads or exposes values."""
    user_ok = bool(os.environ.get("BS_USER", "").strip())
    key_ok = bool(os.environ.get("BS_KEY", "").strip())
    return user_ok and key_ok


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
        dylib_path=str(resolve_dylib_path(tdir)) if resolve_dylib_path(tdir) else None,
        cargo_bin=shutil.which("cargo"),
        gradle_bin=shutil.which("gradle"),
        adb_bin=adb_bin,
        xcodebuild_bin=xcodebuild_bin,
        swift_bin=shutil.which("swift"),
        adb_devices=probe_adb_devices(adb_bin),
        usb_seeker=probe_darwin_usb_seeker(),
        ios_simulators_booted=probe_ios_simulators(dev_dir),
        browserstack_creds_present=check_browserstack_creds_present(),
    )
