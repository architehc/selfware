"""Shared execution harness, credential-scrubbed subprocess runner, C99 FFI client,
and cached build/test helpers for the opaque-box mobile E2E suite.
"""

from __future__ import annotations

import ast
import ctypes
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ET
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

from .env_discovery import (
    EnvironmentSnapshot,
    discover_environment,
    resolve_cargo_target_dir,
    resolve_dylib_path,
    resolve_workspace_root,
)

# Strict allowlist of environment keys passed to child processes.
# BS_USER, BS_KEY, and arbitrary tokens are NEVER forwarded by default.
SAFE_ENV_KEYS = (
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
    "JAVA_HOME",
    "SELFWARE_BOOT_DIR",
    "SELFWARE_MOBILE_LIB_DIR",
    "SELFWARE_ENGINE_DEVICE",
    "RUST_BACKTRACE",
    "TERM",
)

_SAFE_ENV_EXPR = (
    r"""(?:"""
    r"""(?:(?:os\.)?(?:environ\.get|getenv)|env\.get)\(\s*["'][A-Za-z0-9_]+["']\s*(?:,\s*(?:default\s*=\s*)?(?:""|''|None)\s*)?\)"""
    r"""|(?:(?:os\.)?environ|env)\[\s*["'][A-Za-z0-9_]+["']\s*\]"""
    r""")"""
    r"""(?:[ \t]*\.[ \t]*strip\([ \t]*\))?"""
)
_SAFE_OR_CHAIN = rf"""{_SAFE_ENV_EXPR}(?:(?:\s|\\\r?\n)+or(?:\s|\\\r?\n)+(?:{_SAFE_ENV_EXPR}|""|''))*"""
_SAFE_END_QUOTE = r"""(?:["'][ \t]*(?=[,;}\])\s#]|\Z))?"""
_SAFE_ENV_UNPAREN = (
    rf"""(?:{_SAFE_ENV_EXPR}(?:(?:[ \t]|\\\r?\n)+or(?:[ \t]|\\\r?\n)+(?:{_SAFE_ENV_EXPR}|""|''))*(?:[ \t]*\))*(?:[ \t]*\.[ \t]*strip\([ \t]*\))?[ \t]*{_SAFE_END_QUOTE}(?:[,;}}\]#]|\r?\n|\Z))"""
)
_SAFE_ENV_PAREN = (
    rf"""(?:{_SAFE_OR_CHAIN}(?:\s*\))+(?:[ \t]*\.[ \t]*strip\([ \t]*\))?[ \t]*{_SAFE_END_QUOTE}(?:[,;}}\]#]|\r?\n|\Z))"""
)
_TYPE_ATOM = r"[A-Za-z_][A-Za-z0-9_.]*(?:\[[^\]\r\n=]+\])?"
_TYPE_ANNOT = rf"{_TYPE_ATOM}(?:[ \t]*\|[ \t]*{_TYPE_ATOM})*"
_ASSIGN_OP = (
    rf"(?:"
    rf"[ \t]*:[ \t]*{_TYPE_ANNOT}[ \t]*=(?!=)"
    rf"|[ \t]*(?::=|=(?!=)|:(?![ \t]*(?:str|int|bool|bytes|float|object|Any|None|Optional|Union|Sequence|Mapping|List|Dict|Tuple|Final|Literal|Annotated)\b(?:[ \t]*\[[^\]\r\n]*\])?(?:[ \t]*\|[ \t]*{_TYPE_ATOM})*[ \t]*(?:[,)\r\n]|\Z)))"
    rf")"
)
_CONT_UNPAREN = r"(?:[ \t]|\\\r?\n)*"
_CONT_PAREN = r"(?:[ \t]|\\\r?\n)*(?:\(\s*)+"
_CONT_ANY = r"(?:[ \t]|\\\r?\n)*(?:\((?:\s|\\\r?\n)*)*"
_Q_EMPTY = r"""[furb]{0,2}(?:""|'')"""
_Q_NONEMPTY = r"""[furb]{0,2}(?:"[^"\r\n]+"|'[^'\r\n]+')"""
_Q_ANY = r"""[furb]{0,2}(?:"[^"\r\n]*"|'[^'\r\n]*')"""
_RHS_QUOTED_OR_CONCAT = (
    r"""[furb]{0,2}(?:["']{3})(?!\s*(?:["']{3}))[^"']{4,}"""
    r"""|[furb]{0,2}["'](?!\s*["'])[^"'\r\n]{4,}"""
    rf"""|{_Q_NONEMPTY}(?:\s*(?:\+\s*)?{_Q_EMPTY})*\s*(?:\+\s*)?{_Q_NONEMPTY}(?:\s*(?:\+\s*)?{_Q_ANY})*"""
    rf"""|(?:{_Q_EMPTY}(?:\s*\+\s*|\s+))+{_Q_NONEMPTY}(?:\s*(?:\+\s*)?{_Q_ANY})*"""
    r"""|[furb]{0,2}["'][^"'\r\n]{1,}["'][ \t]*\*[ \t]*[0-9]+"""
    r"""|["'][^"'\r\n]{0,3}["']\.join\("""
)
_RHS_CALL_OR_BARE = (
    r"""(?:[A-Za-z_][A-Za-z0-9_.]*\((?:\s*[furb]{0,2}["'](?!\s*["'])[^"'\r\n]{1,}["']|\s*[0-9A-Za-z+/=._\-]{4,}\s*\))|[A-Za-z0-9_.\-/+=]{4,})"""
)
_RHS_UNPAREN = rf"(?:{_RHS_QUOTED_OR_CONCAT}|(?!(?:{_SAFE_ENV_UNPAREN})){_RHS_CALL_OR_BARE})"
_RHS_PAREN = rf"(?:{_RHS_QUOTED_OR_CONCAT}|(?!(?:{_SAFE_ENV_PAREN})){_RHS_CALL_OR_BARE})"
_JSON_SECRET_KEYS = (
    r"(?:BS_KEY|BS_USER|BS_ACCESS_KEY|BS_USERNAME|"
    r"BROWSERSTACK_ACCESS_KEY|BROWSERSTACK_USERNAME|HF_TOKEN|HUGGINGFACE_TOKEN)"
)
_QJOIN = rf"""(?:["'](?:\s*(?:\+\s*)?{_Q_EMPTY})*\s*(?:\+\s*)?[furb]{{0,2}}["'])?"""
_BASIC_SPLIT = rf"B{_QJOIN}a{_QJOIN}s{_QJOIN}i{_QJOIN}c"
_BEARER_SPLIT = rf"B{_QJOIN}e{_QJOIN}a{_QJOIN}r{_QJOIN}e{_QJOIN}r"
_AUTH_SCHEME_SEP = rf"""(?:[ \t]|["'](?:\s*(?:\+\s*)?{_Q_EMPTY})*\s*(?:\+\s*)?[furb]{{0,2}}["'])+"""
_AUTH_TOKEN = rf"""(?:[A-Za-z0-9+/=._\-]{{8,}}|(?:[A-Za-z0-9+/=._\-]{{2,}}["'](?:\s*(?:\+\s*)?{_Q_EMPTY})*\s*(?:\+\s*)?[furb]{{0,2}}["'])+[A-Za-z0-9+/=._\-]{{2,}})"""

SECRET_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    (
        "bs_key_assignment",
        re.compile(
            rf"""\b(?:BS_KEY|BS_ACCESS_KEY|BROWSERSTACK_ACCESS_KEY)["']?\]?{_ASSIGN_OP}"""
            rf"""(?:{_CONT_PAREN}{_RHS_PAREN}|{_CONT_UNPAREN}{_RHS_UNPAREN})""",
            re.I | re.M,
        ),
    ),
    (
        "bs_user_assignment",
        re.compile(
            rf"""\b(?:BS_USER|BS_USERNAME|BROWSERSTACK_USERNAME)["']?\]?{_ASSIGN_OP}"""
            rf"""(?:{_CONT_PAREN}{_RHS_PAREN}|{_CONT_UNPAREN}{_RHS_UNPAREN})""",
            re.I | re.M,
        ),
    ),
    (
        "json_bs_credential",
        re.compile(
            rf"""["']{_JSON_SECRET_KEYS}["']\s*:\s*(?:{_RHS_QUOTED_OR_CONCAT})""",
            re.I,
        ),
    ),
    ("aws_secret_access_key", re.compile(r"\bAWS_SECRET_ACCESS_KEY\s*[:=]\s*['\"]?[A-Za-z0-9/+=\-_]{16,}")),
    (
        "basic_auth_header",
        re.compile(
            rf"""(?:\bAuthori[z]ation["']?\]?{_ASSIGN_OP}{_CONT_ANY}(?:(?:{_Q_EMPTY}(?:\s*\+\s*|\s+))*[furb]{{0,2}}["']{_BASIC_SPLIT}{_AUTH_SCHEME_SEP}{_AUTH_TOKEN}|Basic[ \t]+[A-Za-z0-9+/=._\-]{{8,}})|["']Authori[z]ation["']\s*:\s*(?:{_Q_EMPTY}(?:\s*\+\s*|\s+))*[furb]{{0,2}}["']{_BASIC_SPLIT}{_AUTH_SCHEME_SEP}{_AUTH_TOKEN})""",
            re.I | re.M,
        ),
    ),
    ("embedded_bs_url_creds", re.compile(r"https?://[^:\s/@]+:[^:\s/@]+@[^/\s]*browserstack\.com", re.I)),
    (
        "bearer_token",
        re.compile(
            rf"""(?:\bAuthori[z]ation["']?\]?{_ASSIGN_OP}{_CONT_ANY}(?:(?:{_Q_EMPTY}(?:\s*\+\s*|\s+))*[furb]{{0,2}}["']{_BEARER_SPLIT}{_AUTH_SCHEME_SEP}{_AUTH_TOKEN}|Bearer[ \t]+[A-Za-z0-9+/=._\-]{{8,}})|["']Authori[z]ation["']\s*:\s*(?:{_Q_EMPTY}(?:\s*\+\s*|\s+))*[furb]{{0,2}}["']{_BEARER_SPLIT}{_AUTH_SCHEME_SEP}{_AUTH_TOKEN})""",
            re.I | re.M,
        ),
    ),
    (
        "hf_token_assignment",
        re.compile(
            rf"""\b(?:HF_TOKEN|HUGGINGFACE_TOKEN)["']?\]?{_ASSIGN_OP}"""
            rf"""(?:{_CONT_PAREN}{_RHS_PAREN}|{_CONT_UNPAREN}{_RHS_UNPAREN})""",
            re.I | re.M,
        ),
    ),
    ("hf_token_literal", re.compile(r"\bhf_[A-Za-z0-9]{16,}", re.I)),
)

