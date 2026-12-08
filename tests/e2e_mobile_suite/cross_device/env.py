"""Pure-stdlib environment discovery, credential-scrubbed command runner, and hardware safety guards.

Safety invariants enforced here:
- `CARGO_TARGET_DIR` defaults to `/Users/ivo/.cache/selfware-work/target-mobile`.
- `MODELS_DIR` defaults to `/Users/ivo/.cache/selfware-models`.
- Never reads or modifies `/Users/ivo/selfware`.
- `BROWSERSTACK_*` and `BS_*` env vars are stripped from all child subprocesses.
- Physical Solana Seeker (`SM02G4061995835`) is blocked by default; only allowlisted
  read-only/instrumented actions may run when explicit `--live-seeker` (`allow_seeker=True`)
  is enabled, never mutating wallets, Seed Vault secrets, personal apps, or lockscreens.
- Local `emulator-5554` launch checks enforce `-gpu swiftshader_indirect` and forbid `-gpu host`.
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
DEFAULT_MODELS_DIR = Path("/Users/ivo/.cache/selfware-models")
DEFAULT_DEVELOPER_DIR = Path("/Applications/Xcode.app/Contents/Developer")
DEFAULT_ANDROID_HOME = Path("/opt/homebrew/share/android-commandlinetools")
DEFAULT_JAVA_HOME = Path("/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home")

SEEKER_SERIAL = "SM02G4061995835"
PREFERRED_EMULATOR_SERIAL = "emulator-5554"
PREFERRED_IOS_SIM_NAME = "iPhone 17 Pro"
ANDROID_APP_PACKAGE = "design.selfware.substrate"
ANDROID_TEST_RUNNER = "design.selfware.substrate.test/androidx.test.runner.AndroidJUnitRunner"

# Strict allowlist of non-secret environment variables forwarded to child processes.
SAFE_ENV_KEYS: Tuple[str, ...] = (
    "PATH",
    "HOME",
    "USER",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "CARGO_TARGET_DIR",
    "CARGO_INCREMENTAL",
    "CARGO_PROFILE_DEV_DEBUG",
    "CARGO_PROFILE_TEST_DEBUG",
    "DEVELOPER_DIR",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "ANDROID_NDK_HOME",
    "ANDROID_SERIAL",
    "JAVA_HOME",
    "SELFWARE_BOOT_DIR",
    "SELFWARE_MODELS_DIR",
    "SELFWARE_MOBILE_LIB_DIR",
    "SELFWARE_ENGINE_DEVICE",
    "SIMCTL_CHILD_SELFWARE_SIM_SHEET",
    "RUST_BACKTRACE",
    "TERM",
)

# Secret env prefixes/names that MUST NEVER leak into non-BrowserStack child commands or logs.
FORBIDDEN_SECRET_ENV_PREFIXES: Tuple[str, ...] = ("BROWSERSTACK_", "BS_")
FORBIDDEN_SECRET_ENV_NAMES: Tuple[str, ...] = (
    "BROWSERSTACK_USERNAME",
    "BROWSERSTACK_ACCESS_KEY",
    "BS_USER",
    "BS_KEY",
    "BS_USERNAME",
    "BS_ACCESS_KEY",
    "HF_TOKEN",
    "HUGGINGFACE_TOKEN",
)

# Read-only / isolated Selfware APK ADB subcommands allowed ONLY when --live-seeker is set.
_SEEKER_FORBIDDEN_TOKENS: Tuple[str, ...] = (
    "seedvault",
    "com.solanamobile.wallet",
    "com.solanamobile.dappstore",
    "com.solanamobile.rewards",
    "locksettings",
    "keyevent",
    "pm clear",
    "pm uninstall",
    "rm -rf",
    "settings put",
    "svc ",
)


@dataclass
class AdbDeviceInfo:
    serial: str
    state: str
    model: Optional[str] = None
    product: Optional[str] = None
    device: Optional[str] = None
    is_emulator: bool = False
    is_seeker: bool = False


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
    models_dir: str
    developer_dir: Optional[str]
    android_home: Optional[str]
    java_home: Optional[str]
    dylib_path: Optional[str] = None
    dylib_stale: bool = False
    dylib_staleness_detail: str = ""
    cached_models: List[str] = field(default_factory=list)
    cargo_bin: Optional[str] = None
    adb_bin: Optional[str] = None
    xcodebuild_bin: Optional[str] = None
    swift_bin: Optional[str] = None
    gradle_bin: Optional[str] = None
    adb_devices: List[AdbDeviceInfo] = field(default_factory=list)
    ios_simulators_booted: List[IosSimulatorInfo] = field(default_factory=list)
    browserstack_creds_present: bool = False

    def to_safe_dict(self) -> Dict[str, Any]:
        return asdict(self)

    def get_emulator(self, preferred_serial: str = PREFERRED_EMULATOR_SERIAL) -> Optional[AdbDeviceInfo]:
        for dev in self.adb_devices:
            if dev.serial == preferred_serial and dev.state == "device" and dev.is_emulator and not dev.is_seeker:
                return dev
        for dev in self.adb_devices:
            if dev.is_emulator and dev.state == "device" and not dev.is_seeker:
                return dev
        return None

    def get_seeker(self) -> Optional[AdbDeviceInfo]:
        for dev in self.adb_devices:
            if dev.serial == SEEKER_SERIAL and dev.state == "device":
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


def resolve_models_dir() -> Path:
    for key in ("SELFWARE_MODELS_DIR", "SELFWARE_BOOT_DIR"):
        val = os.environ.get(key, "").strip()
        if val and Path(val).is_dir():
            return Path(val)
    return DEFAULT_MODELS_DIR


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
    env_val = os.environ.get("JAVA_HOME", "").strip()
    if env_val and Path(env_val).is_dir():
        return Path(env_val)
    if DEFAULT_JAVA_HOME.is_dir():
        return DEFAULT_JAVA_HOME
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
    watched_rel = [
        "crates/selfware-mobile/src/ffi.rs",
        "crates/selfware-mobile/include/selfware_mobile.h",
        "crates/selfware-mobile/src/peripherals.rs",
        "crates/selfware-mobile/src/voice_router.rs",
        "crates/selfware-mobile/src/vault.rs",
        "crates/selfware-mobile/src/workspace_scm.rs",
        "crates/selfware-mobile/src/privacy.rs",
        "crates/selfware-mobile/src/neural.rs",
        "crates/selfware-mobile/src/model_compatibility.rs",
        "crates/selfware-mobile/src/medical_templates.rs",
        "crates/selfware-mobile/src/health_diagnostics.rs",
    ]
    newer: List[str] = []
    for rel in watched_rel:
        src = ws / rel
        if src.is_file() and src.stat().st_mtime > dylib_mtime:
            newer.append(src.name)
    if newer:
        return True, f"{dylib_path.name} is older than {', '.join(newer)}; rebuild selfware-mobile"
    return False, "up_to_date"


def has_browserstack_creds(environ: Optional[Dict[str, str]] = None) -> bool:
    """Return True iff valid runtime BrowserStack credentials exist (never exposes values)."""
    src = environ if environ is not None else os.environ
    bs_pair_a = bool(src.get("BROWSERSTACK_USERNAME", "").strip()) and bool(
        src.get("BROWSERSTACK_ACCESS_KEY", "").strip()
    )
    bs_pair_b = bool(src.get("BS_USER", "").strip()) and bool(src.get("BS_KEY", "").strip())
    bs_pair_c = bool(src.get("BS_USERNAME", "").strip()) and bool(
        src.get("BS_ACCESS_KEY", "").strip()
    )
    return bs_pair_a or bs_pair_b or bs_pair_c


def get_browserstack_curl_auth_pair(environ: Optional[Dict[str, str]] = None) -> Optional[Tuple[str, str]]:
    """Return runtime (user, key) tuple strictly for in-memory `curl -K -` stdin piping."""
    src = environ if environ is not None else os.environ
    for u_key, k_key in (
        ("BROWSERSTACK_USERNAME", "BROWSERSTACK_ACCESS_KEY"),
        ("BS_USERNAME", "BS_ACCESS_KEY"),
        ("BS_USER", "BS_KEY"),
    ):
        u = src.get(u_key, "").strip()
        k = src.get(k_key, "").strip()
        if u and k:
            return (u, k)
    return None


def _is_forbidden_secret_env_key(key: str) -> bool:
    if key in FORBIDDEN_SECRET_ENV_NAMES:
        return True
    return any(key.startswith(pfx) for pfx in FORBIDDEN_SECRET_ENV_PREFIXES)


def build_scrubbed_env(
    overrides: Optional[Dict[str, str]] = None,
    *,
    workspace_root: Optional[Path] = None,
    base_environ: Optional[Dict[str, str]] = None,
) -> Dict[str, str]:
    src_env = base_environ if base_environ is not None else os.environ
    env = {
        k: v
        for k, v in src_env.items()
        if k in SAFE_ENV_KEYS and not _is_forbidden_secret_env_key(k)
    }
    env.setdefault("CARGO_TARGET_DIR", str(resolve_cargo_target_dir()))
    env.setdefault("CARGO_INCREMENTAL", "0")
    env.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    env.setdefault("CARGO_PROFILE_TEST_DEBUG", "0")
    dev_dir = resolve_developer_dir()
    if dev_dir:
        env.setdefault("DEVELOPER_DIR", str(dev_dir))
    android_home = resolve_android_home()
    if android_home:
        env.setdefault("ANDROID_HOME", str(android_home))
    java_home = resolve_java_home()
    if java_home:
        env["JAVA_HOME"] = str(java_home)
    models_dir = resolve_models_dir()
    if models_dir.is_dir():
        env.setdefault("SELFWARE_MODELS_DIR", str(models_dir))
    if workspace_root is not None:
        env.setdefault("PWD", str(workspace_root))
    if overrides:
        for k, v in overrides.items():
            if _is_forbidden_secret_env_key(k):
                raise ValueError(f"Refusing to place secret env key {k!r} into scrubbed child environment")
            if k in SAFE_ENV_KEYS or k.startswith("SW_") or k.startswith("SELFWARE_"):
                env[k] = v
    return env


_SHELL_CHAIN_META_RE = re.compile(r"(?:&&|\|\||[&;|`\n\r><]|\$\()")


def validate_emulator_launch_args(cmd: Sequence[str]) -> Tuple[bool, str]:
    """Ensure Android emulator commands NEVER use `-gpu host` and require `-gpu swiftshader_indirect`."""
    joined = " ".join(str(c) for c in cmd)
    if re.search(r"-gpu(?:=|\s+)host\b", joined):
        return False, "Forbidden emulator flag `-gpu host`; must use `-gpu swiftshader_indirect`"
    if any(Path(str(c)).name == "emulator" for c in cmd):
        if not re.search(r"-gpu(?:=|\s+)swiftshader_indirect\b", joined):
            return False, "Emulator launch missing required `-gpu swiftshader_indirect`"
    return True, "ok"


def validate_seeker_adb_command(cmd: Sequence[str]) -> Tuple[bool, str]:
    """Allow only read-only ADB probes or isolated design.selfware.substrate sandbox actions on Seeker."""
    cmd_strs = [str(c) for c in cmd]
    joined = " ".join(cmd_strs)
    if any(_SHELL_CHAIN_META_RE.search(tok) for tok in cmd_strs) or _SHELL_CHAIN_META_RE.search(joined):
        return False, f"Forbidden shell metacharacter in Seeker command: {joined}"
    lowered = joined.lower()
    for bad in _SEEKER_FORBIDDEN_TOKENS:
        if bad in lowered:
            return False, f"Forbidden Seeker mutation/protected-package token {bad!r} in command"
    if not cmd_strs or Path(cmd_strs[0]).name != "adb":
        return False, f"Non-allowlisted Seeker command (must invoke adb directly): {joined}"

    idx = 1
    while idx < len(cmd_strs):
        tok = cmd_strs[idx]
        if tok in ("-s", "-H", "-P", "-L", "-t") and idx + 1 < len(cmd_strs):
            idx += 2
        elif tok in ("-d", "-e", "-a"):
            idx += 1
        else:
            break
    if idx >= len(cmd_strs):
        return False, f"Missing adb subcommand on Seeker: {joined}"

    subcmd = cmd_strs[idx]
    subargs = cmd_strs[idx + 1 :]
    if subcmd == "shell":
        if not subargs:
            return False, "Empty adb shell invocation on Seeker"
        head = subargs[0]
        if head in ("getprop", "dumpsys", "uname"):
            return True, "ok"
        if head == "pm" and len(subargs) >= 2 and subargs[1] in ("list", "path"):
            if subargs[1] == "path":
                if len(subargs) != 3 or subargs[2] not in (
                    ANDROID_APP_PACKAGE,
                    f"{ANDROID_APP_PACKAGE}.test",
                ):
                    return False, f"Seeker `pm path` restricted to {ANDROID_APP_PACKAGE}: {' '.join(subargs)}"
            elif subargs[1] == "list":
                if len(subargs) < 3 or subargs[2] != "packages":
                    return False, f"Seeker `pm list` restricted to `packages`: {' '.join(subargs)}"
                for extra in subargs[3:]:
                    if extra.startswith("-"):
                        if extra not in ("-3", "-f", "-u", "-s", "-d", "-e"):
                            return False, f"Non-allowlisted `pm list packages` flag: {extra!r}"
                    elif extra != ANDROID_APP_PACKAGE and not extra.startswith(f"{ANDROID_APP_PACKAGE}."):
                        return False, f"Seeker `pm list packages` filter restricted to {ANDROID_APP_PACKAGE}: {extra!r}"
            return True, "ok"
        if head == "am" and subargs[1:2] == ["instrument"]:
            rest = subargs[2:]
            if not rest or rest[-1] != ANDROID_TEST_RUNNER:
                return False, f"Seeker `am instrument` must end with {ANDROID_TEST_RUNNER}: {' '.join(subargs)}"
            pos_args = rest[:-1]
            p_idx = 0
            while p_idx < len(pos_args):
                arg = pos_args[p_idx]
                if arg in ("-w", "-r", "--no-window-animation", "--abi"):
                    if arg == "--abi":
                        if p_idx + 1 >= len(pos_args):
                            return False, f"Missing value for `--abi` in `am instrument`: {' '.join(subargs)}"
                        p_idx += 2
                    else:
                        p_idx += 1
                elif arg in ("-e", "-p", "--user"):
                    if p_idx + 2 > len(pos_args) if arg != "-e" else p_idx + 3 > len(pos_args):
                        return False, f"Incomplete flag `{arg}` in `am instrument`: {' '.join(subargs)}"
                    p_idx += 3 if arg == "-e" else 2
                else:
                    return False, f"Unexpected positional/flag argument `{arg}` before runner in `am instrument`: {' '.join(subargs)}"
            return True, "ok"
        if head == "cmd" and len(subargs) >= 3 and subargs[1] == "package" and subargs[2] in (
            "list",
            "path",
            "dump",
            "resolve-activity",
        ):
            pkg_sub = subargs[2]
            pkg_tail = [a for a in subargs[3:] if not a.startswith("-")]
            if pkg_sub in ("path", "dump"):
                if not pkg_tail or not all(
                    p == ANDROID_APP_PACKAGE or p.startswith(f"{ANDROID_APP_PACKAGE}.")
                    for p in pkg_tail
                ):
                    return False, f"Seeker `cmd package {pkg_sub}` restricted to {ANDROID_APP_PACKAGE}*: {' '.join(subargs)}"
            elif pkg_sub == "list":
                if not pkg_tail or pkg_tail[0] != "packages" or any(
                    p != ANDROID_APP_PACKAGE and not p.startswith(f"{ANDROID_APP_PACKAGE}.")
                    for p in pkg_tail[1:]
                ):
                    return False, f"Seeker `cmd package list` restricted to `packages` ({ANDROID_APP_PACKAGE}*): {' '.join(subargs)}"
            elif pkg_sub == "resolve-activity":
                if any(
                    p != ANDROID_APP_PACKAGE
                    and not p.startswith(f"{ANDROID_APP_PACKAGE}.")
                    and not p.startswith(f"{ANDROID_APP_PACKAGE}/")
                    for p in pkg_tail
                ):
                    return False, f"Seeker `cmd package resolve-activity` restricted to {ANDROID_APP_PACKAGE}*: {' '.join(subargs)}"
            return True, "ok"
        return False, f"Non-allowlisted Seeker adb shell subcommand: {' '.join(subargs)}"
    if subcmd == "install":
        apk_args = [a for a in subargs if not a.startswith("-")]
        if not apk_args or not all(a.endswith(".apk") for a in apk_args):
            return False, f"Seeker `adb install` requires explicit .apk artifact(s): {joined}"
        return True, "ok"
    if subcmd in ("devices", "get-state"):
        return True, "ok"
    return False, f"Non-allowlisted Seeker adb command: {joined}"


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
        is_seeker = serial == SEEKER_SERIAL
        is_emu = not is_seeker and (
            serial.startswith("emulator-") or "sdk_gphone" in meta.get("model", "")
        )
        devices.append(
            AdbDeviceInfo(
                serial=serial,
                state=state,
                model=meta.get("model"),
                product=meta.get("product"),
                device=meta.get("device"),
                is_emulator=is_emu,
                is_seeker=is_seeker,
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
    models_dir = resolve_models_dir()
    dev_dir = resolve_developer_dir()
    android_home = resolve_android_home()
    java_home = resolve_java_home()

    cached_models: List[str] = []
    if models_dir.is_dir():
        cached_models = sorted(p.name for p in models_dir.glob("*.gguf"))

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

    gradlew = ws / "mobile" / "android" / "SelfwareSubstrate" / "gradlew"
    gradle_bin = str(gradlew) if gradlew.is_file() else shutil.which("gradle")

    return EnvironmentSnapshot(
        workspace_root=str(ws),
        reference_root=str(DEFAULT_REFERENCE_ROOT),
        cargo_target_dir=str(tdir),
        models_dir=str(models_dir),
        developer_dir=str(dev_dir) if dev_dir else None,
        android_home=str(android_home) if android_home else None,
        java_home=str(java_home) if java_home else None,
        dylib_path=str(dylib_path) if dylib_path else None,
        dylib_stale=stale,
        dylib_staleness_detail=stale_detail,
        cached_models=cached_models,
        cargo_bin=shutil.which("cargo"),
        adb_bin=adb_bin,
        xcodebuild_bin=xcodebuild_bin,
        swift_bin=shutil.which("swift"),
        gradle_bin=gradle_bin,
        adb_devices=probe_adb_devices(adb_bin),
        ios_simulators_booted=probe_ios_simulators(dev_dir),
        browserstack_creds_present=has_browserstack_creds(),
    )


def get_env_snapshot(refresh: bool = False) -> EnvironmentSnapshot:
    global _ENV_CACHE
    if _ENV_CACHE is None or refresh:
        _ENV_CACHE = discover_environment()
    return _ENV_CACHE


def run_cmd(
    cmd: Sequence[str],
    *,
    cwd: Optional[Path] = None,
    env_overrides: Optional[Dict[str, str]] = None,
    timeout: float = 180.0,
    cache_key: Optional[Tuple[str, ...]] = None,
    allow_seeker: bool = False,
) -> CmdResult:
    """Execute a subprocess with scrubbed credentials, Seeker safety, and emulator GPU checks."""
    cmd_list = [str(x) for x in cmd]
    ok_gpu, gpu_msg = validate_emulator_launch_args(cmd_list)
    if not ok_gpu:
        raise RuntimeError(gpu_msg)

    ambient_serial = os.environ.get("ANDROID_SERIAL", "")
    targets_seeker = (
        any(SEEKER_SERIAL in arg for arg in cmd_list)
        or SEEKER_SERIAL in ambient_serial
        or (
            env_overrides is not None
            and any(SEEKER_SERIAL in str(v) for v in env_overrides.values())
        )
    )
    if targets_seeker:
        if not allow_seeker:
            raise RuntimeError(
                f"Refusing to target physical Solana Seeker {SEEKER_SERIAL} without explicit --live-seeker"
            )
        ok_seeker, seeker_msg = validate_seeker_adb_command(cmd_list)
        if not ok_seeker:
            raise RuntimeError(seeker_msg)

    ref_resolved = DEFAULT_REFERENCE_ROOT.resolve()
    for arg in cmd_list:
        if str(DEFAULT_REFERENCE_ROOT) in arg or str(ref_resolved) in arg:
            raise RuntimeError(f"Refusing to access protected reference root {DEFAULT_REFERENCE_ROOT}")

    ws = resolve_workspace_root()
    work_cwd_path = Path(cwd) if cwd is not None else ws
    try:
        work_cwd_resolved = work_cwd_path.resolve()
    except OSError:
        work_cwd_resolved = work_cwd_path
    if (
        work_cwd_resolved == ref_resolved
        or ref_resolved in work_cwd_resolved.parents
        or str(DEFAULT_REFERENCE_ROOT) in str(work_cwd_path)
    ):
        raise RuntimeError(f"Refusing to run with cwd inside protected reference root {DEFAULT_REFERENCE_ROOT}")

    if cache_key is not None and cache_key in _CMD_CACHE:
        return _CMD_CACHE[cache_key]

    env = build_scrubbed_env(overrides=env_overrides, workspace_root=ws)
    work_cwd = str(work_cwd_path)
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
    res = run_cmd(
        cmd,
        cwd=Path(snap.workspace_root),
        env_overrides={
            "CARGO_TARGET_DIR": str(resolve_cargo_target_dir()),
            "CARGO_INCREMENTAL": "0",
            "CARGO_PROFILE_DEV_DEBUG": "0",
            "CARGO_PROFILE_TEST_DEBUG": "0",
        },
        timeout=180.0,
        cache_key=ck,
    )
    outcomes: Dict[str, str] = {}
    for line in res.stdout.splitlines():
        m = re.match(r"^test\s+(\S+)\s+\.\.\.\s+(\w+)", line.strip())
        if m:
            outcomes[m.group(1)] = m.group(2)
    return res, outcomes


def cached_cargo_integration_test(
    test_target: str,
    *,
    package: Optional[str] = "selfware-mobile",
    test_filter: Optional[str] = None,
    nocapture: bool = True,
    release: bool = False,
    timeout: float = 300.0,
) -> Tuple[CmdResult, Dict[str, str]]:
    snap = get_env_snapshot()
    if not snap.cargo_bin:
        raise FileNotFoundError("cargo not found on PATH")
    cmd = [snap.cargo_bin, "test"]
    if release:
        cmd.append("--release")
    if package:
        cmd.extend(["-p", package])
    cmd.extend(["--test", test_target])
    if test_filter:
        cmd.append(test_filter)
    if nocapture:
        cmd.extend(["--", "--nocapture"])
    ck = (
        "cargo_test_int",
        "release" if release else "debug",
        package or "workspace",
        test_target,
        test_filter or "all",
        "nocapture" if nocapture else "capture",
    )
    res = run_cmd(
        cmd,
        cwd=Path(snap.workspace_root),
        env_overrides={
            "CARGO_TARGET_DIR": str(resolve_cargo_target_dir()),
            "CARGO_INCREMENTAL": "0",
            "CARGO_PROFILE_DEV_DEBUG": "0",
            "CARGO_PROFILE_TEST_DEBUG": "0",
        },
        timeout=timeout,
        cache_key=ck,
    )
    outcomes: Dict[str, str] = {}
    for line in res.stdout.splitlines():
        m = re.match(r"^test\s+(\S+)\s+\.\.\.\s+(\w+)", line.strip())
        if m:
            outcomes[m.group(1)] = m.group(2)
    return res, outcomes
