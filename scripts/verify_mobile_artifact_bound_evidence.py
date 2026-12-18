#!/usr/bin/env python3
"""Verify Mobile Substrate Repository Contracts & MS8 Artifact-Hash-Bound Evidence (`P1 #9`).

Enforces 1:1 correspondence between shipped mobile code, documentation, CI workflows,
and executed simulator/emulator/device receipts (`formal/MobileSubstrateP0P1SafetyInvariants.lean` `MS8`,
`AGENTS.md` Rules 3 & 4 — Measured, Honest Status, Fail-Closed):

  1. C99 & JNI ABI Surface Parity:
     - Byte-for-byte identity between `crates/selfware-mobile/include/selfware_mobile.h`
       and `mobile/ios/SelfwareSubstrate/Sources/CSelfwareMobile/include/c_selfware_mobile.h`.
     - Exact symbol-set and count parity (`146` `sw_mobile_*` C99 exports) against Rust
       `#[no_mangle] pub [unsafe] extern "C" fn sw_mobile_*` definitions in
       `crates/selfware-mobile/src/`.
     - Exact `JNIEXPORT ... JNICALL Java_design_selfware_substrate_bridge_SelfwareCoreJni_*`
       export count (`110` unique symbols) in
       `mobile/android/SelfwareSubstrate/app/src/main/cpp/selfware_jni.c`.
     - Exact correspondence with the C99 and JNI export counts documented in `mobile/README.md`
       (rejecting stale legacy counts).
  2. Native iOS Deployment Target (`>= 17.0`):
     - Verifies `iOS: "17.0"`, `IPHONEOS_DEPLOYMENT_TARGET: "17.0"`, and every target
       `deploymentTarget` in `mobile/ios/SelfwareSubstrateApp/project.yml` is `>= 17.0`.
     - Inspects `mobile/ios/SelfwareSubstrate/Package.swift` (`.iOS(.vN)`), reporting the
       exact `Package.swift` major version honestly and enforcing `N >= 17` whenever
       `require_package_swift_ios17=True` (`--require-package-swift-ios17`).
  3. Release Version Alignment (`0.9.22`):
     - Verifies `version = "0.9.22"` in root `Cargo.toml`, `MARKETING_VERSION: "0.9.22"` in
       `mobile/ios/SelfwareSubstrateApp/project.yml`, `versionName = "0.9.22"` in
       `mobile/android/SelfwareSubstrate/app/build.gradle.kts`, and `v0.9.22` in `mobile/README.md`.
  4. `MS8` Artifact-Bound Receipt Verification (`verify_receipt_bound_to_artifacts`):
     - Fails closed if any required `.apk`, `androidTest.apk`, `.ipa`, or `.xcframework`
       digest is missing, zero/placeholder, symlinked, empty on disk, or drifted from
       on-disk bytes, or if any BrowserStack / simulator / emulator / CI outcome != `"passed"`.

100% Python 3.9+ standard library only (`--without-pip` bare-venv safe, zero f-string backslashes).
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import pathlib
import re
import sys
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple, Union

SCHEMA_VERSION = "selfware.mobile_artifact_bound_evidence.v1"

EXPECTED_C99_SYMBOL_COUNT = 146
EXPECTED_JNI_SYMBOL_COUNT = 110
EXPECTED_RELEASE_VERSION = "0.9.22"
MIN_IOS_MAJOR_VERSION = 17

CANONICAL_FOUR_ARTIFACTS: Tuple[str, ...] = (
    "apk",
    "android_test_apk",
    "ipa",
    "xcframework",
)

DECISION_CERTIFIED_RELEASE = "certified_artifact_bound_release"
DECISION_VERIFIED_CI_SUBSET = "verified_ci_artifact_bound_subset"
DECISION_BLOCKED_MISSING_DIGEST = "blocked_missing_or_empty_digest"
DECISION_BLOCKED_HASH_MISMATCH = "blocked_artifact_hash_mismatch"
DECISION_BLOCKED_FAILED_SUITE = "blocked_failed_verification_suite"

VALID_RECEIPT_STATUSES: Tuple[str, ...] = (
    "passed",
    "failed",
    "unverified",
    "dry_run",
    "skipped",
)
_NON_EXECUTED_MODES: Tuple[str, ...] = (
    "dry_run",
    "dry-run",
    "simulated",
    "simulation",
    "mock",
    "preview",
    "unexecuted",
    "not_run",
    "skipped",
    "unverified",
)
_NM_DEFINED_GLOBAL_C99_RE = re.compile(
    r"^\s*[0-9a-fA-F]+\s+T\s+_?(sw_mobile_[a-z0-9_]+)\s*$",
    re.MULTILINE,
)

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
DEFAULT_REPO_ROOT = SCRIPT_DIR.parent

_ARTIFACT_KEY_ALIASES: Dict[str, str] = {
    "apk": "apk",
    ".apk": "apk",
    "app_apk": "apk",
    "staged_apk": "apk",
    "android_apk": "apk",
    "android_test_apk": "android_test_apk",
    "androidtest.apk": "android_test_apk",
    "android_test": "android_test_apk",
    "test_apk": "android_test_apk",
    "staged_android_test_apk": "android_test_apk",
    "ipa": "ipa",
    ".ipa": "ipa",
    "ios_ipa": "ipa",
    "staged_ipa": "ipa",
    "xcframework": "xcframework",
    ".xcframework": "xcframework",
    "selfwarecore.xcframework": "xcframework",
    "ios_xcframework": "xcframework",
    "staged_xcframework": "xcframework",
}

_SHA256_HEX_RE = re.compile(r"^[0-9a-fA-F]{64}$")
_ZERO_SHA256 = "0" * 64
_PLACEHOLDER_PREFIXES: Tuple[str, ...] = (
    "placeholder",
    "todo",
    "tbd",
    "none",
    "null",
    "unmeasured",
    "pending",
    "fake",
    "mock",
)

_C99_FUNC_DECL_RE = re.compile(r"\b(sw_mobile_[a-z0-9_]+)\s*\(")
_RUST_NO_MANGLE_FFI_RE = re.compile(
    r"#\[(?:unsafe\s*\(\s*no_mangle\s*\)|no_mangle)\](?:\s*#\[[^\]]*\])*\s*pub\s+(?:unsafe\s+)?extern\s+\"C\"\s+fn\s+(sw_mobile_[a-z0-9_]+)\b"
)
_RUST_ANY_EXTERN_C_RE = re.compile(
    r"pub\s+(?:unsafe\s+)?extern\s+\"C\"\s+fn\s+(sw_mobile_[a-z0-9_]+)\b"
)
_JNI_EXPORT_RE = re.compile(
    r"JNIEXPORT\s+[^;{]*?\bJNICALL\s+(Java_design_selfware_substrate_bridge_SelfwareCoreJni_[A-Za-z0-9_]+)\b",
    re.DOTALL,
)

_README_C99_COUNT_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"`?(\d+)`?-symbol\s+C99\s+ABI", re.IGNORECASE),
    re.compile(r"C99\s+ABI\s*\(\s*`?(\d+)`?\s+exports", re.IGNORECASE),
    re.compile(r"`(\d+)`\s+C99\s+exports", re.IGNORECASE),
)
_README_JNI_COUNT_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"JNI\s*\(\s*`?(\d+)`?\s+exports\)", re.IGNORECASE),
    re.compile(r"`?(\d+)`?\s+`?JNIEXPORT`?", re.IGNORECASE),
    re.compile(r"`?(\d+)`?-symbol\s+`?libselfware_mobile_jni\.so`?", re.IGNORECASE),
    re.compile(r"`(\d+)`\s+JNI\s+exports", re.IGNORECASE),
)
_README_STALE_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("stale_ios_16_target", re.compile(r"\biOS\s+16\+", re.IGNORECASE)),
    ("stale_v0_10_0_claim", re.compile(r"\bv0\.10\.0\b", re.IGNORECASE)),
)


def utc_now_iso() -> str:
    return dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def strip_c_and_rust_comments(source: str) -> str:
    """Strip C/Rust `/* ... */` block comments and `// ...` line comments outside string literals."""
    out: List[str] = []
    n = len(source)
    i = 0
    in_str = False
    str_quote = ""
    while i < n:
        ch = source[i]
        if in_str:
            out.append(ch)
            if ch == "\\" and i + 1 < n:
                out.append(source[i + 1])
                i += 2
                continue
            if ch == str_quote:
                in_str = False
            i += 1
            continue
        if ch in ('"', "'"):
            # Avoid treating Rust lifetime `'a` or `'static` as a character literal
            if ch == "'":
                if i + 2 < n and source[i + 2] == "'":
                    out.append(source[i : i + 3])
                    i += 3
                    continue
                if i + 1 < n and source[i + 1] == "\\":
                    in_str = True
                    str_quote = "'"
                    out.append(ch)
                    i += 1
                    continue
                out.append(ch)
                i += 1
                continue
            in_str = True
            str_quote = ch
            out.append(ch)
            i += 1
            continue
        if ch == "/" and i + 1 < n and source[i + 1] == "*":
            end = source.find("*/", i + 2)
            if end == -1:
                break
            out.append(" ")
            i = end + 2
            continue
        if ch == "/" and i + 1 < n and source[i + 1] == "/":
            nl = source.find("\n", i + 2)
            if nl == -1:
                break
            out.append("\n")
            i = nl + 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def extract_c99_header_symbols(header_text: str) -> List[str]:
    cleaned = strip_c_and_rust_comments(header_text)
    return _C99_FUNC_DECL_RE.findall(cleaned)


def extract_rust_ffi_exports(rust_src_dir: pathlib.Path) -> Tuple[List[str], List[str]]:
    """Return `(no_mangle_exports, all_extern_c_sw_mobile_fns)` across `crates/selfware-mobile/src`."""
    no_mangle_syms: List[str] = []
    all_extern_syms: List[str] = []
    if not rust_src_dir.is_dir():
        return no_mangle_syms, all_extern_syms
    for rs_path in sorted(rust_src_dir.rglob("*.rs")):
        cleaned = strip_c_and_rust_comments(rs_path.read_text(encoding="utf-8"))
        no_mangle_syms.extend(_RUST_NO_MANGLE_FFI_RE.findall(cleaned))
        all_extern_syms.extend(_RUST_ANY_EXTERN_C_RE.findall(cleaned))
    return no_mangle_syms, all_extern_syms


def extract_jni_exports(jni_c_text: str) -> List[str]:
    cleaned = strip_c_and_rust_comments(jni_c_text)
    return _JNI_EXPORT_RE.findall(cleaned)


def extract_readme_documented_counts(readme_text: str) -> Dict[str, Any]:
    c99_counts: List[int] = []
    for pat in _README_C99_COUNT_PATTERNS:
        for match in pat.finditer(readme_text):
            c99_counts.append(int(match.group(1)))

    jni_counts: List[int] = []
    for pat in _README_JNI_COUNT_PATTERNS:
        for match in pat.finditer(readme_text):
            jni_counts.append(int(match.group(1)))

    stale_hits: List[str] = []
    for label, pat in _README_STALE_PATTERNS:
        if pat.search(readme_text):
            stale_hits.append(label)

    versions_found = sorted(set(re.findall(r"\bv(0\.\d+\.\d+)\b", readme_text)))
    ios_targets_found = sorted(set(re.findall(r"\biOS\s+(\d+(?:\.\d+)?)\+", readme_text)))

    return {
        "documented_c99_counts": c99_counts,
        "documented_jni_counts": jni_counts,
        "versions_found": versions_found,
        "ios_targets_found": ios_targets_found,
        "stale_claims": stale_hits,
    }


def _find_duplicates(items: Sequence[str]) -> List[str]:
    seen: Set[str] = set()
    dups: Set[str] = set()
    for item in items:
        if item in seen:
            dups.add(item)
        seen.add(item)
    return sorted(dups)


def verify_abi_and_readme_parity(
    repo_root: pathlib.Path,
    *,
    expected_c99_count: Optional[int] = EXPECTED_C99_SYMBOL_COUNT,
    expected_jni_count: Optional[int] = EXPECTED_JNI_SYMBOL_COUNT,
) -> Dict[str, Any]:
    """Verify 1:1 parity across C99 headers, Rust `#[no_mangle]` exports, `selfware_jni.c`, and `mobile/README.md`."""
    crate_header_path = repo_root / "crates" / "selfware-mobile" / "include" / "selfware_mobile.h"
    ios_header_path = (
        repo_root
        / "mobile"
        / "ios"
        / "SelfwareSubstrate"
        / "Sources"
        / "CSelfwareMobile"
        / "include"
        / "c_selfware_mobile.h"
    )
    rust_src_dir = repo_root / "crates" / "selfware-mobile" / "src"
    jni_c_path = (
        repo_root
        / "mobile"
        / "android"
        / "SelfwareSubstrate"
        / "app"
        / "src"
        / "main"
        / "cpp"
        / "selfware_jni.c"
    )
    readme_path = repo_root / "mobile" / "README.md"

    errors: List[str] = []
    for req_path in (crate_header_path, ios_header_path, jni_c_path, readme_path):
        if not req_path.is_file():
            errors.append(f"missing_required_file:{req_path}")
    if not rust_src_dir.is_dir():
        errors.append(f"missing_required_dir:{rust_src_dir}")
    if errors:
        return {"ok": False, "errors": errors}

    crate_bytes = crate_header_path.read_bytes()
    ios_bytes = ios_header_path.read_bytes()
    crate_sha = hashlib.sha256(crate_bytes).hexdigest()
    ios_sha = hashlib.sha256(ios_bytes).hexdigest()
    headers_byte_identical = crate_bytes == ios_bytes
    if not headers_byte_identical:
        errors.append("c99_header_byte_mismatch_between_crate_and_ios_bridge")

    crate_syms = extract_c99_header_symbols(crate_bytes.decode("utf-8"))
    ios_syms = extract_c99_header_symbols(ios_bytes.decode("utf-8"))
    rust_no_mangle, rust_all_extern = extract_rust_ffi_exports(rust_src_dir)
    jni_syms = extract_jni_exports(jni_c_path.read_text(encoding="utf-8"))
    readme_meta = extract_readme_documented_counts(readme_path.read_text(encoding="utf-8"))

    crate_dups = _find_duplicates(crate_syms)
    rust_dups = _find_duplicates(rust_no_mangle)
    jni_dups = _find_duplicates(jni_syms)
    if crate_dups:
        errors.append(f"duplicate_c99_header_declarations:{','.join(crate_dups)}")
    if rust_dups:
        errors.append(f"duplicate_rust_ffi_exports:{','.join(rust_dups)}")
    if jni_dups:
        errors.append(f"duplicate_jni_exports:{','.join(jni_dups)}")

    unmangled = sorted(set(rust_all_extern) - set(rust_no_mangle))
    if unmangled:
        errors.append(f"rust_extern_c_missing_no_mangle:{','.join(unmangled)}")

    crate_set = set(crate_syms)
    ios_set = set(ios_syms)
    rust_set = set(rust_no_mangle)

    missing_in_rust = sorted(crate_set - rust_set)
    extra_in_rust = sorted(rust_set - crate_set)
    header_sym_diff = sorted(crate_set ^ ios_set)
    if missing_in_rust:
        errors.append(f"c99_symbols_missing_in_rust:{','.join(missing_in_rust)}")
    if extra_in_rust:
        errors.append(f"rust_symbols_missing_in_c99_header:{','.join(extra_in_rust)}")
    if header_sym_diff:
        errors.append(f"ios_c_header_symbol_drift:{','.join(header_sym_diff)}")

    c99_count = len(crate_set)
    jni_count = len(set(jni_syms))

    if expected_c99_count is not None and c99_count != expected_c99_count:
        errors.append(f"c99_symbol_count_mismatch:got={c99_count},expected={expected_c99_count}")
    if expected_jni_count is not None and jni_count != expected_jni_count:
        errors.append(f"jni_symbol_count_mismatch:got={jni_count},expected={expected_jni_count}")

    doc_c99 = readme_meta["documented_c99_counts"]
    doc_jni = readme_meta["documented_jni_counts"]
    if not doc_c99:
        errors.append("readme_missing_documented_c99_symbol_count")
    elif any(val != c99_count for val in doc_c99):
        errors.append(f"readme_c99_count_mismatch:documented={doc_c99},measured={c99_count}")

    if not doc_jni:
        errors.append("readme_missing_documented_jni_symbol_count")
    elif any(val != jni_count for val in doc_jni):
        errors.append(f"readme_jni_count_mismatch:documented={doc_jni},measured={jni_count}")

    if readme_meta["stale_claims"]:
        errors.append(f"readme_contains_stale_claims:{','.join(readme_meta['stale_claims'])}")

    return {
        "ok": len(errors) == 0,
        "headers_byte_identical": headers_byte_identical,
        "crate_header_sha256": crate_sha,
        "ios_header_sha256": ios_sha,
        "c99_header_symbol_count": c99_count,
        "rust_ffi_symbol_count": len(rust_set),
        "jni_export_count": jni_count,
        "readme_documented_c99_counts": doc_c99,
        "readme_documented_jni_counts": doc_jni,
        "missing_in_rust": missing_in_rust,
        "extra_in_rust": extra_in_rust,
        "errors": errors,
    }


def verify_nm_c99_symbol_exports(
    repo_root: pathlib.Path,
    nm_output_text: str,
    *,
    label: str = "binary",
    expected_c99_count: int = EXPECTED_C99_SYMBOL_COUNT,
) -> Dict[str, Any]:
    """Verify `nm -gU` / `nm -D --defined-only` output exports all 146 declared `sw_mobile_*` C99 symbols."""
    crate_header_path = repo_root / "crates" / "selfware-mobile" / "include" / "selfware_mobile.h"
    if not crate_header_path.is_file():
        return {
            "ok": False,
            "label": label,
            "errors": [f"missing_required_file:{crate_header_path}"],
        }
    declared_list = extract_c99_header_symbols(crate_header_path.read_text(encoding="utf-8"))
    declared_set = set(declared_list)
    exported_matches = _NM_DEFINED_GLOBAL_C99_RE.findall(nm_output_text)
    exported_set = set(exported_matches)

    missing_symbols = sorted(declared_set - exported_set)
    undeclared_symbols = sorted(exported_set - declared_set)
    errors: List[str] = []
    if len(declared_set) != expected_c99_count:
        errors.append(
            f"declared_header_c99_count_mismatch:got={len(declared_set)},expected={expected_c99_count}"
        )
    if missing_symbols:
        joined_missing = ",".join(missing_symbols)
        errors.append(f"{label}_missing_exported_c99_symbols:{joined_missing}")
    if undeclared_symbols:
        joined_extra = ",".join(undeclared_symbols)
        errors.append(f"{label}_undeclared_exported_c99_symbols:{joined_extra}")
    if len(exported_set) != expected_c99_count:
        errors.append(
            f"{label}_exported_c99_count_mismatch:got={len(exported_set)},expected={expected_c99_count}"
        )

    return {
        "ok": len(errors) == 0,
        "label": label,
        "expected_c99_symbol_count": expected_c99_count,
        "declared_c99_symbol_count": len(declared_set),
        "exported_c99_symbol_count": len(exported_set),
        "missing_symbols": missing_symbols,
        "undeclared_symbols": undeclared_symbols,
        "errors": errors,
    }


def _parse_major_minor(ver_str: str) -> Tuple[int, int]:
    parts = ver_str.strip().split(".")
    major = int(parts[0])
    minor = int(parts[1]) if len(parts) > 1 and parts[1].isdigit() else 0
    return major, minor


def verify_ios_deployment_targets(
    repo_root: pathlib.Path,
    *,
    min_ios_major: int = MIN_IOS_MAJOR_VERSION,
    require_package_swift_ios17: bool = False,
) -> Dict[str, Any]:
    """Verify native iOS deployment target `>= 17.0` in `project.yml` and inspect `Package.swift` honestly."""
    project_yml_path = repo_root / "mobile" / "ios" / "SelfwareSubstrateApp" / "project.yml"
    package_swift_path = repo_root / "mobile" / "ios" / "SelfwareSubstrate" / "Package.swift"

    errors: List[str] = []
    if not project_yml_path.is_file():
        errors.append(f"missing_project_yml:{project_yml_path}")
    if not package_swift_path.is_file():
        errors.append(f"missing_package_swift:{package_swift_path}")
    if errors:
        return {"ok": False, "errors": errors}

    yml_text = project_yml_path.read_text(encoding="utf-8")
    pkg_text = strip_c_and_rust_comments(package_swift_path.read_text(encoding="utf-8"))

    options_ios = re.findall(r'^\s*iOS:\s*"?(\d+(?:\.\d+)?)"?\s*$', yml_text, re.MULTILINE)
    build_setting_ios = re.findall(
        r'^\s*IPHONEOS_DEPLOYMENT_TARGET:\s*"?(\d+(?:\.\d+)?)"?\s*$',
        yml_text,
        re.MULTILINE,
    )
    target_deployments = re.findall(
        r'^\s*deploymentTarget:\s*"?(\d+(?:\.\d+)?)"?\s*$',
        yml_text,
        re.MULTILINE,
    )

    if not options_ios:
        errors.append("project_yml_missing_options_deploymentTarget_iOS")
    if not build_setting_ios:
        errors.append("project_yml_missing_IPHONEOS_DEPLOYMENT_TARGET")
    if not target_deployments:
        errors.append("project_yml_missing_target_deploymentTarget")

    for label, values in (
        ("options.iOS", options_ios),
        ("IPHONEOS_DEPLOYMENT_TARGET", build_setting_ios),
        ("target.deploymentTarget", target_deployments),
    ):
        for val in values:
            major, _ = _parse_major_minor(val)
            if major < min_ios_major:
                errors.append(f"project_yml_{label}_below_{min_ios_major}:{val}")

    pkg_matches = re.findall(r"\.iOS\(\s*\.v(\d+)\s*\)", pkg_text)
    package_swift_major: Optional[int] = None
    if not pkg_matches:
        errors.append("package_swift_missing_ios_platform_declaration")
    else:
        majors = [int(m) for m in pkg_matches]
        package_swift_major = min(majors)
        if package_swift_major < 16:
            errors.append(f"package_swift_ios_below_16:{package_swift_major}")
        if require_package_swift_ios17 and package_swift_major < min_ios_major:
            errors.append(f"package_swift_ios_below_{min_ios_major}:v{package_swift_major}")

    pkg_ge_min = (package_swift_major is not None) and (package_swift_major >= min_ios_major)
    if package_swift_major is None:
        pkg_status = "missing"
    elif pkg_ge_min:
        pkg_status = f"aligned_v{package_swift_major}"
    else:
        pkg_status = f"legacy_v{package_swift_major}_reported_honestly"

    return {
        "ok": len(errors) == 0,
        "min_ios_major_required": min_ios_major,
        "require_package_swift_ios17": require_package_swift_ios17,
        "project_yml_options_ios": options_ios,
        "project_yml_iphoneos_deployment_target": build_setting_ios,
        "project_yml_target_deployment_targets": target_deployments,
        "package_swift_ios_major": package_swift_major,
        "package_swift_ios_ge_17": pkg_ge_min,
        "package_swift_alignment_status": pkg_status,
        "errors": errors,
    }


def _extract_cargo_root_version(cargo_toml_text: str) -> Optional[str]:
    in_pkg = False
    for raw_line in cargo_toml_text.splitlines():
        line = raw_line.split("#", 1)[0].strip()
        if not line:
            continue
        if line.startswith("[") and line.endswith("]"):
            sec = line[1:-1].strip()
            in_pkg = sec in ("package", "workspace.package")
            continue
        if in_pkg:
            m = re.match(r'^version\s*=\s*"([^"]+)"\s*$', line)
            if m:
                return m.group(1)
    return None


def _expected_android_version_code(version_str: str) -> Optional[int]:
    m = re.match(r"^(\d+)\.(\d+)\.(\d+)(?:[-+].*)?$", version_str.strip())
    if not m:
        return None
    major = int(m.group(1))
    minor = int(m.group(2))
    patch = int(m.group(3))
    return major * 10000 + minor * 100 + patch


def verify_version_alignment(
    repo_root: pathlib.Path,
    *,
    expected_version: str = EXPECTED_RELEASE_VERSION,
) -> Dict[str, Any]:
    """Verify `0.9.22` release version alignment across `Cargo.toml`, `crates/selfware-mobile/Cargo.toml`, `project.yml`, `build.gradle.kts`, and `mobile/README.md`."""
    cargo_path = repo_root / "Cargo.toml"
    mobile_cargo_path = repo_root / "crates" / "selfware-mobile" / "Cargo.toml"
    web_cargo_path = repo_root / "crates" / "selfware-web" / "Cargo.toml"
    project_yml_path = repo_root / "mobile" / "ios" / "SelfwareSubstrateApp" / "project.yml"
    gradle_path = repo_root / "mobile" / "android" / "SelfwareSubstrate" / "app" / "build.gradle.kts"
    readme_path = repo_root / "mobile" / "README.md"

    errors: List[str] = []
    for req in (cargo_path, mobile_cargo_path, project_yml_path, gradle_path, readme_path):
        if not req.is_file():
            errors.append(f"missing_required_file:{req}")
    if errors:
        return {"ok": False, "errors": errors}

    expected_code = _expected_android_version_code(expected_version)
    if expected_code is None:
        errors.append(f"invalid_expected_semver:{expected_version}")

    cargo_ver = _extract_cargo_root_version(cargo_path.read_text(encoding="utf-8"))
    if cargo_ver != expected_version:
        errors.append(f"cargo_toml_version_mismatch:got={cargo_ver},expected={expected_version}")

    mobile_cargo_ver = _extract_cargo_root_version(mobile_cargo_path.read_text(encoding="utf-8"))
    if mobile_cargo_ver != expected_version:
        errors.append(
            f"mobile_cargo_toml_version_mismatch:got={mobile_cargo_ver},expected={expected_version}"
        )

    if web_cargo_path.is_file():
        web_cargo_ver = _extract_cargo_root_version(web_cargo_path.read_text(encoding="utf-8"))
        if web_cargo_ver != expected_version:
            errors.append(
                f"web_cargo_toml_version_mismatch:got={web_cargo_ver},expected={expected_version}"
            )

    yml_text = project_yml_path.read_text(encoding="utf-8")
    mkt_versions = re.findall(r'^\s*MARKETING_VERSION:\s*"?([^"\s]+)"?\s*$', yml_text, re.MULTILINE)
    if not mkt_versions:
        errors.append("project_yml_missing_MARKETING_VERSION")
    elif any(v != expected_version for v in mkt_versions):
        errors.append(f"project_yml_MARKETING_VERSION_mismatch:got={mkt_versions},expected={expected_version}")

    g_text = gradle_path.read_text(encoding="utf-8")
    gradle_ver: Optional[str] = None
    gm = re.search(r'^\s*versionName\s*=\s*"([^"]+)"\s*$', g_text, re.MULTILINE)
    if not gm:
        errors.append("android_gradle_missing_versionName")
    else:
        gradle_ver = gm.group(1)
        if gradle_ver != expected_version:
            errors.append(
                f"android_gradle_versionName_mismatch:got={gradle_ver},expected={expected_version}"
            )

    gradle_code: Optional[int] = None
    cm = re.search(r"^\s*versionCode\s*=\s*(\d+)\s*$", g_text, re.MULTILINE)
    if not cm:
        errors.append("android_gradle_missing_versionCode")
    else:
        gradle_code = int(cm.group(1))
        if expected_code is not None and gradle_code != expected_code:
            errors.append(
                f"android_gradle_versionCode_mismatch:got={gradle_code},expected={expected_code}"
            )

    readme_text = readme_path.read_text(encoding="utf-8")
    readme_meta = extract_readme_documented_counts(readme_text)
    if expected_version not in readme_meta["versions_found"] and (
        f'"{expected_version}"' not in readme_text
    ):
        errors.append(f"mobile_readme_missing_version:{expected_version}")
    other_versions = [v for v in readme_meta["versions_found"] if v != expected_version]
    if other_versions:
        errors.append(f"mobile_readme_conflicting_versions:{','.join(other_versions)}")

    return {
        "ok": len(errors) == 0,
        "expected_version": expected_version,
        "expected_version_code": expected_code,
        "cargo_toml_version": cargo_ver,
        "mobile_cargo_toml_version": mobile_cargo_ver,
        "project_yml_marketing_versions": mkt_versions,
        "android_gradle_version_name": gradle_ver,
        "android_gradle_version_code": gradle_code,
        "mobile_readme_versions": readme_meta["versions_found"],
        "errors": errors,
    }


def normalize_artifact_key(raw_key: str) -> str:
    lowered = str(raw_key).strip().lower()
    if lowered in _ARTIFACT_KEY_ALIASES:
        return _ARTIFACT_KEY_ALIASES[lowered]
    if lowered.endswith("-androidtest.apk") or lowered.endswith("androidtest.apk"):
        return "android_test_apk"
    if lowered.endswith(".apk"):
        return "apk"
    if lowered.endswith(".ipa"):
        return "ipa"
    if lowered.endswith(".xcframework"):
        return "xcframework"
    return lowered


def is_valid_nonzero_sha256(value: Any) -> bool:
    """Return True iff `value` is a canonical non-zero, non-placeholder 64-char hex SHA-256."""
    if not isinstance(value, str):
        return False
    s = value.strip().lower()
    if not s or s == _ZERO_SHA256:
        return False
    if any(s.startswith(pref) for pref in _PLACEHOLDER_PREFIXES):
        return False
    return bool(_SHA256_HEX_RE.match(s))


def _sha256_regular_file(path: pathlib.Path) -> Tuple[str, int]:
    if path.is_symlink():
        raise ValueError(f"symlink_rejected:{path}")
    if not path.is_file():
        raise ValueError(f"not_a_regular_file:{path}")
    h = hashlib.sha256()
    total = 0
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(1024 * 1024)
            if not chunk:
                break
            total += len(chunk)
            h.update(chunk)
    if total <= 0:
        raise ValueError(f"empty_zero_byte_artifact:{path}")
    return h.hexdigest(), total


def compute_artifact_sha256(path: Union[str, os.PathLike[str]]) -> str:
    """Compute fail-closed SHA-256 for a regular artifact file (`.apk`/`.ipa`) or bundle dir (`.xcframework`)."""
    p = pathlib.Path(path)
    if p.is_symlink():
        raise ValueError(f"symlink_artifact_rejected:{p}")
    if not p.exists():
        raise ValueError(f"missing_artifact_on_disk:{p}")
    if p.is_file():
        digest, _ = _sha256_regular_file(p)
        return digest
    if p.is_dir():
        entries: List[Tuple[str, str, int]] = []
        for root_str, dirnames, filenames in os.walk(p, followlinks=False):
            dirnames.sort()
            filenames.sort()
            cur_root = pathlib.Path(root_str)
            for dname in dirnames:
                dp = cur_root / dname
                if dp.is_symlink():
                    raise ValueError(f"symlink_dir_inside_bundle_rejected:{dp}")
            for fname in filenames:
                fp = cur_root / fname
                if fp.is_symlink():
                    raise ValueError(f"symlink_file_inside_bundle_rejected:{fp}")
                rel_posix = fp.relative_to(p).as_posix()
                f_sha, f_len = _sha256_regular_file(fp)
                entries.append((rel_posix, f_sha, f_len))
        if not entries:
            raise ValueError(f"empty_directory_bundle_artifact:{p}")
        entries.sort(key=lambda item: item[0])
        bundle_hash = hashlib.sha256()
        bundle_hash.update(b"SELFWARE_DIR_BUNDLE_SHA256_V1\x00")
        for rel_posix, f_sha, f_len in entries:
            rec = "\x00".join((rel_posix, str(f_len), f_sha)) + "\n"
            bundle_hash.update(rec.encode("utf-8"))
        return bundle_hash.hexdigest()
    raise ValueError(f"unsupported_artifact_file_type:{p}")


def _extract_receipt_artifact_digests(receipt_dict: Mapping[str, Any]) -> Dict[str, Any]:
    out: Dict[str, Any] = {}

    for container_key in ("artifacts", "artifact_sha256", "artifact_digests"):
        container = receipt_dict.get(container_key)
        if isinstance(container, Mapping):
            for raw_k, val in container.items():
                norm_k = normalize_artifact_key(str(raw_k))
                if isinstance(val, Mapping):
                    out[norm_k] = val.get("sha256")
                else:
                    out[norm_k] = val

    top_level_map = {
        "apk": ("apk_sha256", "receipt_apk_sha256", "receiptApkSha256"),
        "android_test_apk": (
            "android_test_apk_sha256",
            "receipt_android_test_apk_sha256",
            "receiptAndroidTestApkSha256",
        ),
        "ipa": ("ipa_sha256", "receipt_ipa_sha256", "receiptIpaSha256"),
        "xcframework": (
            "xcframework_sha256",
            "receipt_xcframework_sha256",
            "receiptXcframeworkSha256",
        ),
    }
    for norm_k, aliases in top_level_map.items():
        if norm_k in out:
            continue
        for alias in aliases:
            if alias in receipt_dict:
                out[norm_k] = receipt_dict[alias]
                break

    return out


def _is_passed_value(val: Any) -> bool:
    if isinstance(val, bool):
        return val is True
    if isinstance(val, str):
        return val.strip().lower() == "passed"
    return False


def _as_strict_int(val: Any) -> Optional[int]:
    if isinstance(val, bool) or not isinstance(val, int):
        return None
    return val


def _assertions_all_passed(assertions_obj: Any) -> Tuple[bool, List[str]]:
    """Validate structured assertion outcomes (`dict` or `list`) fail-closed."""
    reasons: List[str] = []
    if isinstance(assertions_obj, Mapping):
        if len(assertions_obj) == 0:
            return False, ["empty_assertions_mapping"]
        for name, outcome in assertions_obj.items():
            if isinstance(outcome, Mapping):
                raw = outcome.get("passed", outcome.get("status", outcome.get("outcome")))
            else:
                raw = outcome
            if not _is_passed_value(raw):
                reasons.append(f"assertion_{name}={raw!r}")
        return len(reasons) == 0, reasons
    if isinstance(assertions_obj, Sequence) and not isinstance(assertions_obj, (str, bytes)):
        if len(assertions_obj) == 0:
            return False, ["empty_assertions_list"]
        for idx, item in enumerate(assertions_obj):
            if isinstance(item, Mapping):
                raw = item.get("passed", item.get("status", item.get("outcome")))
            else:
                raw = item
            if not _is_passed_value(raw):
                reasons.append(f"assertions[{idx}]={raw!r}")
        return len(reasons) == 0, reasons
    return False, [f"invalid_assertions_container:{type(assertions_obj).__name__}"]


def derive_session_receipt_status(
    *,
    exit_code: Optional[int],
    passed_tests: int = 0,
    failed_tests: int = 0,
    skipped_tests: int = 0,
    dry_run: bool = False,
    skipped: bool = False,
    simulated: bool = False,
    executed: bool = True,
    log_present: bool = True,
    artifacts_verified: bool = True,
    assertions: Optional[Any] = None,
) -> Dict[str, Any]:
    """Derive an honest receipt status (`passed`, `failed`, `unverified`, `dry_run`, `skipped`) strictly from actual execution outcomes (`AGENTS.md` Rule 3).

    Never emits `"status": "VERIFIED"` or `"passed": True` for dry-run, skipped, simulated,
    unexecuted, missing-log, unverified-artifact, or partially failing sessions.
    """
    reasons: List[str] = []
    ec_int = _as_strict_int(exit_code) if exit_code is not None else None
    p_int = _as_strict_int(passed_tests)
    f_int = _as_strict_int(failed_tests)
    s_int = _as_strict_int(skipped_tests)

    assertion_failed = False
    assertion_checked = False
    if assertions is not None:
        assertion_checked = True
        a_ok, a_reasons = _assertions_all_passed(assertions)
        if not a_ok:
            assertion_failed = True
            reasons.extend(a_reasons)

    has_hard_failure = False
    if exit_code is not None and (ec_int is None or ec_int != 0):
        has_hard_failure = True
        reasons.append(f"nonzero_exit_code:{exit_code!r}")
    if f_int is None or f_int > 0 or f_int < 0:
        has_hard_failure = True
        reasons.append(f"failed_tests:{failed_tests!r}")
    if assertion_failed:
        has_hard_failure = True

    if has_hard_failure:
        status = "failed"
    elif dry_run:
        status = "dry_run"
        reasons.append("dry_run_session_not_executed")
    elif skipped or (s_int is not None and s_int > 0):
        status = "skipped"
        reasons.append(f"skipped_session_or_tests:skipped_tests={skipped_tests!r}")
    elif not executed or exit_code is None:
        status = "unverified"
        reasons.append("session_not_executed")
    elif simulated:
        status = "unverified"
        reasons.append("simulated_session_not_hardware_or_live_verified")
    elif not log_present:
        status = "unverified"
        reasons.append("missing_session_execution_log")
    elif not artifacts_verified:
        status = "unverified"
        reasons.append("missing_or_unverified_artifact_sha256")
    elif p_int is None or p_int <= 0:
        status = "unverified"
        reasons.append(f"no_executed_passing_assertions:passed_tests={passed_tests!r}")
    else:
        status = "passed"

    is_verified = status == "passed"
    return {
        "status": status,
        "verified": is_verified,
        "all_assertions_passed": is_verified and (not assertion_checked or not assertion_failed),
        "exit_code": ec_int,
        "passed_tests": p_int if (is_verified and p_int is not None) else (p_int or 0),
        "failed_tests": f_int if f_int is not None else 0,
        "skipped_tests": s_int if s_int is not None else 0,
        "reasons": reasons,
    }


def _check_execution_mapping_honesty(
    entry: Mapping[str, Any],
    prefix: str,
    checked: Dict[str, Any],
    failures: List[str],
) -> None:
    """Reject dry-run, skipped, simulated, unexecuted, missing-log, or partially failing session/receipt fields."""
    for false_required_flag in (
        "dry_run",
        "dryRun",
        "simulated",
        "unexecuted",
        "is_local_preview",
        "isLocalPreview",
        "log_missing",
        "logMissing",
    ):
        if false_required_flag in entry:
            flag_val = entry[false_required_flag]
            checked[f"{prefix}{false_required_flag}"] = flag_val
            if flag_val is not False:
                failures.append(f"{prefix}{false_required_flag}={flag_val!r}")

    for true_required_flag in ("executed", "verified", "session_log_present", "log_present"):
        if true_required_flag in entry:
            flag_val = entry[true_required_flag]
            checked[f"{prefix}{true_required_flag}"] = flag_val
            if not (isinstance(flag_val, bool) and flag_val is True):
                failures.append(f"{prefix}{true_required_flag}={flag_val!r}")

    for mode_key in ("execution_mode", "mode"):
        if mode_key in entry and entry[mode_key] is not None:
            mode_val = str(entry[mode_key]).strip().lower()
            checked[f"{prefix}{mode_key}"] = entry[mode_key]
            if mode_val in _NON_EXECUTED_MODES:
                failures.append(f"{prefix}{mode_key}={entry[mode_key]!r}")

    if "exit_code" in entry:
        ec_val = entry["exit_code"]
        checked[f"{prefix}exit_code"] = ec_val
        ec_int = _as_strict_int(ec_val)
        if ec_int is None or ec_int != 0:
            failures.append(f"{prefix}exit_code={ec_val!r}")

    for zero_count_key in ("failed", "failed_tests", "failures", "errors", "skipped", "skipped_tests"):
        if zero_count_key in entry:
            cnt_val = entry[zero_count_key]
            checked[f"{prefix}{zero_count_key}"] = cnt_val
            cnt_int = _as_strict_int(cnt_val)
            if cnt_int is None or cnt_int != 0:
                failures.append(f"{prefix}{zero_count_key}={cnt_val!r}")

    for pos_count_key in ("passed_tests", "executed_tests"):
        if pos_count_key in entry:
            pos_val = entry[pos_count_key]
            checked[f"{prefix}{pos_count_key}"] = pos_val
            pos_int = _as_strict_int(pos_val)
            if pos_int is None or pos_int <= 0:
                failures.append(f"{prefix}{pos_count_key}={pos_val!r}")

    if "passed" in entry and not isinstance(entry["passed"], bool):
        p_val = entry["passed"]
        checked[f"{prefix}passed"] = p_val
        p_int = _as_strict_int(p_val)
        if p_int is None or p_int <= 0:
            failures.append(f"{prefix}passed={p_val!r}")

    if "session_log" in entry:
        slog = entry["session_log"]
        checked[f"{prefix}session_log_nonempty"] = bool(isinstance(slog, str) and slog.strip())
        if not isinstance(slog, str) or not slog.strip():
            failures.append(f"{prefix}session_log_empty_or_missing")

    for assert_key in ("assertions", "assertion_outcomes"):
        if assert_key in entry:
            a_ok, a_reasons = _assertions_all_passed(entry[assert_key])
            checked[f"{prefix}{assert_key}"] = a_ok
            if not a_ok:
                for reason in a_reasons:
                    failures.append(f"{prefix}{reason}")


def _evaluate_receipt_outcomes(receipt_dict: Mapping[str, Any]) -> Tuple[bool, List[str], Dict[str, Any]]:
    """Evaluate all BrowserStack / simulator / emulator / CI outcomes in `receipt_dict` fail-closed."""
    checked: Dict[str, Any] = {}
    failures: List[str] = []

    _check_execution_mapping_honesty(receipt_dict, "", checked, failures)

    bool_keys = (
        "android_tests_passed",
        "ios_tests_passed",
        "ci_parity_suite_passed",
        "ci_parity_passed",
        "androidTestsPassed",
        "iosTestsPassed",
        "ciParitySuitePassed",
    )
    for bk in bool_keys:
        if bk in receipt_dict:
            val = receipt_dict[bk]
            checked[bk] = val
            if not (isinstance(val, bool) and val is True):
                failures.append(f"{bk}={val!r}")

    if "passed" in receipt_dict and isinstance(receipt_dict["passed"], bool):
        val = receipt_dict["passed"]
        checked["passed"] = val
        if val is not True:
            failures.append(f"passed={val!r}")

    str_keys = (
        "outcome",
        "status",
        "browserstack_outcome",
        "simulator_outcome",
        "emulator_outcome",
        "android_outcome",
        "ios_outcome",
        "ci_parity_outcome",
    )
    for sk in str_keys:
        if sk in receipt_dict:
            val = receipt_dict[sk]
            checked[sk] = val
            if not _is_passed_value(val):
                failures.append(f"{sk}={val!r}")

    for map_key in ("outcomes", "suites"):
        sub = receipt_dict.get(map_key)
        if isinstance(sub, Mapping):
            if len(sub) == 0:
                failures.append(f"empty_{map_key}_mapping")
            for name, val in sub.items():
                label = f"{map_key}.{name}"
                if isinstance(val, Mapping):
                    raw_v = val.get("outcome", val.get("status", val.get("passed")))
                    _check_execution_mapping_honesty(val, f"{label}.", checked, failures)
                else:
                    raw_v = val
                checked[label] = raw_v
                if not _is_passed_value(raw_v):
                    failures.append(f"{label}={raw_v!r}")

    sessions = receipt_dict.get("sessions")
    if isinstance(sessions, Sequence) and not isinstance(sessions, (str, bytes)):
        if len(sessions) == 0:
            failures.append("empty_sessions_list")
        for idx, sess in enumerate(sessions):
            label = f"sessions[{idx}]"
            if isinstance(sess, Mapping):
                raw_v = sess.get("outcome", sess.get("status", sess.get("passed")))
                _check_execution_mapping_honesty(sess, f"{label}.", checked, failures)
            else:
                raw_v = sess
            checked[label] = raw_v
            if not _is_passed_value(raw_v):
                failures.append(f"{label}={raw_v!r}")

    has_positive_outcome_claim = any(
        k in receipt_dict
        for k in (*bool_keys, *str_keys, "outcomes", "suites", "sessions")
    ) or ("passed" in receipt_dict)
    if not checked or not has_positive_outcome_claim:
        failures.append("no_verification_outcomes_present_in_receipt")

    return (len(failures) == 0), failures, checked


def verify_receipt_bound_to_artifacts(
    receipt_dict: Mapping[str, Any],
    artifact_paths: Mapping[str, Union[str, os.PathLike[str]]],
    *,
    required_artifacts: Sequence[str] = CANONICAL_FOUR_ARTIFACTS,
) -> Dict[str, Any]:
    """Fail-closed Lean `MS8` validator binding executed test receipts to on-disk artifact SHA-256 digests.

    Precedence matches `evaluateReleaseSignOff` in `formal/MobileSubstrateP0P1SafetyInvariants.lean`:
      1. Any missing, unreadable, empty, symlinked, zero, or placeholder SHA-256 digest
         across `required_artifacts` -> `blocked_missing_or_empty_digest`.
      2. Any SHA-256 mismatch between `receipt_dict` and live on-disk `artifact_paths`
         -> `blocked_artifact_hash_mismatch`.
      3. Missing or non-`passed` BrowserStack / simulator / emulator / CI verification outcome
         -> `blocked_failed_verification_suite`.
      4. All 4 canonical mobile artifacts matched & all suites passed
         -> `certified_artifact_bound_release` (or `verified_ci_artifact_bound_subset` if
         an explicit proper subset `required_artifacts` was requested for an unsigned CI job).
    """
    if not isinstance(receipt_dict, Mapping):
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_MISSING_DIGEST,
            "errors": ["receipt_dict_not_a_mapping"],
        }
    if not isinstance(artifact_paths, Mapping):
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_MISSING_DIGEST,
            "errors": ["artifact_paths_not_a_mapping"],
        }

    req_norm = tuple(normalize_artifact_key(k) for k in required_artifacts)
    if not req_norm:
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_MISSING_DIGEST,
            "errors": ["empty_required_artifacts_forbidden"],
        }

    norm_paths: Dict[str, pathlib.Path] = {
        normalize_artifact_key(str(k)): pathlib.Path(v) for k, v in artifact_paths.items()
    }
    receipt_digests = _extract_receipt_artifact_digests(receipt_dict)

    all_keys_to_check: List[str] = list(req_norm)
    for extra_k in sorted(norm_paths.keys()):
        if extra_k not in all_keys_to_check:
            all_keys_to_check.append(extra_k)

    missing_or_invalid_errors: List[str] = []
    disk_digests: Dict[str, str] = {}
    normalized_receipt_digests: Dict[str, str] = {}

    for key in all_keys_to_check:
        if key not in norm_paths:
            missing_or_invalid_errors.append(f"missing_artifact_path_for:{key}")
            continue
        try:
            disk_sha = compute_artifact_sha256(norm_paths[key])
            disk_digests[key] = disk_sha
        except ValueError as exc:
            missing_or_invalid_errors.append(f"invalid_staged_artifact_{key}:{exc}")
            continue

        rec_sha_raw = receipt_digests.get(key)
        if not is_valid_nonzero_sha256(rec_sha_raw):
            missing_or_invalid_errors.append(f"missing_or_placeholder_receipt_sha256_for:{key}")
            continue
        normalized_receipt_digests[key] = str(rec_sha_raw).strip().lower()

    if missing_or_invalid_errors:
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_MISSING_DIGEST,
            "required_artifacts": list(req_norm),
            "staged_sha256": disk_digests,
            "receipt_sha256": normalized_receipt_digests,
            "errors": missing_or_invalid_errors,
        }

    mismatches: List[str] = []
    for key in all_keys_to_check:
        if disk_digests[key] != normalized_receipt_digests[key]:
            mismatches.append(
                f"sha256_drift_{key}:staged={disk_digests[key]},receipt={normalized_receipt_digests[key]}"
            )

    if mismatches:
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_HASH_MISMATCH,
            "required_artifacts": list(req_norm),
            "staged_sha256": disk_digests,
            "receipt_sha256": normalized_receipt_digests,
            "errors": mismatches,
        }

    suites_ok, suite_failures, checked_outcomes = _evaluate_receipt_outcomes(receipt_dict)
    if not suites_ok:
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_FAILED_SUITE,
            "required_artifacts": list(req_norm),
            "staged_sha256": disk_digests,
            "receipt_sha256": normalized_receipt_digests,
            "checked_outcomes": checked_outcomes,
            "errors": suite_failures,
        }

    is_full_four = set(req_norm) >= set(CANONICAL_FOUR_ARTIFACTS)
    decision = DECISION_CERTIFIED_RELEASE if is_full_four else DECISION_VERIFIED_CI_SUBSET
    return {
        "ok": True,
        "decision": decision,
        "full_four_artifact_release_certified": is_full_four,
        "required_artifacts": list(req_norm),
        "staged_sha256": disk_digests,
        "receipt_sha256": normalized_receipt_digests,
        "checked_outcomes": checked_outcomes,
        "errors": [],
    }


def check_all_repo_contracts(
    repo_root: pathlib.Path = DEFAULT_REPO_ROOT,
    *,
    require_package_swift_ios17: bool = False,
) -> Dict[str, Any]:
    """Run all repository-level `P1 #9` parity checks across ABI counts, deployment targets, and versions."""
    abi_report = verify_abi_and_readme_parity(repo_root)
    ios_report = verify_ios_deployment_targets(
        repo_root,
        require_package_swift_ios17=require_package_swift_ios17,
    )
    version_report = verify_version_alignment(repo_root)

    all_ok = bool(abi_report["ok"] and ios_report["ok"] and version_report["ok"])
    return {
        "schema_version": SCHEMA_VERSION,
        "generated_utc": utc_now_iso(),
        "repo_root": str(repo_root),
        "ok": all_ok,
        "status": "VERIFIED_REPO_CONTRACTS" if all_ok else "FAIL_CLOSED",
        "abi_and_readme_parity": abi_report,
        "ios_deployment_targets": ios_report,
        "version_alignment": version_report,
    }


def _parse_kv_pairs(pairs: Sequence[str], flag_name: str) -> Dict[str, str]:
    parsed: Dict[str, str] = {}
    for item in pairs:
        if "=" not in item:
            raise ValueError(f"{flag_name} expects KEY=VALUE, got {item!r}")
        k, v = item.split("=", 1)
        k_clean = k.strip()
        v_clean = v.strip()
        if not k_clean or not v_clean:
            raise ValueError(f"{flag_name} contains empty key or value in {item!r}")
        parsed[k_clean] = v_clean
    return parsed


def _derive_overall_status_from_outcomes(outcomes: Mapping[str, str]) -> str:
    """Derive canonical overall receipt status (`passed`, `failed`, `dry_run`, `skipped`, `unverified`) from suite outcomes."""
    normalized: List[str] = []
    for raw_k, raw_v in outcomes.items():
        clean_v = str(raw_v).strip().lower()
        if clean_v == "dry-run":
            clean_v = "dry_run"
        if clean_v not in VALID_RECEIPT_STATUSES:
            raise ValueError(
                f"invalid_outcome_status_for_{raw_k}:{raw_v!r}; expected one of {VALID_RECEIPT_STATUSES}"
            )
        normalized.append(clean_v)
    if not normalized:
        return "unverified"
    if any(v == "failed" for v in normalized):
        return "failed"
    if any(v == "dry_run" for v in normalized):
        return "dry_run"
    if any(v == "skipped" for v in normalized):
        return "skipped"
    if any(v != "passed" for v in normalized):
        return "unverified"
    return "passed"


def emit_artifact_bound_receipt(
    out_path: pathlib.Path,
    artifact_paths: Mapping[str, Union[str, os.PathLike[str]]],
    outcomes: Mapping[str, str],
) -> Dict[str, Any]:
    """Compute live on-disk SHA-256 digests and emit an honest artifact-bound receipt JSON."""
    if not artifact_paths:
        raise ValueError("cannot_emit_receipt_without_artifacts")
    if not outcomes:
        raise ValueError("cannot_emit_receipt_without_outcomes")

    derived_status = _derive_overall_status_from_outcomes(outcomes)
    normalized_outcomes: Dict[str, str] = {}
    for k, v in outcomes.items():
        clean_v = str(v).strip().lower()
        normalized_outcomes[str(k)] = "dry_run" if clean_v == "dry-run" else clean_v

    artifacts_payload: Dict[str, Dict[str, str]] = {}
    for raw_k, raw_p in artifact_paths.items():
        norm_k = normalize_artifact_key(raw_k)
        p = pathlib.Path(raw_p)
        sha = compute_artifact_sha256(p)
        artifacts_payload[norm_k] = {
            "path": str(p),
            "sha256": sha,
        }

    receipt = {
        "schema_version": SCHEMA_VERSION,
        "generated_utc": utc_now_iso(),
        "status": derived_status,
        "verified": derived_status == "passed",
        "artifacts": artifacts_payload,
        "outcomes": normalized_outcomes,
    }
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return receipt


def build_arg_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(
        description="Verify Selfware Mobile ABI/version/target contracts and MS8 artifact-bound receipts."
    )
    ap.add_argument(
        "--repo-root",
        default=str(DEFAULT_REPO_ROOT),
        help="Repository root path (defaults to parent of scripts/).",
    )
    ap.add_argument(
        "--check-repo-contracts",
        action="store_true",
        help="Verify C99/Rust/JNI/README export parity, iOS 17.0+ targets, and v0.9.22 version alignment.",
    )
    ap.add_argument(
        "--require-package-swift-ios17",
        action="store_true",
        help="Fail closed if mobile/ios/SelfwareSubstrate/Package.swift is not yet bumped to .iOS(.v17).",
    )
    ap.add_argument(
        "--emit-receipt",
        default="",
        help="Write an artifact-bound JSON receipt hashing all --artifact KEY=PATH inputs.",
    )
    ap.add_argument(
        "--verify-receipt",
        default="",
        help="Verify an existing JSON receipt fail-closed against live --artifact KEY=PATH inputs.",
    )
    ap.add_argument(
        "--artifact",
        action="append",
        default=[],
        help="Artifact binding KEY=PATH (repeatable; keys: apk, android_test_apk, ipa, xcframework).",
    )
    ap.add_argument(
        "--outcome",
        action="append",
        default=[],
        help="Executed suite outcome SUITE=passed|failed (repeatable; used with --emit-receipt).",
    )
    ap.add_argument(
        "--required-artifacts",
        default=",".join(CANONICAL_FOUR_ARTIFACTS),
        help="Comma-separated required artifact keys for --verify-receipt (default: apk,android_test_apk,ipa,xcframework).",
    )
    ap.add_argument(
        "--verify-nm-c99-exports",
        action="append",
        default=[],
        help="Verify `nm -gU` / `nm -D --defined-only` dump file exports all 146 declared `sw_mobile_*` C99 symbols (PATH or LABEL=PATH, repeatable).",
    )
    return ap


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = build_arg_parser().parse_args(argv)
    if not (
        args.check_repo_contracts
        or args.emit_receipt
        or args.verify_receipt
        or args.verify_nm_c99_exports
    ):
        args.check_repo_contracts = True

    overall_ok = True
    output: Dict[str, Any] = {}
    resolved_repo_root = pathlib.Path(args.repo_root).resolve()

    if args.check_repo_contracts:
        repo_res = check_all_repo_contracts(
            resolved_repo_root,
            require_package_swift_ios17=bool(args.require_package_swift_ios17),
        )
        output["repo_contracts"] = repo_res
        if not repo_res["ok"]:
            overall_ok = False

    if args.verify_nm_c99_exports:
        nm_reports: List[Dict[str, Any]] = []
        for raw_spec in args.verify_nm_c99_exports:
            if "=" in raw_spec:
                nm_label, nm_path_str = raw_spec.split("=", 1)
                nm_label = nm_label.strip() or "binary"
                nm_path_str = nm_path_str.strip()
            else:
                nm_path_str = raw_spec.strip()
                nm_label = pathlib.Path(nm_path_str).name or "binary"
            nm_path = pathlib.Path(nm_path_str)
            if nm_path.is_symlink() or not nm_path.is_file():
                rep = {
                    "ok": False,
                    "label": nm_label,
                    "errors": [f"missing_or_symlink_nm_dump:{nm_path}"],
                }
            else:
                rep = verify_nm_c99_symbol_exports(
                    resolved_repo_root,
                    nm_path.read_text(encoding="utf-8", errors="replace"),
                    label=nm_label,
                )
            nm_reports.append(rep)
            if not rep["ok"]:
                overall_ok = False
        output["nm_c99_symbol_checks"] = nm_reports

    try:
        artifact_map = _parse_kv_pairs(args.artifact, "--artifact") if args.artifact else {}
        outcome_map = _parse_kv_pairs(args.outcome, "--outcome") if args.outcome else {}
    except ValueError as exc:
        print(json.dumps({"ok": False, "error": str(exc)}, indent=2))
        return 1

    if args.emit_receipt:
        try:
            emitted = emit_artifact_bound_receipt(
                pathlib.Path(args.emit_receipt),
                artifact_map,
                outcome_map,
            )
            output["emitted_receipt"] = emitted
        except ValueError as exc:
            output["emit_error"] = str(exc)
            overall_ok = False

    if args.verify_receipt:
        rec_path = pathlib.Path(args.verify_receipt)
        if not rec_path.is_file():
            output["receipt_verification"] = {
                "ok": False,
                "decision": DECISION_BLOCKED_MISSING_DIGEST,
                "errors": [f"missing_receipt_file:{rec_path}"],
            }
            overall_ok = False
        else:
            rec_obj = json.loads(rec_path.read_text(encoding="utf-8"))
            req_list = [x.strip() for x in str(args.required_artifacts).split(",") if x.strip()]
            ver_res = verify_receipt_bound_to_artifacts(
                rec_obj,
                artifact_map,
                required_artifacts=req_list,
            )
            output["receipt_verification"] = ver_res
            if not ver_res["ok"]:
                overall_ok = False

    output["ok"] = overall_ok
    print(json.dumps(output, indent=2, sort_keys=True))
    return 0 if overall_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