PROTECTED_REPO_PATHS: Tuple[str, ...] = (
    "src/engine/gpu_vulkan.rs",
    "src/engine/k_quants.rs",
    "src/engine/compute_backend.rs",
    "website/",
    "docs/SELFWARE_DESIGN_WEBSITE_GUIDELINES.md",
    "crates/selfware-mobile/src/layout.rs",
    "crates/selfware-mobile/src/micro_app.rs",
    "crates/selfware-mobile/src/runtime.rs",
    "crates/selfware-mobile/src/grammar.rs",
    "crates/selfware-mobile/src/persona.rs",
)

PROTECTED_PATH_RX = re.compile(
    r"(/Users/ivo/selfware/?|src/engine/(gpu_vulkan|k_quants|compute_backend)\.rs|"
    r"website/|docs/SELFWARE_DESIGN_WEBSITE_GUIDELINES\.md|"
    r"crates/selfware-mobile/src/(layout|micro_app|runtime|grammar|persona)\.rs)"
)


def find_protected_path_matches(paths: Sequence[str]) -> List[str]:
    """Return every path in `paths` matching PROTECTED_PATH_RX."""
    return [p for p in paths if PROTECTED_PATH_RX.search(p)]


class PrereqMissingError(RuntimeError):
    """Raised when a test cannot execute due to a missing external or pending-milestone prereq."""

    VALID_CATEGORIES = ("external_hardware_or_env", "impl_milestone_pending")

    def __init__(self, code: str, category: str, detail: str) -> None:
        if category not in self.VALID_CATEGORIES:
            raise ValueError(f"Invalid prereq category {category!r}")
        self.code = code
        self.category = category
        self.detail = detail
        super().__init__(f"[PREREQ_MISSING:{category}:{code}] {detail}")


@dataclass
class CmdResult:
    cmd: List[str]
    returncode: int
    stdout: str
    stderr: str
    duration_ms: float


# Per-process caches so repeated tests in a single suite run share expensive build/test runs.
_ENV_CACHE: Optional[EnvironmentSnapshot] = None
_CMD_CACHE: Dict[Tuple[str, ...], CmdResult] = {}
_PIL_PATH_CACHE: Dict[str, str] = {}


def prefer_python3_with_pil_in_path(path_value: str) -> str:
    """Ensure `python3` on PATH resolves to an interpreter with `PIL` installed (never Xcode CLT stub).

    Preserves all existing PATH directories (such as `/opt/homebrew/bin` for
    `gradle`/`adb` and `~/.cargo/bin` for `cargo`) while placing a PIL-capable
    `python3` directory ahead of any shadowed interpreter lacking `PIL`.
    """
    cached = _PIL_PATH_CACHE.get(path_value)
    if cached is not None:
        return cached

    def _is_clt_path(p: str) -> bool:
        norm = os.path.normpath(p)
        return norm == "/Library/Developer/CommandLineTools" or norm.startswith(
            "/Library/Developer/CommandLineTools/"
        )

    def _has_pil(py_bin: str) -> bool:
        try:
            proc = subprocess.run(
                [py_bin, "-c", "import PIL"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=5.0,
                check=False,
            )
            return proc.returncode == 0
        except OSError:
            return False

    current_py3 = shutil.which("python3", path=path_value)
    if current_py3 and not _is_clt_path(current_py3) and _has_pil(current_py3):
        _PIL_PATH_CACHE[path_value] = path_value
        return path_value

    entries: List[str] = []
    seen_entries: set[str] = set()
    for p in path_value.split(os.pathsep):
        if not p:
            continue
        norm = os.path.normpath(p)
        if _is_clt_path(norm) or norm in seen_entries:
            continue
        seen_entries.add(norm)
        entries.append(norm)

    candidates: List[str] = []
    seen_candidates: set[str] = set()
    for d in [*entries, "/usr/bin"]:
        norm = os.path.normpath(d)
        if _is_clt_path(norm) or norm in seen_candidates:
            continue
        if (Path(norm) / "python3").is_file():
            seen_candidates.add(norm)
            candidates.append(norm)
    if sys.executable:
        exe_dir = os.path.normpath(str(Path(sys.executable).parent))
        if (
            not _is_clt_path(exe_dir)
            and exe_dir not in seen_candidates
            and (Path(exe_dir) / "python3").is_file()
        ):
            seen_candidates.add(exe_dir)
            candidates.append(exe_dir)

    chosen_dir: Optional[str] = None
    norm_current_py3 = os.path.normpath(current_py3) if current_py3 else None
    for cand_dir in candidates:
        cand_py = os.path.normpath(str(Path(cand_dir) / "python3"))
        if norm_current_py3 and cand_py == norm_current_py3 and _is_clt_path(cand_py):
            continue
        if _has_pil(cand_py):
            chosen_dir = cand_dir
            break

    if chosen_dir is None:
        resolved_fallback = os.pathsep.join(entries) if entries else path_value
        _PIL_PATH_CACHE[path_value] = resolved_fallback
        return resolved_fallback

    new_entries = [chosen_dir] + [e for e in entries if e != chosen_dir]
    resolved = os.pathsep.join(new_entries)
    _PIL_PATH_CACHE[path_value] = resolved
    return resolved


def get_env_snapshot(refresh: bool = False) -> EnvironmentSnapshot:
    global _ENV_CACHE
    if _ENV_CACHE is None or refresh:
        _ENV_CACHE = discover_environment()
    return _ENV_CACHE


def build_scrubbed_env(
    overrides: Optional[Dict[str, str]] = None,
    snap: Optional[EnvironmentSnapshot] = None,
) -> Dict[str, str]:
    env = {k: v for k, v in os.environ.items() if k in SAFE_ENV_KEYS}
    s = snap or get_env_snapshot()
    env.setdefault("CARGO_TARGET_DIR", s.cargo_target_dir)
    if s.developer_dir:
        env.setdefault("DEVELOPER_DIR", s.developer_dir)
    if s.android_home:
        env.setdefault("ANDROID_HOME", s.android_home)
    if s.java_home:
        env["JAVA_HOME"] = s.java_home
    if s.gguf_boot_dir:
        env.setdefault("SELFWARE_BOOT_DIR", s.gguf_boot_dir)
    if overrides:
        env.update(overrides)
    if "PATH" in env:
        env["PATH"] = prefer_python3_with_pil_in_path(env["PATH"])
    return env


def run_scrubbed_cmd(
    cmd: Sequence[str],
    *,
    cwd: Optional[Path] = None,
    env_overrides: Optional[Dict[str, str]] = None,
    timeout: float = 180.0,
    cache_key: Optional[Tuple[str, ...]] = None,
) -> CmdResult:
    if cache_key is not None and cache_key in _CMD_CACHE:
        return _CMD_CACHE[cache_key]

    snap = get_env_snapshot()
    env = build_scrubbed_env(overrides=env_overrides, snap=snap)
    work_cwd = str(cwd or Path(snap.workspace_root))
    t0 = time.perf_counter()
    proc = subprocess.run(
        list(cmd),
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
        cmd=list(cmd),
        returncode=proc.returncode,
        stdout=proc.stdout,
        stderr=proc.stderr,
        duration_ms=dt_ms,
    )
    if cache_key is not None:
        _CMD_CACHE[cache_key] = res
    return res


def cached_cargo_test_lib() -> Tuple[CmdResult, Dict[str, str]]:
    """Run `cargo test -p selfware-mobile --lib` once per suite invocation and parse test outcomes."""
    snap = get_env_snapshot()
    if not snap.cargo_bin:
        raise PrereqMissingError("CARGO_MISSING", "external_hardware_or_env", "cargo not found on PATH")
    res = run_scrubbed_cmd(
        [snap.cargo_bin, "test", "-p", "selfware-mobile", "--lib"],
        cwd=Path(snap.workspace_root),
        timeout=300.0,
        cache_key=("cargo_test_lib",),
    )
    outcomes: Dict[str, str] = {}
    for line in res.stdout.splitlines():
        m = re.match(r"^test\s+(\S+)\s+\.\.\.\s+(\w+)", line.strip())
        if m:
            outcomes[m.group(1)] = m.group(2)
    return res, outcomes


def assert_rust_unit_test_passed(substring: str) -> str:
    res, outcomes = cached_cargo_test_lib()
    if res.returncode != 0:
        raise AssertionError(
            f"cargo test -p selfware-mobile --lib failed (rc={res.returncode}):\n{res.stderr[-1200:]}"
        )
    matched = {name: status for name, status in outcomes.items() if substring in name}
    if not matched:
        raise AssertionError(f"Expected Rust unit test matching {substring!r} not found in cargo test --lib")
    failed = {k: v for k, v in matched.items() if v != "ok"}
    if failed:
        raise AssertionError(f"Rust unit test(s) failed: {failed}")
    return f"matched {len(matched)} test(s): {', '.join(sorted(matched.keys()))}"


def cached_cargo_fmt_check() -> CmdResult:
    snap = get_env_snapshot()
    if not snap.cargo_bin:
        raise PrereqMissingError("CARGO_MISSING", "external_hardware_or_env", "cargo not found")
    return run_scrubbed_cmd(
        [snap.cargo_bin, "fmt", "--check"],
        cwd=Path(snap.workspace_root),
        timeout=120.0,
        cache_key=("cargo_fmt_check",),
    )


def cached_cargo_clippy(package: Optional[str] = "selfware-mobile") -> CmdResult:
    snap = get_env_snapshot()
    if not snap.cargo_bin:
        raise PrereqMissingError("CARGO_MISSING", "external_hardware_or_env", "cargo not found")
    cmd = [snap.cargo_bin, "clippy"]
    if package:
        cmd.extend(["-p", package])
    cmd.extend(["--all-targets", "--", "-D", "warnings"])
    return run_scrubbed_cmd(
        cmd,
        cwd=Path(snap.workspace_root),
        timeout=300.0,
        cache_key=("cargo_clippy", package or "workspace"),
    )


def cached_cargo_test_target(test_name: str) -> CmdResult:
    snap = get_env_snapshot()
    ws = Path(snap.workspace_root)
    test_rs = ws / "crates" / "selfware-mobile" / "tests" / f"{test_name}.rs"
    if not test_rs.is_file():
        raise PrereqMissingError(
            f"MISSING_TEST_{test_name.upper()}",
            "impl_milestone_pending",
            f"Integration test file not yet created: {test_rs}",
        )
    if not snap.cargo_bin:
        raise PrereqMissingError("CARGO_MISSING", "external_hardware_or_env", "cargo not found")
    return run_scrubbed_cmd(
        [snap.cargo_bin, "test", "-p", "selfware-mobile", "--test", test_name],
        cwd=ws,
        timeout=300.0,
        cache_key=("cargo_test_target", test_name),
    )


def assert_cargo_test_target_case_passed(test_name: str, substring: str) -> str:
    """Run (cached) integration test target and assert case(s) matching `substring` actually passed."""
    res = cached_cargo_test_target(test_name)
    if res.returncode != 0:
        raise AssertionError(
            f"cargo test -p selfware-mobile --test {test_name} failed (rc={res.returncode}):\n{res.stderr[-1200:]}"
        )
    outcomes: Dict[str, str] = {}
    for line in res.stdout.splitlines():
        m = re.match(r"^test\s+(\S+)\s+\.\.\.\s+(\w+)", line.strip())
        if m:
            outcomes[m.group(1)] = m.group(2)
    matched = {name: status for name, status in outcomes.items() if substring in name}
    if not matched:
        raise AssertionError(
            f"Expected test case matching {substring!r} not found in --test {test_name} output; saw {sorted(outcomes.keys())}"
        )
    failed = {k: v for k, v in matched.items() if v != "ok"}
    if failed:
        raise AssertionError(f"Integration test case(s) failed in {test_name}: {failed}")
    return f"matched {len(matched)} test(s) in {test_name}: {', '.join(sorted(matched.keys()))}"


def assert_gradle_junit_testcase_passed(ws: Path, xml_filename: str, testcase_name: str) -> None:
    """Parse Gradle JUnit XML and assert `testcase_name` exists and passed with zero failures/skips."""
    xml_path = (
        ws
        / "mobile"
        / "android"
        / "SelfwareSubstrate"
        / "app"
        / "build"
        / "test-results"
        / "testDebugUnitTest"
        / xml_filename
    )
    if not xml_path.is_file():
        raise AssertionError(f"Expected Gradle JUnit XML report missing: {xml_path}")
    root = ET.parse(xml_path).getroot()
    cases = [tc for tc in root.iter("testcase") if tc.attrib.get("name") == testcase_name]
    if not cases:
        all_names = [tc.attrib.get("name", "") for tc in root.iter("testcase")]
        raise AssertionError(
            f"Testcase {testcase_name!r} not found in {xml_filename}; found {all_names}"
        )
    for tc in cases:
        for bad_tag in ("failure", "error", "skipped"):
            child = tc.find(bad_tag)
            if child is not None:
                raise AssertionError(
                    f"Gradle testcase {testcase_name!r} in {xml_filename} had <{bad_tag}>: {child.attrib.get('message', '')}"
                )


def run_cargo_example(
    example_name: str,
    args: Sequence[str],
    *,
    release: bool = False,
    env_overrides: Optional[Dict[str, str]] = None,
    timeout: float = 600.0,
    cache_key: Optional[Tuple[str, ...]] = None,
) -> CmdResult:
    snap = get_env_snapshot()
    ws = Path(snap.workspace_root)
    ex_rs = ws / "crates" / "selfware-mobile" / "examples" / f"{example_name}.rs"
    if not ex_rs.is_file():
        raise PrereqMissingError(
            f"MISSING_EXAMPLE_{example_name.upper()}",
            "impl_milestone_pending",
            f"Cargo example not yet created: {ex_rs}",
        )
    profile = "release" if release else "debug"
    prebuilt = Path(snap.cargo_target_dir) / profile / "examples" / example_name
    if prebuilt.is_file():
        src_files = [ex_rs] + list((ws / "crates" / "selfware-mobile" / "src").rglob("*.rs"))
        newest_src = max(p.stat().st_mtime for p in src_files) if src_files else 0.0
        if prebuilt.stat().st_mtime >= newest_src:
            return run_scrubbed_cmd(
                [str(prebuilt), *args],
                cwd=ws,
                env_overrides=env_overrides,
                timeout=timeout,
                cache_key=cache_key,
            )
    if not snap.cargo_bin:
        raise PrereqMissingError("CARGO_MISSING", "external_hardware_or_env", "cargo not found")
    cmd = [snap.cargo_bin, "run", "-p", "selfware-mobile"]
    if release:
        cmd.append("--release")
    cmd.extend(["--example", example_name, "--", *args])
    return run_scrubbed_cmd(cmd, cwd=ws, env_overrides=env_overrides, timeout=timeout, cache_key=cache_key)


def cached_swift_test() -> CmdResult:
    snap = get_env_snapshot()
    if not snap.swift_bin:
        raise PrereqMissingError("SWIFT_MISSING", "external_hardware_or_env", "swift toolchain not found")
    ws = Path(snap.workspace_root)
    pkg_dir = ws / "mobile" / "ios" / "SelfwareSubstrate"
    tdir = Path(snap.cargo_target_dir)
    lib_dir = None
    for cand in (tdir / "release", tdir / "debug"):
        if (cand / "libselfware_mobile.a").is_file():
            lib_dir = cand
            break
    if lib_dir is None:
        raise PrereqMissingError(
            "STATIC_LIB_MISSING",
            "external_hardware_or_env",
            f"libselfware_mobile.a not found under {tdir}",
        )
    return run_scrubbed_cmd(
        [snap.swift_bin, "test"],
        cwd=pkg_dir,
        env_overrides={"SELFWARE_MOBILE_LIB_DIR": str(lib_dir)},
        timeout=240.0,
        cache_key=("swift_test",),
    )


def gradle_java_args(snap: Optional[EnvironmentSnapshot] = None) -> List[str]:
    s = snap or get_env_snapshot()
    if s.java_home:
        return [f"-Dorg.gradle.java.home={s.java_home}"]
    return []


def cached_gradle_unit_test() -> CmdResult:
    snap = get_env_snapshot()
    if not snap.gradle_bin:
        raise PrereqMissingError("GRADLE_MISSING", "external_hardware_or_env", "gradle not found")
    if not snap.android_home:
        raise PrereqMissingError("ANDROID_SDK_MISSING", "external_hardware_or_env", "ANDROID_HOME not found")
    ws = Path(snap.workspace_root)
    android_dir = ws / "mobile" / "android" / "SelfwareSubstrate"
    return run_scrubbed_cmd(
        [snap.gradle_bin, ":app:testDebugUnitTest", "--no-daemon", *gradle_java_args(snap)],
        cwd=android_dir,
        timeout=300.0,
        cache_key=("gradle_unit_test",),
    )


def cached_gradle_compile_android_test() -> CmdResult:
    snap = get_env_snapshot()
    if not snap.gradle_bin:
        raise PrereqMissingError("GRADLE_MISSING", "external_hardware_or_env", "gradle not found")
    if not snap.android_home:
        raise PrereqMissingError("ANDROID_SDK_MISSING", "external_hardware_or_env", "ANDROID_HOME not found")
    ws = Path(snap.workspace_root)
    android_dir = ws / "mobile" / "android" / "SelfwareSubstrate"
    return run_scrubbed_cmd(
        [snap.gradle_bin, ":app:compileDebugAndroidTestKotlin", "--no-daemon", *gradle_java_args(snap)],
        cwd=android_dir,
        timeout=300.0,
        cache_key=("gradle_compile_android_test",),
    )


_C_COMMENT_OR_STR_RX = re.compile(
    r'"""[\s\S]*?"""|"(?:\\.|[^"\\])*"|/\*[\s\S]*?\*/|//[^\n]*'
)


def strip_c_style_comments(src: str) -> str:
    """Strip /* ... */ and // comments without corrupting string literals (such as URLs)."""
    return _C_COMMENT_OR_STR_RX.sub(
        lambda m: m.group(0) if m.group(0).startswith('"') else "",
        src,
    )


strip_kotlin_comments = strip_c_style_comments


def _skip_string_literal(src: str, idx: int) -> int:
    """If `src[idx:]` starts with a Swift/Kotlin string literal, return index past its end."""
    if src.startswith('"""', idx):
        end = src.find('"""', idx + 3)
        return len(src) if end < 0 else end + 3
    if idx < len(src) and src[idx] == '"':
        j = idx + 1
        while j < len(src):
            if src[j] == "\\":
                j += 2
                continue
            if src[j] == '"':
                return j + 1
            if src[j] == "\n":
                return j
            j += 1
        return len(src)
    return idx + 1


def _mask_c_style_strings(src: str) -> str:
    """Replace string literal contents (multiline & single-line) with empty `\"\"` for structural checks."""
    return _C_COMMENT_OR_STR_RX.sub(
        lambda m: '""' if m.group(0).startswith('"') else "",
        src,
    )


def _strip_multiline_strings(src: str) -> str:
    """Erase Swift/Kotlin triple-quoted multiline string contents."""
    return re.sub(r'"""[\s\S]*?"""', '""', src)


def _extract_collection_string_sets(no_multi: str, *, lang: str) -> List[set[str]]:
    """Extract sets of single-line string literals inside array/set declarations."""
    blocks: List[str] = []
    if lang == "swift":
        i = 0
        n = len(no_multi)
        while i < n:
            ch = no_multi[i]
            if ch == '"':
                i = _skip_string_literal(no_multi, i)
                continue
            if ch == "[":
                start = i
                depth = 0
                j = i
                while j < n:
                    if no_multi[j] == '"':
                        j = _skip_string_literal(no_multi, j)
                        continue
                    if no_multi[j] == "[":
                        depth += 1
                    elif no_multi[j] == "]":
                        depth -= 1
                        if depth == 0:
                            blocks.append(no_multi[start : j + 1])
                            break
                    j += 1
            i += 1
    else:
        for m in re.finditer(r"\b(?:setOf|listOf|arrayOf|mutableSetOf|mutableListOf)\s*\(", no_multi):
            start = m.end() - 1
            depth = 0
            j = start
            n = len(no_multi)
            while j < n:
                if no_multi[j] == '"':
                    j = _skip_string_literal(no_multi, j)
                    continue
                if no_multi[j] == "(":
                    depth += 1
                elif no_multi[j] == ")":
                    depth -= 1
                    if depth == 0:
                        blocks.append(no_multi[start : j + 1])
                        break
                j += 1
    out: List[set[str]] = []
    for blk in blocks:
        lits = {s.strip().lower() for s in re.findall(r'"((?:\\.|[^"\\\n])*)"', blk)}
        if lits:
            out.append(lits)
    return out


def _single_line_string_literals(no_multi: str) -> set[str]:
    return {s.strip().lower() for s in re.findall(r'"((?:\\.|[^"\\\n])*)"', no_multi)}


def _extract_brace_block(src: str, signature_rx: re.Pattern[str]) -> str:
    m = signature_rx.search(src)
    if not m:
        return ""
    brace_start = src.find("{", m.end() - 1)
    if brace_start < 0:
        return ""
    depth = 0
    idx = brace_start
    n = len(src)
    while idx < n:
        ch = src[idx]
        if ch == '"':
            idx = _skip_string_literal(src, idx)
            continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return src[m.start() : idx + 1]
        idx += 1
    return src[m.start() :]


def _extract_kotlin_function_body(src: str, func_name: str) -> str:
    """Extract a Kotlin `fun` declaration whether it uses a `{ ... }` block or `= expr` body."""
    m = re.search(rf"\bfun\s+(?:<[^>{{}}]+>\s*)?{re.escape(func_name)}\s*\(", src)
    if not m:
        return ""
    n = len(src)
    idx = m.end() - 1
    paren_depth = 0
    while idx < n:
        ch = src[idx]
        if ch == '"':
            idx = _skip_string_literal(src, idx)
            continue
        if ch == "(":
            paren_depth += 1
        elif ch == ")":
            paren_depth -= 1
            if paren_depth == 0:
                idx += 1
                break
        idx += 1
    else:
        return ""

    # Scan past optional `: ReturnType` (ignoring `=` inside default params already consumed)
    angle_depth = 0
    sig_paren_depth = 0
    while idx < n:
        ch = src[idx]
        if ch == '"':
            idx = _skip_string_literal(src, idx)
            continue
        if ch == "<":
            angle_depth += 1
        elif ch == ">" and angle_depth > 0:
            angle_depth -= 1
        elif ch == "(":
            sig_paren_depth += 1
        elif ch == ")" and sig_paren_depth > 0:
            sig_paren_depth -= 1
        elif angle_depth == 0 and sig_paren_depth == 0:
            if ch == "{":
                depth = 0
                j = idx
                while j < n:
                    if src[j] == '"':
                        j = _skip_string_literal(src, j)
                        continue
                    if src[j] == "{":
                        depth += 1
                    elif src[j] == "}":
                        depth -= 1
                        if depth == 0:
                            return src[m.start() : j + 1]
                    j += 1
                return src[m.start() :]
            if ch == "=":
                # Expression-body function: extract up to end of expression
                j = idx + 1
                p_dep = 0
                b_dep = 0
                c_dep = 0
                seen_token = False
                while j < n:
                    ech = src[j]
                    if ech == '"':
                        seen_token = True
                        j = _skip_string_literal(src, j)
                        continue
                    if ech == "(":
                        seen_token = True
                        p_dep += 1
                    elif ech == ")" and p_dep > 0:
                        p_dep -= 1
                    elif ech == "[":
                        seen_token = True
                        b_dep += 1
                    elif ech == "]" and b_dep > 0:
                        b_dep -= 1
                    elif ech == "{":
                        seen_token = True
                        c_dep += 1
                    elif ech == "}":
                        if c_dep > 0:
                            c_dep -= 1
                        elif p_dep == 0 and b_dep == 0:
                            return src[m.start() : j].rstrip()
                    elif ech == "\n" and p_dep == 0 and b_dep == 0 and c_dep == 0:
                        if seen_token:
                            k = j + 1
                            while k < n and src[k] in " \t":
                                k += 1
                            if k >= n or src[k] == "\n":
                                return src[m.start() : j].rstrip()
                            rest = src[k:]
                            if not re.match(r"^(?:\.|[?][.:]|&&|\|\||[+\-*/%]=?|\bis\b|\bas\b|\bin\b)", rest):
                                return src[m.start() : j].rstrip()
                    elif not ech.isspace():
                        seen_token = True
                    j += 1
                return src[m.start() :].rstrip()
        idx += 1
    return ""


def _strip_balanced_call_suffix(code: str, func_name: str, suffix_rx: re.Pattern[str]) -> str:
    """Remove `func_name(...)` + optional matching suffix (e.g. `.first` / `.firstOrNull()`)."""
    out_parts: List[str] = []
    pos = 0
    rx = re.compile(rf"\b{re.escape(func_name)}\s*\(")
    n = len(code)
    while pos < n:
        m = rx.search(code, pos)
        if not m:
            out_parts.append(code[pos:])
            break
        out_parts.append(code[pos : m.start()])
        depth = 0
        j = m.end() - 1
        while j < n:
            if code[j] == '"':
                j = _skip_string_literal(code, j)
                continue
            if code[j] == "(":
                depth += 1
            elif code[j] == ")":
                depth -= 1
                if depth == 0:
                    j += 1
                    break
            j += 1
        sm = suffix_rx.match(code, j)
        pos = sm.end() if sm else j
    return "".join(out_parts)


IOS_NOVELTY_VOICES = (
    "Albert", "Bad News", "Bahh", "Bells", "Boing", "Bubbles", "Cellos", "Eddy",
    "Flo", "Fred", "Good News", "Grandma", "Grandpa", "Jester", "Junior", "Organ",
    "Ralph", "Reed", "Rocko", "Sandy", "Shelley", "Superstar", "Trinoids",
    "Whisper", "Wobble", "Zarvox",
)

IOS_PREFERRED_VOICES = (
    "serena", "stephanie", "kate", "martha",
    "moira",
    "zoe", "ava", "allison", "samantha",
    "tessa", "karen", "matilda",
)

ANDROID_PREFERRED_VOICES = (
    "en-gb-x-gba-local",
    "en-gb-x-gbc-local",
    "en-gb-x-rjs-local",
    "en-ie",
    "en-us-x-tpf-local",
    "en-us-x-iob-local",
    "en-us-x-sfg-local",
    "en-au-x-aua-local",
    "en-au-x-auc-local",
)


def verify_ios_voice_casting_contract(ws: Path, swift_res: Optional[CmdResult] = None) -> None:
    """Verify Tier-1 female voice ranking, prosody, novelty exclusion & passed Swift unit tests."""
    vg_swift = ws / "mobile" / "ios" / "SelfwareSubstrate" / "Sources" / "SelfwareSubstrateUI" / "VoiceGuideEngine.swift"
    if not vg_swift.is_file():
        raise PrereqMissingError("MISSING_VOICE_GUIDE_SWIFT", "impl_milestone_pending", f"Missing {vg_swift}")
    clean = strip_c_style_comments(vg_swift.read_text(encoding="utf-8"))
    no_multi = _strip_multiline_strings(clean)
    code_only = _mask_c_style_strings(clean)
    single_lits = _single_line_string_literals(no_multi)
    collection_sets = _extract_collection_string_sets(no_multi, lang="swift")
    # If M2 has not yet landed the female ranking / novelty exclusion upgrade, mark impl_milestone_pending.
    if "serena" not in single_lits or "moira" not in single_lits or "zarvox" not in single_lits:
        raise PrereqMissingError(
            "VOICE_CASTING_PENDING_IOS",
            "impl_milestone_pending",
            "M2 Tier-1 female voice ranking & novelty exclusion not yet landed in VoiceGuideEngine.swift",
        )
    # 1. All 26 novelty voices excluded in a real array/set declaration & all 12 Tier-1..4 preferred names present
    expected_novelty = {nv.lower() for nv in IOS_NOVELTY_VOICES}
    assert any(expected_novelty.issubset(cset) for cset in collection_sets), (
        "All 26 novelty voices must be declared in an array/set literal in VoiceGuideEngine.swift "
        f"(missing from collections: {sorted(expected_novelty - set().union(*collection_sets)) if collection_sets else sorted(expected_novelty)})"
    )
    for fav in IOS_PREFERRED_VOICES:
        assert fav in single_lits, f"Tier-1 preferred voice {fav!r} missing as single-line string literal in VoiceGuideEngine.swift"
    # 2. Quality ranking (.premium > .enhanced > .default) and prosody constants (in code, not strings/comments)
    code_low = code_only.lower()
    assert ".premium" in code_only and ".enhanced" in code_only and ".default" in code_only, (
        "Quality ranking (.premium/.enhanced/.default) missing in VoiceGuideEngine.swift"
    )
    assert "qualityrank" in code_low, "qualityRank comparison missing in VoiceGuideEngine.swift"
    for const in ("0.52", "0.51", "1.05", "0.98", "0.06"):
        assert const in code_only, f"Expected iOS prosody constant {const!r} missing in VoiceGuideEngine.swift"
    # 3. Forbid blind .first fallback or .sorted bypass inside selectLocalVoice / selectBestOfflineVoice
    sel_local_block = _extract_brace_block(clean, re.compile(r"\bfunc\s+selectLocalVoice\b[^{]*\{"))
    assert sel_local_block, "Missing selectLocalVoice block in VoiceGuideEngine.swift"
    sel_local_code = _mask_c_style_strings(sel_local_block)
    assert re.search(r"\bselectBestOfflineVoice\s*\(", sel_local_code), (
        "VoiceGuideEngine.selectLocalVoice must delegate ranking to selectBestOfflineVoice(...)"
    )
    sel_best_block = _extract_brace_block(clean, re.compile(r"\bfunc\s+selectBestOfflineVoice\b[^{]*\{"))
    assert sel_best_block, "Missing selectBestOfflineVoice block in VoiceGuideEngine.swift"
    sel_best_code = _mask_c_style_strings(sel_best_block)
    assert re.search(r"\brankOfflineVoices\s*\(", sel_best_code), (
        "VoiceGuideEngine.selectBestOfflineVoice must delegate to rankOfflineVoices(...)"
    )
    assert not re.search(r"\.sorted\b", sel_local_code), (
        "Regression: .sorted bypass inside VoiceGuideEngine.selectLocalVoice"
    )
    assert not re.search(r"\.sorted\b", sel_best_code), (
        "Regression: .sorted bypass inside VoiceGuideEngine.selectBestOfflineVoice"
    )
    # In selectLocalVoice, only installedVoices.first(where: { ... picked.identifier ... }) is permitted
    sel_local_allowed = re.sub(
        r"\binstalledVoices\.first\s*\(\s*where\s*:\s*\{[^{}]*\bpicked\.identifier\b[^{}]*\}\s*\)",
        "",
        sel_local_code,
    )
    assert not re.search(r"\.first\b", sel_local_allowed), (
        "Regression: unapproved .first call inside VoiceGuideEngine.selectLocalVoice"
    )
    # In selectBestOfflineVoice, only rankOfflineVoices(...).first is permitted
    sel_best_allowed = _strip_balanced_call_suffix(
        sel_best_code, "rankOfflineVoices", re.compile(r"\s*\.first\b")
    )
    assert not re.search(r"\.first\b", sel_best_allowed), (
        "Regression: unapproved .first call inside VoiceGuideEngine.selectBestOfflineVoice"
    )
    # 4. Assert exact Swift voice-ranking & prosody unit tests passed
    res = swift_res or cached_swift_test()
    assert res.returncode == 0, f"swift test failed:\n{res.stderr or res.stdout}"
    combined = res.stdout + "\n" + res.stderr
    for tc_name in (
        "testVoiceRankingExcludesNoveltyAndPrefersBritishIrishFemaleWarmth",
        "testNaturalSpeechProsodyClausePlanningAndSpeculativeAcknowledgment",
    ):
        assert re.search(rf"{re.escape(tc_name)}.*passed", combined), (
            f"Expected Swift test {tc_name!r} to run and pass in swift test output"
        )


def verify_android_voice_casting_contract(ws: Path, gradle_res: Optional[CmdResult] = None) -> None:
    """Verify Tier-1 offline female voice ranking, prosody, novelty exclusion & passed Gradle unit tests."""
    matches = list((ws / "mobile" / "android").rglob("VoiceGuideManager.kt"))
    if not matches:
        raise PrereqMissingError("MISSING_VOICE_GUIDE_KT", "impl_milestone_pending", "VoiceGuideManager.kt missing")
    clean = strip_c_style_comments(matches[0].read_text(encoding="utf-8"))
    no_multi = _strip_multiline_strings(clean)
    code_only = _mask_c_style_strings(clean)
    single_lits = _single_line_string_literals(no_multi)
    collection_sets = _extract_collection_string_sets(no_multi, lang="kotlin")
    if "en-gb-x-gba-local" not in single_lits:
        raise PrereqMissingError(
            "VOICE_CASTING_PENDING_ANDROID",
            "impl_milestone_pending",
            "M2 Tier-1 offline voice ranking (en-gb-x-gba-local etc.) not yet landed in VoiceGuideManager.kt",
        )
    # 1. All 26 novelty voices excluded in a real setOf/listOf declaration & all preferred Android voice IDs present
    expected_novelty = {nv.lower() for nv in IOS_NOVELTY_VOICES}
    assert any(expected_novelty.issubset(cset) for cset in collection_sets), (
        "All 26 novelty voices must be declared in setOf/listOf in VoiceGuideManager.kt"
    )
    for pref in ANDROID_PREFERRED_VOICES:
        assert pref in single_lits, f"Preferred offline Android voice {pref!r} missing in VoiceGuideManager.kt"
    # 2. Offline synthesis enforcement & prosody constants
    assert "KEY_FEATURE_NETWORK_SYNTHESIS" in code_only and '"false"' in no_multi, (
        "KEY_FEATURE_NETWORK_SYNTHESIS = \"false\" missing in VoiceGuideManager.kt"
    )
    assert "isNetworkConnectionRequired" in code_only, "isNetworkConnectionRequired filter missing in VoiceGuideManager.kt"
    for const in ("1.05f", "1.06f", "0.98f", "60L"):
        assert const in code_only, f"Expected Android prosody constant {const!r} missing in VoiceGuideManager.kt"
    # 3. Extract selectBestOfflineVoice & initOfflineTts (handling both `{}` and `= expr` bodies)
    sel_block = _extract_kotlin_function_body(clean, "selectBestOfflineVoice")
    assert sel_block, "selectBestOfflineVoice missing in VoiceGuideManager.kt"
    sel_code = _mask_c_style_strings(sel_block)
    assert re.search(r"\brankOfflineVoices\s*\(", sel_code), (
        "selectBestOfflineVoice must delegate to rankOfflineVoices(...)"
    )
    assert not re.search(r"\.sorted(?:With|By|Descending)?\b", sel_code), (
        "Regression: .sorted bypass inside VoiceGuideManager.selectBestOfflineVoice"
    )
    sel_allowed = _strip_balanced_call_suffix(
        sel_code, "rankOfflineVoices", re.compile(r"\s*\.first(?:OrNull)?\s*\(\s*\)")
    )
    assert not re.search(r"\.first(?:OrNull)?\b", sel_allowed), (
        "Regression: unapproved .first/.firstOrNull call inside VoiceGuideManager.selectBestOfflineVoice"
    )

    init_block = _extract_kotlin_function_body(clean, "initOfflineTts")
    assert init_block, "initOfflineTts block missing in VoiceGuideManager.kt"
    init_code = _mask_c_style_strings(init_block)
    assert re.search(r"\bselectBestOfflineVoice\s*\(", init_code), (
        "initOfflineTts must select voice via selectBestOfflineVoice(...)"
    )
    for blind_pat in (
        r"\bcandidates\.first(?:OrNull)?\b",
        r"\blocalVoices\.first(?:OrNull)?\b",
        r"\binstalledLocalVoices\.first(?:OrNull)?\s*\(\s*\)",
        r"val\s+offlineVoice\s*=\s*installedLocalVoices\.firstOrNull\s*\{",
    ):
        assert not re.search(blind_pat, init_code), (
            f"Regression: blind fallback {blind_pat!r} inside VoiceGuideManager.initOfflineTts"
        )
    # 4. Assert exact Gradle unit test cases passed in JUnit XML
    res = gradle_res or cached_gradle_unit_test()
    assert res.returncode == 0, f"Gradle unit tests failed:\n{res.stderr[-1200:]}"
    for tc_name in (
        "offlineVoiceRankingExcludesNoveltyAndPrefersBritishIrishWarmth",
        "voiceGuideManagerQuickChipsAndNaturalProsodyPlanningWork",
    ):
        assert_gradle_junit_testcase_passed(
            ws,
            "TEST-design.selfware.substrate.VoiceAndAnimationTest.xml",
            tc_name,
        )


def find_probe_script(ws: Optional[Path] = None) -> Optional[Path]:
    root = ws or resolve_workspace_root()
    for name in (
        "probe_solana_seeker_adb.py",
        "probe_android_adb.py",
    ):
        cand = root / "scripts" / name
        if cand.is_file():
            return cand
    return None


def find_rust_symbol(pattern: str, ws: Optional[Path] = None) -> bool:
    root = ws or resolve_workspace_root()
    rx = re.compile(pattern)
    search_dirs = [
        root / "crates" / "selfware-mobile" / "src",
        root / "crates" / "selfware-mobile" / "tests",
    ]
    for sdir in search_dirs:
        if not sdir.is_dir():
            continue
        for rs in sdir.rglob("*.rs"):
            if rx.search(rs.read_text(errors="replace")):
                return True
    return False


def scan_text_for_secrets(text: str, source_label: str = "<text>") -> List[str]:
    findings: List[str] = []
    for pat_name, rx in SECRET_PATTERNS:
        if rx.search(text):
            # Never include matched secret text in the finding string!
            findings.append(f"{source_label}: matched secret pattern '{pat_name}'")
    return findings


def scan_paths_for_secrets(paths: Sequence[Path]) -> List[str]:
    findings: List[str] = []
    for path in paths:
        if not path.is_file():
            continue
        if path.name.startswith(".env"):
            continue
        try:
            text = path.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        findings.extend(scan_text_for_secrets(text, str(path)))
    return findings


def _ast_const_strings(node: ast.AST) -> List[str]:
    out: List[str] = []
    for sub in ast.walk(node):
        if isinstance(sub, ast.Constant) and isinstance(sub.value, str):
            out.append(sub.value)
    return out


def _resolve_path_expr(node: ast.AST, bindings: Dict[str, List[str]]) -> List[str]:
    """Resolve simple local string / Path / BinOp(`/`) / f-string expressions using `bindings`."""
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return [node.value]
    if isinstance(node, ast.Name):
        return list(bindings.get(node.id, []))
    if isinstance(node, ast.JoinedStr):
        parts: List[str] = [""]
        for val in node.values:
            if isinstance(val, ast.Constant) and isinstance(val.value, str):
                parts = [p + val.value for p in parts]
            elif isinstance(val, ast.FormattedValue):
                sub = _resolve_path_expr(val.value, bindings)
                if sub:
                    parts = [p + s for p in parts for s in sub[:4]]
                else:
                    parts = [p + "/" for p in parts]
        return parts
    if isinstance(node, ast.BinOp) and isinstance(node.op, (ast.Div, ast.Add)):
        left = _resolve_path_expr(node.left, bindings)
        right = _resolve_path_expr(node.right, bindings)
        sep = "/" if isinstance(node.op, ast.Div) else ""
        out: List[str] = []
        if left and right:
            for l in left[:4]:
                for r in right[:4]:
                    out.append(f"{l.rstrip('/')}{sep}{r.lstrip('/')}" if sep else f"{l}{r}")
        out.extend(left)
        out.extend(right)
        return out
    if isinstance(node, ast.Call):
        fn = ast.unparse(node.func)
        if fn in ("Path", "pathlib.Path", "PurePath", "PurePosixPath", "str", "os.fspath"):
            out = []
            resolved_parts = [_resolve_path_expr(a, bindings) for a in node.args]
            if resolved_parts and all(resolved_parts):
                joined = "/".join(rp[0].rstrip("/") for rp in resolved_parts if rp)
                if joined:
                    out.append(joined)
            for rp in resolved_parts:
                out.extend(rp)
            return out
        if fn in ("os.path.join", "posixpath.join"):
            resolved_parts = [_resolve_path_expr(a, bindings) for a in node.args]
            out = []
            flat = [rp[0] for rp in resolved_parts if rp]
            if flat:
                out.append("/".join(p.rstrip("/") for p in flat))
            for rp in resolved_parts:
                out.extend(rp)
            return out
    return _ast_const_strings(node)


def scan_python_script_for_protected_writes(py_path: Path) -> List[str]:
    """AST-scan a Python script/test for file-write or mutating subprocess targets matching PROTECTED_PATH_RX."""
    findings: List[str] = []
    try:
        src = py_path.read_text(encoding="utf-8", errors="replace")
        tree = ast.parse(src, filename=str(py_path))
    except (OSError, SyntaxError):
        return findings

    write_methods = {"write_text", "write_bytes", "unlink", "rmdir", "touch", "replace", "rename"}
    mutating_funcs = {
        "shutil.copy", "shutil.copy2", "shutil.copyfile", "shutil.copytree",
        "shutil.move", "shutil.rmtree", "os.replace", "os.rename",
        "os.remove", "os.unlink", "os.rmdir",
    }
    shell_mutating_cmds = {"cp", "mv", "rm", "tee", "touch", "chmod", "chown"}
    git_mutating_subcmds = {"add", "apply", "checkout", "clean", "commit", "merge", "mv", "rebase", "reset", "restore", "rm", "stash", "switch"}

    def _check_expr(expr: ast.AST, bindings: Dict[str, List[str]]) -> None:
        stack: List[ast.AST] = [expr]
        while stack:
            cur = stack.pop()
            if isinstance(cur, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                continue
            if isinstance(cur, ast.Call):
                node = cur
                func_name = ast.unparse(node.func)
                candidate_nodes: List[ast.AST] = []
                is_mutating = False

                if isinstance(node.func, ast.Name) and node.func.id == "open":
                    mode_val = ""
                    if len(node.args) >= 2 and isinstance(node.args[1], ast.Constant) and isinstance(node.args[1].value, str):
                        mode_val = node.args[1].value
                    for kw in node.keywords:
                        if kw.arg == "mode" and isinstance(kw.value, ast.Constant) and isinstance(kw.value.value, str):
                            mode_val = kw.value.value
                    if any(ch in mode_val for ch in ("w", "a", "x", "+")):
                        is_mutating = True
                        if node.args:
                            candidate_nodes.append(node.args[0])
                        for kw in node.keywords:
                            if kw.arg == "file":
                                candidate_nodes.append(kw.value)
                elif isinstance(node.func, ast.Attribute) and node.func.attr in write_methods:
                    if not (node.func.attr == "replace" and len(node.args) >= 2):
                        is_mutating = True
                        candidate_nodes.append(node.func.value)
                        candidate_nodes.extend(node.args)
                elif func_name in mutating_funcs:
                    is_mutating = True
                    candidate_nodes.extend(node.args)
                elif func_name in ("subprocess.run", "subprocess.Popen", "subprocess.call", "subprocess.check_call", "run_scrubbed_cmd"):
                    if node.args and isinstance(node.args[0], (ast.List, ast.Tuple)):
                        elts = node.args[0].elts
                        lit_tokens: List[str] = []
                        for el in elts:
                            if isinstance(el, ast.Constant) and isinstance(el.value, str):
                                lit_tokens.append(el.value)
                            else:
                                lit_tokens.extend(_resolve_path_expr(el, bindings)[:1])
                        cmd0 = Path(lit_tokens[0]).name if lit_tokens else ""
                        if cmd0 in shell_mutating_cmds or (cmd0 == "git" and any(t in git_mutating_subcmds for t in lit_tokens[1:])):
                            is_mutating = True
                            candidate_nodes.extend(elts)

                if is_mutating:
                    joined = " ".join(ast.unparse(n) for n in candidate_nodes)
                    strs = [s for n in candidate_nodes for s in _resolve_path_expr(n, bindings)]
                    if PROTECTED_PATH_RX.search(joined) or any(PROTECTED_PATH_RX.search(s) for s in strs):
                        findings.append(f"{py_path}:{node.lineno}: potential protected-path write in {func_name}(...)")
            stack.extend(ast.iter_child_nodes(cur))

    def _scan_stmts(stmts: Sequence[ast.stmt], inherited: Dict[str, List[str]]) -> None:
        bindings: Dict[str, List[str]] = {k: list(v) for k, v in inherited.items()}
        for stmt in stmts:
            if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
                for dec in stmt.decorator_list:
                    _check_expr(dec, bindings)
                _scan_stmts(stmt.body, bindings)
                continue
            if isinstance(stmt, ast.ClassDef):
                _scan_stmts(stmt.body, bindings)
                continue
            if isinstance(stmt, ast.Assign):
                _check_expr(stmt.value, bindings)
                resolved = _resolve_path_expr(stmt.value, bindings)
                for tgt in stmt.targets:
                    if isinstance(tgt, ast.Name):
                        if resolved:
                            bindings[tgt.id] = resolved
                        else:
                            bindings.pop(tgt.id, None)
                continue
            if isinstance(stmt, ast.AnnAssign):
                if stmt.value is not None:
                    _check_expr(stmt.value, bindings)
                    resolved = _resolve_path_expr(stmt.value, bindings)
                    if isinstance(stmt.target, ast.Name):
                        if resolved:
                            bindings[stmt.target.id] = resolved
                        else:
                            bindings.pop(stmt.target.id, None)
                continue
            if isinstance(stmt, ast.If):
                _check_expr(stmt.test, bindings)
                _scan_stmts(stmt.body, bindings)
                _scan_stmts(stmt.orelse, bindings)
                continue
            if isinstance(stmt, (ast.For, ast.AsyncFor)):
                _check_expr(stmt.iter, bindings)
                _scan_stmts(stmt.body, bindings)
                _scan_stmts(stmt.orelse, bindings)
                continue
            if isinstance(stmt, ast.While):
                _check_expr(stmt.test, bindings)
                _scan_stmts(stmt.body, bindings)
                _scan_stmts(stmt.orelse, bindings)
                continue
            if isinstance(stmt, (ast.With, ast.AsyncWith)):
                for item in stmt.items:
                    _check_expr(item.context_expr, bindings)
                _scan_stmts(stmt.body, bindings)
                continue
            if isinstance(stmt, ast.Try):
                _scan_stmts(stmt.body, bindings)
                for h in stmt.handlers:
                    _scan_stmts(h.body, bindings)
                _scan_stmts(stmt.orelse, bindings)
                _scan_stmts(stmt.finalbody, bindings)
                continue
            _check_expr(stmt, bindings)

    _scan_stmts(tree.body, {})
    return findings


def scan_shell_script_for_protected_writes(sh_path: Path) -> List[str]:
    """Scan a shell script for redirections or mutating commands targeting PROTECTED_PATH_RX."""
    findings: List[str] = []
    try:
        lines = sh_path.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return findings
    mut_rx = re.compile(r"(?:>>?|\b(?:tee|cp|mv|rm|touch|sed\s+-i|install)\b)")
    for idx, raw in enumerate(lines, start=1):
        stripped = raw.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if PROTECTED_PATH_RX.search(stripped) and mut_rx.search(stripped):
            findings.append(f"{sh_path}:{idx}: potential protected-path write: {stripped[:120]}")
    return findings


def parse_c_header_exported_symbols(header_path: Path) -> List[str]:
    text = header_path.read_text(encoding="utf-8")
    # Match declarations like: SwMobileHandle *sw_mobile_init( or char *sw_mobile_... or void sw_mobile_...
    syms = re.findall(r"\b(sw_mobile_[a-z0-9_]+)\s*\(", text)
    # Deduplicate preserving order
    seen: List[str] = []
    for s in syms:
        if s not in seen:
            seen.append(s)
    return seen


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


class MobileFfiClient:
    """Crash-safe ctypes wrapper around `libselfware_mobile.dylib` (`selfware_mobile.h`)."""

    def __init__(self, vault_dir: Path, privacy_mode: int = 0, dylib_path: Optional[Path] = None) -> None:
        path = dylib_path or resolve_dylib_path(resolve_cargo_target_dir())
        if path is None or not path.is_file():
            raise PrereqMissingError(
                "DYLIB_MISSING",
                "external_hardware_or_env",
                "libselfware_mobile.dylib not found in CARGO_TARGET_DIR",
            )
        self.dylib_path = path
        self.lib = ctypes.CDLL(str(path))
        self._configure_signatures()
        self.vault_dir = vault_dir
        self.privacy_mode = privacy_mode
        self.handle: Optional[int] = None

    def _configure_signatures(self) -> None:
        c_void_p = ctypes.c_void_p
        c_char_p = ctypes.c_char_p
        c_uint8 = ctypes.c_uint8
        c_uint32 = ctypes.c_uint32
        c_uint64 = ctypes.c_uint64
        c_int32 = ctypes.c_int32
        c_size_t = ctypes.c_size_t

        self.lib.sw_mobile_init.argtypes = [c_char_p, ctypes.POINTER(c_uint8), c_size_t, c_uint8]
        self.lib.sw_mobile_init.restype = c_void_p

        self.lib.sw_mobile_destroy.argtypes = [c_void_p]
        self.lib.sw_mobile_destroy.restype = None

        self.lib.sw_mobile_free_string.argtypes = [c_void_p]
        self.lib.sw_mobile_free_string.restype = None

        for fn_name in (
            "sw_mobile_probe_device_json",
            "sw_mobile_privacy_ledger_json",
            "sw_mobile_list_micro_apps_json",
            "sw_mobile_peripherals_audit_json",
        ):
            fn = getattr(self.lib, fn_name)
            fn.argtypes = [c_void_p]
            fn.restype = c_void_p

        self.lib.sw_mobile_list_personas_json.argtypes = []
        self.lib.sw_mobile_list_personas_json.restype = c_void_p

        for fn_name in (
            "sw_mobile_load_models",
            "sw_mobile_route_voice_intent",
            "sw_mobile_get_micro_app_json",
            "sw_mobile_peripherals_update_inventory",
            "sw_mobile_peripherals_authorize",
            "sw_mobile_peripherals_revoke",
            "sw_mobile_set_persona",
            "sw_mobile_render_persona_copy_json",
        ):
            fn = getattr(self.lib, fn_name)
            fn.argtypes = [c_void_p, c_char_p]
            fn.restype = c_void_p

        self.lib.sw_mobile_dispatch_action.argtypes = [c_void_p, c_char_p, c_char_p]
        self.lib.sw_mobile_dispatch_action.restype = c_void_p

        self.lib.sw_mobile_voice_command.argtypes = [c_void_p, c_char_p, c_char_p, c_void_p, c_void_p]
        self.lib.sw_mobile_voice_command.restype = c_void_p

        self.lib.sw_mobile_build_or_edit_micro_app.argtypes = [
            c_void_p,
            c_char_p,
            c_char_p,
            c_char_p,
            c_void_p,
            c_void_p,
        ]
        self.lib.sw_mobile_build_or_edit_micro_app.restype = c_void_p

        self.lib.sw_mobile_rollback_micro_app.argtypes = [c_void_p, c_char_p, c_uint64]
        self.lib.sw_mobile_rollback_micro_app.restype = c_void_p

        self.lib.sw_mobile_on_lifecycle_event.argtypes = [c_void_p, c_uint32]
        self.lib.sw_mobile_on_lifecycle_event.restype = c_int32

        self.lib.sw_mobile_jepa_suggest_next_steps.argtypes = [c_void_p, c_char_p, c_char_p, c_uint32]
        self.lib.sw_mobile_jepa_suggest_next_steps.restype = c_void_p

        self.lib.sw_mobile_peripherals_authorize_command.argtypes = [
            c_void_p,
            c_char_p,
            c_char_p,
            c_uint64,
            c_uint8,
            c_int32,
        ]
        self.lib.sw_mobile_peripherals_authorize_command.restype = c_void_p

        self.lib.sw_mobile_peripherals_recommend_json.argtypes = [c_char_p]
        self.lib.sw_mobile_peripherals_recommend_json.restype = c_void_p

        self.lib.sw_mobile_peripherals_decode_ble_json.argtypes = [c_char_p, c_char_p]
        self.lib.sw_mobile_peripherals_decode_ble_json.restype = c_void_p

        self.lib.sw_mobile_peripherals_decode_ndef_json.argtypes = [c_char_p]
        self.lib.sw_mobile_peripherals_decode_ndef_json.restype = c_void_p

        self.lib.sw_mobile_peripherals_benchmark_json.argtypes = [c_uint32]
        self.lib.sw_mobile_peripherals_benchmark_json.restype = c_void_p

        self._missing_f8_symbols: List[str] = []
        for fn_name in ("sw_mobile_record_energy_snapshot", "sw_mobile_benchmark_model_json"):
            fn = getattr(self.lib, fn_name, None)
            if fn is None:
                self._missing_f8_symbols.append(fn_name)
            else:
                fn.argtypes = [c_void_p, c_char_p]
                fn.restype = c_void_p

    def __enter__(self) -> "MobileFfiClient":
        self.vault_dir.mkdir(parents=True, exist_ok=True)
        key_arr = (ctypes.c_uint8 * 32)(*([0x42] * 32))
        handle = self.lib.sw_mobile_init(
            str(self.vault_dir).encode("utf-8"),
            key_arr,
            32,
            self.privacy_mode,
        )
        if not handle:
            raise RuntimeError("sw_mobile_init returned NULL")
        self.handle = handle
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        if self.handle:
            self.lib.sw_mobile_destroy(self.handle)
            self.handle = None

    def _consume_json(self, ptr: Optional[int]) -> Dict[str, Any]:
        if not ptr:
            raise RuntimeError("FFI returned NULL char*")
        try:
            raw = ctypes.cast(ptr, ctypes.c_char_p).value
            if raw is None:
                raise RuntimeError("FFI char* decoded to None")
            return json.loads(raw.decode("utf-8"))
        finally:
            self.lib.sw_mobile_free_string(ptr)

    def probe_device(self) -> Dict[str, Any]:
        return self._consume_json(self.lib.sw_mobile_probe_device_json(self.handle))

    def load_models(self, models_dir: Path) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_load_models(self.handle, str(models_dir).encode("utf-8"))
        )

    def privacy_ledger(self) -> Dict[str, Any]:
        return self._consume_json(self.lib.sw_mobile_privacy_ledger_json(self.handle))

    def route_voice_intent(self, transcript: str) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_route_voice_intent(self.handle, transcript.encode("utf-8"))
        )

    def voice_command(self, transcript: str, active_app_id: Optional[str] = None) -> Dict[str, Any]:
        app_bytes = active_app_id.encode("utf-8") if active_app_id is not None else None
        return self._consume_json(
            self.lib.sw_mobile_voice_command(
                self.handle, transcript.encode("utf-8"), app_bytes, None, None
            )
        )

    def build_or_edit_micro_app(
        self,
        prompt: str,
        target_app_id: Optional[str] = None,
        neural_bundle_json: Optional[str] = None,
    ) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_build_or_edit_micro_app(
                self.handle,
                prompt.encode("utf-8"),
                target_app_id.encode("utf-8") if target_app_id else None,
                neural_bundle_json.encode("utf-8") if neural_bundle_json else None,
                None,
                None,
            )
        )

    def dispatch_action(self, app_id: str, action_payload: Dict[str, Any]) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_dispatch_action(
                self.handle,
                app_id.encode("utf-8"),
                json.dumps(action_payload).encode("utf-8"),
            )
        )

    def get_micro_app(self, app_id: str) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_get_micro_app_json(self.handle, app_id.encode("utf-8"))
        )

    def jepa_suggest(self, transcript: str = "", active_app_id: Optional[str] = None, top_k: int = 4) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_jepa_suggest_next_steps(
                self.handle,
                transcript.encode("utf-8"),
                active_app_id.encode("utf-8") if active_app_id else None,
                top_k,
            )
        )

    def peripherals_authorize(self, grant: Dict[str, Any]) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_peripherals_authorize(
                self.handle, json.dumps(grant).encode("utf-8")
            )
        )

    def peripherals_authorize_command(
        self,
        app_id: str,
        command: Dict[str, Any],
        now_ms: int,
        is_foreground: bool = True,
        usb_vid: int = -1,
    ) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_peripherals_authorize_command(
                self.handle,
                app_id.encode("utf-8"),
                json.dumps(command).encode("utf-8"),
                now_ms,
                1 if is_foreground else 0,
                usb_vid,
            )
        )

    def peripherals_revoke(self, app_id: Optional[str] = None) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_peripherals_revoke(
                self.handle, app_id.encode("utf-8") if app_id else None
            )
        )

    def peripherals_audit(self) -> Dict[str, Any]:
        return self._consume_json(self.lib.sw_mobile_peripherals_audit_json(self.handle))

    def decode_ble(self, char_uuid: str, payload_hex: str) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_peripherals_decode_ble_json(
                char_uuid.encode("utf-8"), payload_hex.encode("utf-8")
            )
        )

    def decode_ndef(self, payload_hex: str) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_peripherals_decode_ndef_json(payload_hex.encode("utf-8"))
        )

    def recommend_peripherals(self, prompt: str) -> Dict[str, Any]:
        return self._consume_json(
            self.lib.sw_mobile_peripherals_recommend_json(prompt.encode("utf-8"))
        )

    def benchmark_peripherals(self, iterations: int = 100) -> Dict[str, Any]:
        return self._consume_json(self.lib.sw_mobile_peripherals_benchmark_json(iterations))

    def record_energy_snapshot(self, snapshot: Dict[str, Any]) -> Dict[str, Any]:
        if "sw_mobile_record_energy_snapshot" in self._missing_f8_symbols:
            raise PrereqMissingError(
                "MISSING_M4_FFI_SYMBOLS",
                "impl_milestone_pending",
                "sw_mobile_record_energy_snapshot not yet exported by libselfware_mobile.dylib",
            )
        return self._consume_json(
            self.lib.sw_mobile_record_energy_snapshot(
                self.handle, json.dumps(snapshot).encode("utf-8")
            )
        )

    def benchmark_model(self, request: Dict[str, Any]) -> Dict[str, Any]:
        if "sw_mobile_benchmark_model_json" in self._missing_f8_symbols:
            raise PrereqMissingError(
                "MISSING_M4_FFI_SYMBOLS",
                "impl_milestone_pending",
                "sw_mobile_benchmark_model_json not yet exported by libselfware_mobile.dylib",
            )
        return self._consume_json(
            self.lib.sw_mobile_benchmark_model_json(
                self.handle, json.dumps(request).encode("utf-8")
            )
        )


def temp_vault_context() -> tempfile.TemporaryDirectory:
    return tempfile.TemporaryDirectory(prefix="sw_e2e_vault_")


@dataclass
class TestSpec:
    test_id: str
    tier: int
    feature: str
    milestone: str
    target: str
    oracle_summary: str
    func: Any


TEST_REGISTRY: List[TestSpec] = []


def e2e_test(
    *,
    test_id: str,
    tier: int,
    feature: str,
    milestone: str,
    target: str,
    oracle_summary: str,
) -> Any:
    """Register an opaque-box E2E test function for both pytest and run_e2e_suite.py."""

    def decorator(fn: Any) -> Any:
        fn._e2e_spec = TestSpec(
            test_id=test_id,
            tier=tier,
            feature=feature,
            milestone=milestone,
            target=target,
            oracle_summary=oracle_summary,
            func=fn,
        )
        TEST_REGISTRY.append(fn._e2e_spec)
        return fn

    return decorator


def cached_xcodebuild_sim_test(udid: str) -> CmdResult:
    snap = get_env_snapshot()
    if not snap.xcodebuild_bin:
        raise PrereqMissingError("XCODEBUILD_MISSING", "external_hardware_or_env", "xcodebuild not found")
    ws = Path(snap.workspace_root)
    proj = ws / "mobile" / "ios" / "SelfwareSubstrateApp" / "SelfwareSubstrate.xcodeproj"
    if not proj.exists():
        raise PrereqMissingError("XCODEPROJ_MISSING", "external_hardware_or_env", f"Missing {proj}")
    return run_scrubbed_cmd(
        [
            snap.xcodebuild_bin,
            "test",
            "-project",
            str(proj),
            "-scheme",
            "SelfwareSubstrate",
            "-destination",
            f"id={udid}",
            "-only-testing:SelfwareSubstrateTests/SelfwareSubstrateSimulatorTests",
        ],
        cwd=proj.parent,
        timeout=300.0,
        cache_key=("xcodebuild_sim_test", udid),
    )


def require_live_seeker(snap: Optional[EnvironmentSnapshot] = None) -> Any:
    s = snap or get_env_snapshot()
    seeker = s.get_physical_seeker()
    if seeker is not None:
        return seeker
    unauth = [d for d in s.adb_devices if not d.is_emulator and d.state != "device"]
    if unauth:
        raise PrereqMissingError(
            "SEEKER_ADB_UNAUTHORIZED",
            "external_hardware_or_env",
            f"Physical Android device seen in ADB with state={unauth[0].state} (serial={unauth[0].serial}); authorize USB Debugging.",
        )
    if s.usb_seeker.detected_on_usb:
        raise PrereqMissingError(
            "SEEKER_USB_SEEN_ADB_NOT_AUTHORIZED",
            "external_hardware_or_env",
            f"Solana Seeker ({s.usb_seeker.serial or 'USB'}) visible in IOUSB ioreg, but not exposed in adb devices -l yet.",
        )
    raise PrereqMissingError(
        "SEEKER_ADB_NOT_ATTACHED",
        "external_hardware_or_env",
        "No physical Solana Seeker attached in adb devices -l (emulator-5554 is an emulator and does not substitute for Seeker).",
    )

