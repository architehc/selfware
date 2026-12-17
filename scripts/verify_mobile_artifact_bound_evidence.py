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
  3. Release Version & SDK Minimum Alignment (`0.9.20` / `versionCode = 920` / `iOS >= 17.0` / `Android API 29+`):
     - Verifies `version = "0.9.20"` in root `Cargo.toml` and `crates/selfware-mobile/Cargo.toml`,
       `MARKETING_VERSION: "0.9.20"` in `mobile/ios/SelfwareSubstrateApp/project.yml`,
       `versionName = "0.9.20"`, `versionCode = 920`, `minSdk = 29`, and `targetSdk = 35` in
       `mobile/android/SelfwareSubstrate/app/build.gradle.kts`, and `v0.9.20` in `mobile/README.md`.
  4. `MS8` Artifact-Bound Receipt Verification & Outcome-Derived Emission (`verify_receipt_bound_to_artifacts`):
     - Derives suite outcomes directly from measured JSON evidence (`--derive-outcomes-from-json`),
       JUnit XML reports (`--derive-outcomes-from-junit`), and raw `am instrument -w -r` streams
       (`--parse-am-instrument-log`), refusing to emit passing receipts on failed, skipped, or 0-test runs.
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
import xml.etree.ElementTree as ET
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple, Union

SCHEMA_VERSION = "selfware.mobile_artifact_bound_evidence.v1"

EXPECTED_C99_SYMBOL_COUNT = 146
EXPECTED_JNI_SYMBOL_COUNT = 110
EXPECTED_RELEASE_VERSION = "0.9.20"
EXPECTED_ANDROID_VERSION_CODE = 920
EXPECTED_ANDROID_MIN_SDK = 29
EXPECTED_ANDROID_TARGET_SDK = 35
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
    ("stale_v0_10_0_claim", re.compile(r"\bv?0\.10\.0(?:-alpha\.\d+)?\b", re.IGNORECASE)),
    ("stale_v0_9_15_claim", re.compile(r"\bv?0\.9\.15\b", re.IGNORECASE)),
    ("stale_min_sdk_31_claim", re.compile(r"\bminSdk\s*=\s*31\b")),
    ("stale_android_12_min_target", re.compile(r"Android\s+12\+\s*/\s*API\s+31\+", re.IGNORECASE)),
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


def _extract_cargo_root_version(
    cargo_toml_text: str,
    *,
    workspace_version: Optional[str] = None,
) -> Optional[str]:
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
            if re.match(r"^version\.workspace\s*=\s*true\s*$", line) or re.match(
                r"^version\s*=\s*\{\s*workspace\s*=\s*true\s*\}\s*$",
                line,
            ):
                return workspace_version
    return None


def _expected_version_code_for_version(version_str: str) -> Optional[int]:
    parts = version_str.strip().split(".")
    if len(parts) == 3 and all(p.isdigit() for p in parts):
        return int(parts[0]) * 10000 + int(parts[1]) * 100 + int(parts[2])
    return None


def verify_version_alignment(
    repo_root: pathlib.Path,
    *,
    expected_version: str = EXPECTED_RELEASE_VERSION,
    expected_version_code: Optional[int] = None,
    expected_android_min_sdk: int = EXPECTED_ANDROID_MIN_SDK,
    expected_android_target_sdk: int = EXPECTED_ANDROID_TARGET_SDK,
) -> Dict[str, Any]:
    """Verify `0.9.20` (`versionCode = 920`) and Android `minSdk = 29` / `targetSdk = 35` alignment across root `Cargo.toml`, `crates/selfware-mobile/Cargo.toml`, `project.yml`, `build.gradle.kts`, and `mobile/README.md`."""
    cargo_path = repo_root / "Cargo.toml"
    mobile_crate_cargo_path = repo_root / "crates" / "selfware-mobile" / "Cargo.toml"
    project_yml_path = repo_root / "mobile" / "ios" / "SelfwareSubstrateApp" / "project.yml"
    gradle_path = repo_root / "mobile" / "android" / "SelfwareSubstrate" / "app" / "build.gradle.kts"
    readme_path = repo_root / "mobile" / "README.md"

    want_version_code = (
        expected_version_code
        if expected_version_code is not None
        else (_expected_version_code_for_version(expected_version) or EXPECTED_ANDROID_VERSION_CODE)
    )

    errors: List[str] = []
    for req in (cargo_path, mobile_crate_cargo_path, project_yml_path, gradle_path, readme_path):
        if not req.is_file():
            errors.append(f"missing_required_file:{req}")
    if errors:
        return {"ok": False, "errors": errors}

    cargo_ver = _extract_cargo_root_version(cargo_path.read_text(encoding="utf-8"))
    if cargo_ver != expected_version:
        errors.append(f"cargo_toml_version_mismatch:got={cargo_ver},expected={expected_version}")

    mobile_crate_ver = _extract_cargo_root_version(
        mobile_crate_cargo_path.read_text(encoding="utf-8"),
        workspace_version=cargo_ver,
    )
    if mobile_crate_ver != expected_version:
        errors.append(
            f"selfware_mobile_cargo_toml_version_mismatch:got={mobile_crate_ver},expected={expected_version}"
        )

    yml_text = project_yml_path.read_text(encoding="utf-8")
    mkt_versions = re.findall(r'^\s*MARKETING_VERSION:\s*"?([^"\s]+)"?\s*$', yml_text, re.MULTILINE)
    if not mkt_versions:
        errors.append("project_yml_missing_MARKETING_VERSION")
    elif any(v != expected_version for v in mkt_versions):
        errors.append(f"project_yml_MARKETING_VERSION_mismatch:got={mkt_versions},expected={expected_version}")

    g_text = strip_c_and_rust_comments(gradle_path.read_text(encoding="utf-8"))
    gm_name = re.search(r'^\s*versionName\s*=\s*"([^"]+)"\s*$', g_text, re.MULTILINE)
    gradle_ver: Optional[str] = gm_name.group(1) if gm_name else None
    if gradle_ver is None:
        errors.append("android_gradle_missing_versionName")
    elif gradle_ver != expected_version:
        errors.append(
            f"android_gradle_versionName_mismatch:got={gradle_ver},expected={expected_version}"
        )

    gm_code = re.search(r"^\s*versionCode\s*=\s*(\d+)\s*$", g_text, re.MULTILINE)
    gradle_version_code: Optional[int] = int(gm_code.group(1)) if gm_code else None
    if gradle_version_code is None:
        errors.append("android_gradle_missing_versionCode")
    elif gradle_version_code != want_version_code:
        errors.append(
            f"android_gradle_versionCode_mismatch:got={gradle_version_code},expected={want_version_code}"
        )

    gm_min_sdk = re.search(r"^\s*minSdk\s*=\s*(\d+)\s*$", g_text, re.MULTILINE)
    gradle_min_sdk: Optional[int] = int(gm_min_sdk.group(1)) if gm_min_sdk else None
    if gradle_min_sdk is None:
        errors.append("android_gradle_missing_minSdk")
    elif gradle_min_sdk != expected_android_min_sdk:
        errors.append(
            f"android_gradle_minSdk_mismatch:got={gradle_min_sdk},expected={expected_android_min_sdk}"
        )

    gm_target_sdk = re.search(r"^\s*targetSdk\s*=\s*(\d+)\s*$", g_text, re.MULTILINE)
    gradle_target_sdk: Optional[int] = int(gm_target_sdk.group(1)) if gm_target_sdk else None
    if gradle_target_sdk is None:
        errors.append("android_gradle_missing_targetSdk")
    elif gradle_target_sdk != expected_android_target_sdk:
        errors.append(
            f"android_gradle_targetSdk_mismatch:got={gradle_target_sdk},expected={expected_android_target_sdk}"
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
        "expected_version_code": want_version_code,
        "expected_android_min_sdk": expected_android_min_sdk,
        "expected_android_target_sdk": expected_android_target_sdk,
        "cargo_toml_version": cargo_ver,
        "selfware_mobile_cargo_toml_version": mobile_crate_ver,
        "project_yml_marketing_versions": mkt_versions,
        "android_gradle_version_name": gradle_ver,
        "android_gradle_version_code": gradle_version_code,
        "android_gradle_min_sdk": gradle_min_sdk,
        "android_gradle_target_sdk": gradle_target_sdk,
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


def derive_outcome_from_junit_path(xml_dir_or_file: Union[str, os.PathLike[str]]) -> Dict[str, Any]:
    """Derive an honest suite outcome (`passed`, `failed`, `skipped`, `unverified`) from a JUnit XML file or directory."""
    p = pathlib.Path(xml_dir_or_file)
    if p.is_symlink():
        return {
            "status": "failed",
            "verified": False,
            "xml_files_count": 0,
            "suites_seen": 0,
            "tests_total": 0,
            "passed_tests": 0,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "reasons": [f"symlink_junit_path_rejected:{p}"],
        }
    if not p.exists():
        return {
            "status": "failed",
            "verified": False,
            "xml_files_count": 0,
            "suites_seen": 0,
            "tests_total": 0,
            "passed_tests": 0,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "reasons": [f"missing_junit_path:{p}"],
        }

    xml_files: List[pathlib.Path] = []
    if p.is_file():
        xml_files.append(p)
    elif p.is_dir():
        for root_str, dirnames, filenames in os.walk(p, followlinks=False):
            dirnames.sort()
            filenames.sort()
            cur_root = pathlib.Path(root_str)
            for dname in dirnames:
                dp = cur_root / dname
                if dp.is_symlink():
                    return {
                        "status": "failed",
                        "verified": False,
                        "xml_files_count": 0,
                        "suites_seen": 0,
                        "tests_total": 0,
                        "passed_tests": 0,
                        "failed_tests": 0,
                        "error_tests": 0,
                        "skipped_tests": 0,
                        "reasons": [f"symlink_dir_in_junit_tree:{dp}"],
                    }
            for fname in filenames:
                if not fname.lower().endswith(".xml"):
                    continue
                fp = cur_root / fname
                if fp.is_symlink():
                    return {
                        "status": "failed",
                        "verified": False,
                        "xml_files_count": 0,
                        "suites_seen": 0,
                        "tests_total": 0,
                        "passed_tests": 0,
                        "failed_tests": 0,
                        "error_tests": 0,
                        "skipped_tests": 0,
                        "reasons": [f"symlink_xml_in_junit_tree:{fp}"],
                    }
                xml_files.append(fp)
        xml_files.sort()
    else:
        return {
            "status": "failed",
            "verified": False,
            "xml_files_count": 0,
            "suites_seen": 0,
            "tests_total": 0,
            "passed_tests": 0,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "reasons": [f"unsupported_junit_path:{p}"],
        }

    if not xml_files:
        return {
            "status": "failed",
            "verified": False,
            "xml_files_count": 0,
            "suites_seen": 0,
            "tests_total": 0,
            "passed_tests": 0,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "reasons": [f"zero_junit_xml_files_in:{p}"],
        }

    suites_seen = 0
    tests_total = 0
    passed_tests = 0
    failed_tests = 0
    error_tests = 0
    skipped_tests = 0
    reasons: List[str] = []

    for xf in xml_files:
        try:
            root = ET.parse(xf).getroot()
        except Exception as exc:
            return {
                "status": "failed",
                "verified": False,
                "xml_files_count": len(xml_files),
                "suites_seen": suites_seen,
                "tests_total": tests_total,
                "passed_tests": passed_tests,
                "failed_tests": failed_tests,
                "error_tests": error_tests,
                "skipped_tests": skipped_tests,
                "reasons": [f"malformed_junit_xml:{xf}:{exc}"],
            }

        if root.tag == "testsuite" and root.find("./testsuite") is None:
            suites = [root]
        else:
            suites = [el for el in root.iter("testsuite") if el.find("./testsuite") is None]

        for st in suites:
            if "tests" not in st.attrib:
                return {
                    "status": "failed",
                    "verified": False,
                    "xml_files_count": len(xml_files),
                    "suites_seen": suites_seen,
                    "tests_total": tests_total,
                    "passed_tests": passed_tests,
                    "failed_tests": failed_tests,
                    "error_tests": error_tests,
                    "skipped_tests": skipped_tests,
                    "reasons": [f"junit_testsuite_missing_tests_attr:{xf}"],
                }
            try:
                attr_t = int(st.attrib["tests"])
                attr_f = int(st.attrib.get("failures", "0") or 0)
                attr_e = int(st.attrib.get("errors", "0") or 0)
                attr_sk = int(st.attrib.get("skipped", "0") or 0) + int(
                    st.attrib.get("disabled", "0") or 0
                )
            except ValueError as exc:
                return {
                    "status": "failed",
                    "verified": False,
                    "xml_files_count": len(xml_files),
                    "suites_seen": suites_seen,
                    "tests_total": tests_total,
                    "passed_tests": passed_tests,
                    "failed_tests": failed_tests,
                    "error_tests": error_tests,
                    "skipped_tests": skipped_tests,
                    "reasons": [f"junit_testsuite_non_int_counts:{xf}:{exc}"],
                }

            if attr_t < 0 or attr_f < 0 or attr_e < 0 or attr_sk < 0:
                return {
                    "status": "failed",
                    "verified": False,
                    "xml_files_count": len(xml_files),
                    "suites_seen": suites_seen,
                    "tests_total": tests_total,
                    "passed_tests": passed_tests,
                    "failed_tests": failed_tests,
                    "error_tests": error_tests,
                    "skipped_tests": skipped_tests,
                    "reasons": [f"junit_testsuite_negative_counts:{xf}"],
                }
            if (attr_f + attr_e + attr_sk) > attr_t:
                return {
                    "status": "failed",
                    "verified": False,
                    "xml_files_count": len(xml_files),
                    "suites_seen": suites_seen,
                    "tests_total": tests_total,
                    "passed_tests": passed_tests,
                    "failed_tests": failed_tests,
                    "error_tests": error_tests,
                    "skipped_tests": skipped_tests,
                    "reasons": [f"junit_testsuite_inconsistent_counts:{xf}"],
                }

            tcs = list(st.findall("./testcase"))
            tc_f = sum(1 for tc in tcs if tc.find("./failure") is not None)
            tc_e = sum(1 for tc in tcs if tc.find("./error") is not None)
            tc_sk = sum(1 for tc in tcs if tc.find("./skipped") is not None)

            eff_f = max(attr_f, tc_f)
            eff_e = max(attr_e, tc_e)
            eff_sk = max(attr_sk, tc_sk)
            eff_t = max(attr_t, len(tcs)) if tcs else attr_t
            if (eff_f + eff_e + eff_sk) > eff_t:
                return {
                    "status": "failed",
                    "verified": False,
                    "xml_files_count": len(xml_files),
                    "suites_seen": suites_seen,
                    "tests_total": tests_total,
                    "passed_tests": passed_tests,
                    "failed_tests": failed_tests,
                    "error_tests": error_tests,
                    "skipped_tests": skipped_tests,
                    "reasons": [f"junit_testcase_children_exceed_suite_total:{xf}"],
                }

            suites_seen += 1
            tests_total += eff_t
            failed_tests += eff_f
            error_tests += eff_e
            skipped_tests += eff_sk
            passed_tests += eff_t - eff_f - eff_e - eff_sk

    if suites_seen <= 0:
        status = "failed"
        reasons.append("no_junit_testsuite_elements_found")
    elif failed_tests > 0 or error_tests > 0:
        status = "failed"
        reasons.append(f"junit_failures_or_errors:failures={failed_tests},errors={error_tests}")
    elif skipped_tests > 0:
        status = "skipped"
        reasons.append(f"junit_skipped_tests:{skipped_tests}")
    elif passed_tests <= 0 or tests_total <= 0:
        status = "failed"
        reasons.append("junit_zero_executed_passing_tests")
    else:
        status = "passed"

    return {
        "status": status,
        "verified": status == "passed",
        "xml_files_count": len(xml_files),
        "suites_seen": suites_seen,
        "tests_total": tests_total,
        "passed_tests": passed_tests,
        "failed_tests": failed_tests,
        "error_tests": error_tests,
        "skipped_tests": skipped_tests,
        "reasons": reasons,
    }


def _map_stage_status_to_receipt_status(raw_stage_status: Any) -> str:
    s = str(raw_stage_status).strip().upper()
    if s == "PASS" or s == "PASSED":
        return "passed"
    if s == "FAIL" or s == "FAILED":
        return "failed"
    if s == "SKIP" or s == "SKIPPED":
        return "skipped"
    if s in ("DRY_RUN", "DRY-RUN"):
        return "dry_run"
    return "unverified"


def derive_stage_outcomes_from_validation_report(
    report_json_path: Union[str, os.PathLike[str]],
) -> Tuple[Dict[str, str], List[str]]:
    """Derive per-stage outcome mapping directly from `mobile_simulator_validation.sh` `mobile_validation_report.json`."""
    p = pathlib.Path(report_json_path)
    if p.is_symlink() or not p.is_file():
        return {}, [f"missing_or_symlink_validation_report:{p}"]
    try:
        data = json.loads(p.read_text(encoding="utf-8"))
    except Exception as exc:
        return {}, [f"invalid_validation_report_json:{p}:{exc}"]
    if not isinstance(data, Mapping):
        return {}, [f"validation_report_not_a_mapping:{p}"]

    stages = data.get("stages")
    if not isinstance(stages, Sequence) or isinstance(stages, (str, bytes)) or len(stages) == 0:
        return {}, [f"validation_report_missing_or_empty_stages:{p}"]

    stage_outcomes: Dict[str, str] = {}
    errors: List[str] = []
    for idx, st in enumerate(stages):
        if not isinstance(st, Mapping):
            errors.append(f"stage_row_not_a_mapping:{idx}")
            continue
        sid = str(st.get("id", "")).strip() or f"stage_{idx}"
        mapped = _map_stage_status_to_receipt_status(st.get("status"))
        stage_outcomes[sid] = mapped
        if mapped != "passed":
            errors.append(f"stage_{sid}={mapped}")

    raw_outcomes = data.get("outcomes")
    if isinstance(raw_outcomes, Mapping):
        for ok_k, ok_v in raw_outcomes.items():
            k_str = str(ok_k).strip()
            if not k_str:
                continue
            v_str = str(ok_v).strip().lower()
            norm_v = v_str if v_str in VALID_RECEIPT_STATUSES else "unverified"
            if k_str not in stage_outcomes:
                stage_outcomes[k_str] = norm_v
                if norm_v != "passed":
                    errors.append(f"outcome_{k_str}={norm_v}")

    missing_hashes = data.get("missing_artifact_hashes")
    if isinstance(missing_hashes, Sequence) and not isinstance(missing_hashes, (str, bytes)):
        if len(missing_hashes) > 0:
            stage_outcomes["artifact_hash_binding"] = "failed"
            errors.append(f"missing_artifact_hashes:{list(missing_hashes)}")

    if data.get("overall_status") != "PASS" or data.get("verified") is not True:
        errors.append(
            f"validation_report_not_verified:overall_status={data.get('overall_status')!r},verified={data.get('verified')!r}"
        )

    return stage_outcomes, errors


def derive_outcome_from_json_path(json_path: Union[str, os.PathLike[str]]) -> Dict[str, Any]:
    """Derive an honest suite outcome (`passed`, `failed`, `dry_run`, `skipped`, `unverified`) strictly from a JSON evidence file."""
    p = pathlib.Path(json_path)
    if p.is_symlink():
        return {
            "status": "failed",
            "verified": False,
            "reasons": [f"symlink_json_evidence_rejected:{p}"],
        }
    if not p.is_file():
        return {
            "status": "failed",
            "verified": False,
            "reasons": [f"missing_json_evidence:{p}"],
        }
    try:
        data = json.loads(p.read_text(encoding="utf-8"))
    except Exception as exc:
        return {
            "status": "failed",
            "verified": False,
            "reasons": [f"invalid_json_evidence:{p}:{exc}"],
        }
    if not isinstance(data, Mapping):
        return {
            "status": "failed",
            "verified": False,
            "reasons": [f"json_evidence_not_a_mapping:{p}"],
        }

    # Case 1: Repository contract report (`--check-repo-contracts` output or `check_all_repo_contracts` dict).
    rc_candidate: Optional[Mapping[str, Any]] = None
    if isinstance(data.get("repo_contracts"), Mapping):
        rc_candidate = data["repo_contracts"]
    elif "abi_and_readme_parity" in data and "version_alignment" in data:
        rc_candidate = data
    if rc_candidate is not None:
        sub_ok = all(
            isinstance(rc_candidate.get(k), Mapping) and rc_candidate[k].get("ok") is True
            for k in ("abi_and_readme_parity", "ios_deployment_targets", "version_alignment")
        )
        top_ok = (data.get("ok") is not False) and (rc_candidate.get("ok") is True)
        status_ok = rc_candidate.get("status") == "VERIFIED_REPO_CONTRACTS"
        if top_ok and sub_ok and status_ok:
            return {"status": "passed", "verified": True, "reasons": []}
        return {
            "status": "failed",
            "verified": False,
            "reasons": [f"repo_contracts_failed:status={rc_candidate.get('status')!r}"],
        }

    # Case 2: `mobile_simulator_validation.sh` `mobile_validation_report.json` / `summary.json`.
    if isinstance(data.get("stages"), Sequence) and not isinstance(data.get("stages"), (str, bytes)):
        stage_outcomes, stage_errors = derive_stage_outcomes_from_validation_report(p)
        summary = data.get("summary") if isinstance(data.get("summary"), Mapping) else {}
        sum_failed = _as_strict_int(summary.get("failed", 0))
        sum_skipped = _as_strict_int(summary.get("skipped", 0))
        sum_passed = _as_strict_int(summary.get("passed", 0))
        if not stage_outcomes:
            return {"status": "failed", "verified": False, "reasons": stage_errors or ["empty_stages"]}
        vals = list(stage_outcomes.values())
        if (
            any(v == "failed" for v in vals)
            or (sum_failed is None or sum_failed > 0)
            or data.get("overall_status") == "FAIL"
        ):
            return {
                "status": "failed",
                "verified": False,
                "stage_outcomes": stage_outcomes,
                "reasons": stage_errors or ["validation_report_stage_failed"],
            }
        if (
            any(v == "skipped" for v in vals)
            or (sum_skipped is None or sum_skipped > 0)
            or "SKIP" in str(data.get("overall_status", "")).upper()
        ):
            return {
                "status": "skipped",
                "verified": False,
                "stage_outcomes": stage_outcomes,
                "reasons": stage_errors or ["validation_report_stage_skipped"],
            }
        if (
            any(v != "passed" for v in vals)
            or (sum_passed is not None and sum_passed <= 0)
            or data.get("overall_status") != "PASS"
            or data.get("verified") is not True
        ):
            return {
                "status": "unverified",
                "verified": False,
                "stage_outcomes": stage_outcomes,
                "reasons": stage_errors or ["validation_report_unverified"],
            }
        return {
            "status": "passed",
            "verified": True,
            "stage_outcomes": stage_outcomes,
            "reasons": [],
        }

    # Case 3: General JSON test / simulator / emulator / receipt evidence.
    reasons: List[str] = []
    if data.get("dry_run") is True or data.get("dryRun") is True:
        return {"status": "dry_run", "verified": False, "reasons": ["dry_run_evidence"]}

    raw_status = data.get("status", data.get("outcome"))
    norm_status = str(raw_status).strip().lower() if isinstance(raw_status, str) else ""
    if norm_status == "dry-run":
        norm_status = "dry_run"
    if norm_status == "dry_run":
        return {"status": "dry_run", "verified": False, "reasons": ["status=dry_run"]}

    has_hard_fail = False
    has_skip = norm_status == "skipped"

    if norm_status in ("failed", "error", "fail_closed"):
        has_hard_fail = True
        reasons.append(f"status={raw_status!r}")
    elif raw_status is not None and not isinstance(raw_status, bool) and norm_status not in (
        "passed",
        "skipped",
        "unverified",
    ):
        has_hard_fail = True
        reasons.append(f"unrecognized_status={raw_status!r}")

    if "ok" in data and data["ok"] is not True:
        has_hard_fail = True
        reasons.append(f"ok={data['ok']!r}")
    if "verified" in data and data["verified"] is not True:
        if norm_status != "skipped":
            reasons.append(f"verified={data['verified']!r}")

    if "exit_code" in data:
        ec = _as_strict_int(data["exit_code"])
        if ec is None or ec != 0:
            has_hard_fail = True
            reasons.append(f"exit_code={data['exit_code']!r}")

    for fail_key in ("failures", "failed", "failed_tests", "errors", "error_tests"):
        if fail_key in data:
            fv = _as_strict_int(data[fail_key])
            if fv is None or fv != 0:
                has_hard_fail = True
                reasons.append(f"{fail_key}={data[fail_key]!r}")

    for skip_key in ("skipped", "skipped_tests", "ignored", "assumption_failures"):
        if skip_key in data:
            sv = _as_strict_int(data[skip_key])
            if sv is None or sv < 0:
                has_hard_fail = True
                reasons.append(f"{skip_key}={data[skip_key]!r}")
            elif sv > 0:
                has_skip = True
                reasons.append(f"{skip_key}={sv}")

    for false_flag in ("simulated", "unexecuted", "is_local_preview", "isLocalPreview", "log_missing", "logMissing"):
        if false_flag in data and data[false_flag] is not False:
            reasons.append(f"{false_flag}={data[false_flag]!r}")

    for mode_key in ("execution_mode", "mode"):
        if mode_key in data and data[mode_key] is not None:
            mv = str(data[mode_key]).strip().lower()
            if mv in _NON_EXECUTED_MODES:
                if mv == "skipped":
                    has_skip = True
                elif mv in ("dry_run", "dry-run"):
                    return {"status": "dry_run", "verified": False, "reasons": [f"{mode_key}={mv}"]}
                reasons.append(f"{mode_key}={data[mode_key]!r}")

    for assert_key in ("assertions", "assertion_outcomes"):
        if assert_key in data:
            a_ok, a_reasons = _assertions_all_passed(data[assert_key])
            if not a_ok:
                has_hard_fail = True
                reasons.extend(a_reasons)

    # Validate on-device installed APK SHA-256 parity when present in connected Android evidence.
    upstream_arts = data.get("upstream_manifest_artifacts")
    if isinstance(upstream_arts, Mapping) or (
        "installed_device_apk_sha256" in data or "installed_device_test_apk_sha256" in data
    ):
        dev_apk_sha = str(data.get("installed_device_apk_sha256", "")).strip().lower()
        dev_test_sha = str(data.get("installed_device_test_apk_sha256", "")).strip().lower()
        if "installed_device_apk_sha256" in data and not is_valid_nonzero_sha256(dev_apk_sha):
            has_hard_fail = True
            reasons.append("invalid_installed_device_apk_sha256")
        if "installed_device_test_apk_sha256" in data and not is_valid_nonzero_sha256(dev_test_sha):
            has_hard_fail = True
            reasons.append("invalid_installed_device_test_apk_sha256")
        if isinstance(upstream_arts, Mapping):
            up_apk = upstream_arts.get("apk")
            up_test = upstream_arts.get("android_test_apk")
            exp_apk = (
                str(up_apk.get("sha256", "")).strip().lower()
                if isinstance(up_apk, Mapping)
                else str(up_apk or "").strip().lower()
            )
            exp_test = (
                str(up_test.get("sha256", "")).strip().lower()
                if isinstance(up_test, Mapping)
                else str(up_test or "").strip().lower()
            )
            if exp_apk and dev_apk_sha and dev_apk_sha != exp_apk:
                has_hard_fail = True
                reasons.append(f"installed_device_apk_sha256_mismatch:{dev_apk_sha}!={exp_apk}")
            if exp_test and dev_test_sha and dev_test_sha != exp_test:
                has_hard_fail = True
                reasons.append(f"installed_device_test_apk_sha256_mismatch:{dev_test_sha}!={exp_test}")

    positive_proofs = 0
    zero_count_seen = False

    for count_key in ("executed_tests", "executed", "passed_tests"):
        if count_key in data:
            cv = _as_strict_int(data[count_key])
            if cv is None or cv <= 0:
                zero_count_seen = True
                reasons.append(f"{count_key}={data[count_key]!r}")
            else:
                positive_proofs += 1

    if "passed" in data and not isinstance(data["passed"], bool):
        pv = _as_strict_int(data["passed"])
        if pv is None or pv <= 0:
            zero_count_seen = True
            reasons.append(f"passed={data['passed']!r}")
        else:
            positive_proofs += 1

    for map_count_key in ("xctest_counts", "test_counts", "suite_counts"):
        if map_count_key in data:
            mc = data[map_count_key]
            if not isinstance(mc, Mapping) or len(mc) == 0:
                zero_count_seen = True
                reasons.append(f"empty_or_invalid_{map_count_key}")
            else:
                bad_bundles = [
                    f"{bk}={bv!r}"
                    for bk, bv in mc.items()
                    if (_as_strict_int(bv) is None or (_as_strict_int(bv) or 0) <= 0)
                ]
                if bad_bundles:
                    zero_count_seen = True
                    reasons.extend(bad_bundles)
                else:
                    positive_proofs += 1

    if any(k in data for k in ("outcomes", "suites", "sessions")):
        ev_ok, ev_failures, _ = _evaluate_receipt_outcomes(data)
        if ev_ok:
            positive_proofs += 1
        else:
            for ef in ev_failures:
                if "skipped" in ef:
                    has_skip = True
                else:
                    has_hard_fail = True
                reasons.append(ef)

    if has_hard_fail:
        return {"status": "failed", "verified": False, "reasons": reasons}
    if has_skip:
        return {"status": "skipped", "verified": False, "reasons": reasons}
    if zero_count_seen:
        return {"status": "failed", "verified": False, "reasons": reasons}
    if reasons:
        return {"status": "unverified", "verified": False, "reasons": reasons}
    if positive_proofs <= 0:
        return {
            "status": "unverified",
            "verified": False,
            "reasons": ["missing_positive_executed_test_counts_or_outcomes"],
        }
    if norm_status != "passed" and data.get("verified") is not True:
        return {
            "status": "unverified",
            "verified": False,
            "reasons": ["missing_passed_status_or_verified_true"],
        }

    return {"status": "passed", "verified": True, "reasons": []}


def parse_am_instrument_raw_log(raw_text: str) -> Dict[str, Any]:
    """Strictly parse `adb shell am instrument -w -r` raw `INSTRUMENTATION_STATUS` / `INSTRUMENTATION_STATUS_CODE` output."""
    normalized = raw_text.replace("\r\n", "\n").replace("\r", "\n")
    cur_status: Dict[str, str] = {}
    last_status_key: Optional[str] = None
    result_fields: Dict[str, str] = {}
    last_result_key: Optional[str] = None
    in_result = False

    started_cases: Dict[Tuple[str, str, str], Dict[str, Any]] = {}
    completed_cases: Dict[Tuple[str, str, str], Dict[str, Any]] = {}
    case_order: List[Tuple[str, str, str]] = []
    status_codes: List[int] = []
    declared_numtests: Optional[int] = None
    instrumentation_code: Optional[int] = None
    hard_failures: List[str] = []

    passed_tests = 0
    failures = 0
    errors = 0
    skipped_tests = 0

    for line in normalized.split("\n"):
        if line.startswith("INSTRUMENTATION_STATUS:"):
            in_result = False
            last_result_key = None
            rest = line[len("INSTRUMENTATION_STATUS:") :].lstrip(" ")
            if "=" in rest:
                k, v = rest.split("=", 1)
                k_clean = k.strip()
                cur_status[k_clean] = v
                last_status_key = k_clean
            else:
                last_status_key = None
        elif line.startswith("INSTRUMENTATION_STATUS_CODE:"):
            in_result = False
            last_status_key = None
            last_result_key = None
            code_str = line[len("INSTRUMENTATION_STATUS_CODE:") :].strip()
            try:
                code = int(code_str)
            except ValueError:
                hard_failures.append(f"invalid_instrumentation_status_code:{code_str!r}")
                cur_status = {}
                continue

            status_codes.append(code)
            cls = cur_status.get("class", "").strip()
            tname = cur_status.get("test", "").strip()
            cur_idx = cur_status.get("current", "").strip()
            num_raw = cur_status.get("numtests", "").strip()
            stack = cur_status.get("stack", "").strip()
            stream_msg = cur_status.get("stream", "").strip()
            if num_raw.isdigit():
                declared_numtests = max(declared_numtests or 0, int(num_raw))

            case_key = (cls or "unknown", tname or f"unnamed_{len(status_codes)}", cur_idx or str(len(case_order) + 1))
            if started_cases and (cls or tname):
                # Match existing started key if `current` was omitted on one side
                for existing_k in started_cases:
                    if existing_k[0] == (cls or "unknown") and existing_k[1] == (tname or "") and (
                        existing_k[2] == cur_idx or not cur_idx
                    ):
                        case_key = existing_k
                        break

            if code == 1:
                if case_key not in started_cases:
                    started_cases[case_key] = {
                        "classname": case_key[0],
                        "name": case_key[1],
                    }
                    case_order.append(case_key)
            elif code == 0:
                if case_key not in case_order:
                    case_order.append(case_key)
                passed_tests += 1
                completed_cases[case_key] = {
                    "classname": case_key[0],
                    "name": case_key[1],
                    "status": "passed",
                    "status_code": 0,
                    "message": "",
                }
            elif code == -2:
                if case_key not in case_order:
                    case_order.append(case_key)
                failures += 1
                completed_cases[case_key] = {
                    "classname": case_key[0],
                    "name": case_key[1],
                    "status": "failed",
                    "status_code": -2,
                    "message": stack or stream_msg or "Assertion failed",
                }
            elif code in (-3, -4):
                if case_key not in case_order:
                    case_order.append(case_key)
                skipped_tests += 1
                completed_cases[case_key] = {
                    "classname": case_key[0],
                    "name": case_key[1],
                    "status": "skipped",
                    "status_code": code,
                    "message": stack or stream_msg or "Ignored or assumption failure",
                }
            elif code < 0:
                if case_key not in case_order:
                    case_order.append(case_key)
                errors += 1
                completed_cases[case_key] = {
                    "classname": case_key[0],
                    "name": case_key[1],
                    "status": "error",
                    "status_code": code,
                    "message": stack or stream_msg or f"Instrumentation error ({code})",
                }
            cur_status = {}
        elif line.startswith("INSTRUMENTATION_RESULT:"):
            in_result = True
            last_status_key = None
            rest = line[len("INSTRUMENTATION_RESULT:") :].lstrip(" ")
            if "=" in rest:
                k, v = rest.split("=", 1)
                k_clean = k.strip()
                result_fields[k_clean] = v
                last_result_key = k_clean
            else:
                last_result_key = None
        elif line.startswith("INSTRUMENTATION_CODE:"):
            in_result = False
            last_status_key = None
            last_result_key = None
            c_raw = line[len("INSTRUMENTATION_CODE:") :].strip()
            try:
                instrumentation_code = int(c_raw)
            except ValueError:
                hard_failures.append(f"invalid_final_instrumentation_code:{c_raw!r}")
        elif line.startswith("INSTRUMENTATION_FAILED:") or line.startswith("INSTRUMENTATION_ABORTED:"):
            in_result = False
            last_status_key = None
            last_result_key = None
            hard_failures.append(line.strip())
        else:
            if last_status_key is not None and last_status_key in cur_status:
                cur_status[last_status_key] = cur_status[last_status_key] + "\n" + line
            elif in_result and last_result_key is not None and last_result_key in result_fields:
                result_fields[last_result_key] = result_fields[last_result_key] + "\n" + line

    for skey, sinfo in started_cases.items():
        if skey not in completed_cases:
            errors += 1
            completed_cases[skey] = {
                "classname": sinfo["classname"],
                "name": sinfo["name"],
                "status": "error",
                "status_code": -1,
                "message": "Test started (INSTRUMENTATION_STATUS_CODE: 1) without terminal status code (process crash or hang)",
            }
            hard_failures.append(f"unfinished_started_test:{sinfo['classname']}#{sinfo['name']}")

    if declared_numtests is not None and len(completed_cases) < declared_numtests:
        missing_cnt = declared_numtests - len(completed_cases)
        errors += missing_cnt
        hard_failures.append(
            f"truncated_instrumentation_stream:completed={len(completed_cases)},declared={declared_numtests}"
        )

    if "FAILURES!!!" in normalized:
        hard_failures.append("failures_banner_present")
    if "INSTRUMENTATION_FAILED" in normalized:
        hard_failures.append("instrumentation_failed_present")
    if "Process crashed" in normalized or "Native crash" in normalized:
        hard_failures.append("process_crashed_present")
    if instrumentation_code is not None and instrumentation_code != -1:
        hard_failures.append(f"instrumentation_code_not_result_ok:{instrumentation_code}")

    ok_matches = re.findall(r"(?m)^\s*OK\s+\((\d+)\s+tests?\)\s*$", normalized)
    ok_summary_count: Optional[int] = int(ok_matches[-1]) if ok_matches else None
    if not ok_matches:
        hard_failures.append("missing_ok_summary_banner")
    elif (ok_summary_count or 0) <= 0:
        hard_failures.append("ok_summary_banner_zero_tests")

    time_match = re.search(r"(?m)^\s*Time:\s*([0-9]+(?:\.[0-9]+)?)\s*$", normalized)
    elapsed_seconds = float(time_match.group(1)) if time_match else 0.0

    executed_tests = passed_tests + failures + errors
    total_tests = executed_tests + skipped_tests
    if executed_tests < 1 or passed_tests < 1:
        hard_failures.append(
            f"zero_executed_passing_tests:executed={executed_tests},passed={passed_tests}"
        )
    if (
        ok_summary_count is not None
        and ok_summary_count > 0
        and ok_summary_count not in (total_tests, executed_tests)
    ):
        hard_failures.append(
            f"ok_summary_count_mismatch:ok_banner={ok_summary_count},measured_total={total_tests}"
        )

    ordered_testcases = [completed_cases[k] for k in case_order if k in completed_cases]

    if failures > 0 or errors > 0 or hard_failures:
        if skipped_tests > 0 and failures == 0 and errors == 0 and hard_failures == [
            f"zero_executed_passing_tests:executed={executed_tests},passed={passed_tests}"
        ]:
            status = "skipped"
        else:
            status = "failed"
    elif skipped_tests > 0:
        status = "skipped"
    else:
        status = "passed"

    is_ok = (
        status == "passed"
        and executed_tests >= 1
        and passed_tests >= 1
        and failures == 0
        and errors == 0
        and skipped_tests == 0
        and len(hard_failures) == 0
    )
    return {
        "ok": is_ok,
        "status": "passed" if is_ok else status,
        "verified": is_ok,
        "executed_tests": executed_tests,
        "passed_tests": passed_tests,
        "failures": failures,
        "errors": errors,
        "skipped_tests": skipped_tests,
        "total_tests": total_tests,
        "declared_numtests": declared_numtests,
        "ok_summary_tests": ok_summary_count,
        "instrumentation_code": instrumentation_code,
        "elapsed_seconds": elapsed_seconds,
        "status_codes": status_codes,
        "testcases": ordered_testcases,
        "failure_reasons": hard_failures,
    }


def write_am_instrument_junit_xml(
    parsed: Mapping[str, Any],
    out_xml_path: pathlib.Path,
    *,
    suite_name: str = "design.selfware.substrate.installed_artifact_androidTest",
) -> None:
    """Write standard JUnit XML from `parse_am_instrument_raw_log` output using pure-stdlib `ElementTree`."""
    total = int(parsed.get("total_tests", 0))
    failures = int(parsed.get("failures", 0))
    errors = int(parsed.get("errors", 0))
    skipped = int(parsed.get("skipped_tests", 0))
    elapsed = float(parsed.get("elapsed_seconds", 0.0))

    suite_el = ET.Element(
        "testsuite",
        {
            "name": suite_name,
            "tests": str(total),
            "failures": str(failures),
            "errors": str(errors),
            "skipped": str(skipped),
            "time": f"{elapsed:.3f}",
        },
    )
    testcases = parsed.get("testcases")
    if isinstance(testcases, Sequence) and not isinstance(testcases, (str, bytes)):
        per_case_time = (elapsed / len(testcases)) if len(testcases) > 0 else 0.0
        for tc in testcases:
            if not isinstance(tc, Mapping):
                continue
            tc_el = ET.SubElement(
                suite_el,
                "testcase",
                {
                    "classname": str(tc.get("classname", "unknown")),
                    "name": str(tc.get("name", "unknown")),
                    "time": f"{per_case_time:.3f}",
                },
            )
            st = str(tc.get("status", "passed"))
            msg = str(tc.get("message", ""))
            if st == "failed":
                fail_el = ET.SubElement(tc_el, "failure", {"message": msg.splitlines()[0] if msg else "AssertionError"})
                fail_el.text = msg
            elif st == "error":
                err_el = ET.SubElement(tc_el, "error", {"message": msg.splitlines()[0] if msg else "InstrumentationError"})
                err_el.text = msg
            elif st == "skipped":
                sk_el = ET.SubElement(tc_el, "skipped", {"message": msg.splitlines()[0] if msg else "Ignored"})
                if msg:
                    sk_el.text = msg

    out_xml_path.parent.mkdir(parents=True, exist_ok=True)
    xml_bytes = ET.tostring(suite_el, encoding="utf-8", xml_declaration=True)
    out_xml_path.write_bytes(xml_bytes + b"\n")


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
        help="Verify C99/Rust/JNI/README export parity, iOS 17.0+ targets, and v0.9.20 version alignment.",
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
        "--derive-outcomes-from-json",
        action="append",
        default=[],
        help="Derive suite outcome LABEL=JSON_PATH from measured JSON evidence (repeatable; fails closed on 0 tests/skip/fail).",
    )
    ap.add_argument(
        "--derive-outcomes-from-junit",
        action="append",
        default=[],
        help="Derive suite outcome LABEL=XML_DIR_OR_FILE from measured JUnit XML results (repeatable; fails closed on 0 tests/skip/fail).",
    )
    ap.add_argument(
        "--derive-stage-outcomes-from-report",
        default="",
        help="Derive per-stage outcomes directly from mobile_simulator_validation.sh mobile_validation_report.json.",
    )
    ap.add_argument(
        "--parse-am-instrument-log",
        default="",
        help="Strictly parse raw `adb shell am instrument -w -r` log file and assert >=1 passing test, 0 failures, 0 errors.",
    )
    ap.add_argument(
        "--write-instrument-junit-xml",
        default="",
        help="Output JUnit XML file path when --parse-am-instrument-log is used.",
    )
    ap.add_argument(
        "--write-connected-evidence-json",
        default="",
        help="Output connected Android test evidence JSON path when --parse-am-instrument-log is used.",
    )
    ap.add_argument(
        "--upstream-apk-manifest",
        default="",
        help="Path to android_apk_sha256_manifest.json to bind against installed on-device APK SHA-256 digests.",
    )
    ap.add_argument(
        "--pre-test-device-sha256",
        default="",
        help="Path to pre-test on-device `pm path` SHA-256 JSON snapshot.",
    )
    ap.add_argument(
        "--post-test-device-sha256",
        default="",
        help="Path to post-test on-device `pm path` SHA-256 JSON snapshot.",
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
        or args.parse_am_instrument_log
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
        derive_json_map = (
            _parse_kv_pairs(args.derive_outcomes_from_json, "--derive-outcomes-from-json")
            if args.derive_outcomes_from_json
            else {}
        )
        derive_junit_map = (
            _parse_kv_pairs(args.derive_outcomes_from_junit, "--derive-outcomes-from-junit")
            if args.derive_outcomes_from_junit
            else {}
        )
    except ValueError as exc:
        print(json.dumps({"ok": False, "error": str(exc)}, indent=2))
        return 1

    if args.parse_am_instrument_log:
        inst_path = pathlib.Path(args.parse_am_instrument_log)
        if inst_path.is_symlink() or not inst_path.is_file():
            output["am_instrument_parse"] = {
                "ok": False,
                "status": "failed",
                "errors": [f"missing_or_symlink_am_instrument_log:{inst_path}"],
            }
            overall_ok = False
        else:
            parsed_inst = parse_am_instrument_raw_log(
                inst_path.read_text(encoding="utf-8", errors="replace")
            )
            if args.write_instrument_junit_xml:
                write_am_instrument_junit_xml(
                    parsed_inst,
                    pathlib.Path(args.write_instrument_junit_xml),
                )

            binding_errors: List[str] = []
            upstream_manifest_arts: Dict[str, Any] = {}
            pre_dev: Dict[str, Any] = {}
            post_dev: Dict[str, Any] = {}

            if args.upstream_apk_manifest:
                mp = pathlib.Path(args.upstream_apk_manifest)
                if mp.is_symlink() or not mp.is_file():
                    binding_errors.append(f"missing_or_symlink_upstream_manifest:{mp}")
                else:
                    mobj = json.loads(mp.read_text(encoding="utf-8"))
                    if isinstance(mobj, Mapping) and isinstance(mobj.get("artifacts"), Mapping):
                        upstream_manifest_arts = dict(mobj["artifacts"])
                    else:
                        binding_errors.append(f"invalid_upstream_manifest_artifacts:{mp}")

            if args.pre_test_device_sha256:
                prep = pathlib.Path(args.pre_test_device_sha256)
                if prep.is_symlink() or not prep.is_file():
                    binding_errors.append(f"missing_or_symlink_pre_test_device_sha256:{prep}")
                else:
                    pre_dev = json.loads(prep.read_text(encoding="utf-8"))

            if args.post_test_device_sha256:
                postp = pathlib.Path(args.post_test_device_sha256)
                if postp.is_symlink() or not postp.is_file():
                    binding_errors.append(f"missing_or_symlink_post_test_device_sha256:{postp}")
                else:
                    post_dev = json.loads(postp.read_text(encoding="utf-8"))

            installed_apk_sha = str(post_dev.get("installed_device_apk_sha256") or pre_dev.get("installed_device_apk_sha256") or "").strip().lower()
            installed_test_sha = str(post_dev.get("installed_device_test_apk_sha256") or pre_dev.get("installed_device_test_apk_sha256") or "").strip().lower()

            if args.pre_test_device_sha256 or args.post_test_device_sha256:
                for label_d, d_obj in (("pre_test", pre_dev), ("post_test", post_dev)):
                    if not d_obj:
                        continue
                    a_sha = str(d_obj.get("installed_device_apk_sha256", "")).strip().lower()
                    t_sha = str(d_obj.get("installed_device_test_apk_sha256", "")).strip().lower()
                    if not is_valid_nonzero_sha256(a_sha):
                        binding_errors.append(f"{label_d}_invalid_device_apk_sha256:{a_sha!r}")
                    if not is_valid_nonzero_sha256(t_sha):
                        binding_errors.append(f"{label_d}_invalid_device_test_apk_sha256:{t_sha!r}")
                    if upstream_manifest_arts:
                        exp_a = str((upstream_manifest_arts.get("apk") or {}).get("sha256", "")).strip().lower()
                        exp_t = str((upstream_manifest_arts.get("android_test_apk") or {}).get("sha256", "")).strip().lower()
                        if a_sha != exp_a:
                            binding_errors.append(f"{label_d}_device_apk_sha256_mismatch:{a_sha}!={exp_a}")
                        if t_sha != exp_t:
                            binding_errors.append(f"{label_d}_device_test_apk_sha256_mismatch:{t_sha}!={exp_t}")
                if pre_dev and post_dev:
                    if pre_dev.get("installed_device_apk_sha256") != post_dev.get("installed_device_apk_sha256"):
                        binding_errors.append("mid_run_device_apk_sha256_drift")
                    if pre_dev.get("installed_device_test_apk_sha256") != post_dev.get("installed_device_test_apk_sha256"):
                        binding_errors.append("mid_run_device_test_apk_sha256_drift")

            connected_tested_arts: Dict[str, Dict[str, str]] = {}
            for art_k, art_p_str in artifact_map.items():
                nk = normalize_artifact_key(art_k)
                try:
                    c_sha = compute_artifact_sha256(art_p_str)
                    connected_tested_arts[nk] = {"path": art_p_str, "sha256": c_sha}
                    if upstream_manifest_arts and nk in upstream_manifest_arts:
                        exp_u = str((upstream_manifest_arts[nk] or {}).get("sha256", "")).strip().lower()
                        if exp_u and c_sha != exp_u:
                            binding_errors.append(f"host_staged_{nk}_sha256_mismatch:{c_sha}!={exp_u}")
                except ValueError as exc:
                    binding_errors.append(f"invalid_artifact_{nk}:{exc}")

            ev_ok = bool(parsed_inst["ok"] and len(binding_errors) == 0)
            ev_status = "passed" if ev_ok else (parsed_inst["status"] if parsed_inst["status"] != "passed" else "failed")
            evidence_payload: Dict[str, Any] = {
                "schema_version": SCHEMA_VERSION,
                "generated_utc": utc_now_iso(),
                "status": ev_status,
                "verified": ev_ok,
                "executed_tests": parsed_inst["executed_tests"],
                "passed_tests": parsed_inst["passed_tests"],
                "failures": parsed_inst["failures"],
                "errors": parsed_inst["errors"],
                "skipped_tests": parsed_inst["skipped_tests"],
                "installed_device_apk_sha256": installed_apk_sha or None,
                "installed_device_test_apk_sha256": installed_test_sha or None,
                "pre_test_device_verification": pre_dev or None,
                "post_test_device_verification": post_dev or None,
                "upstream_manifest_artifacts": upstream_manifest_arts or None,
                "connected_tested_artifacts": connected_tested_arts or None,
                "failure_reasons": list(parsed_inst["failure_reasons"]) + binding_errors,
            }
            if args.write_connected_evidence_json:
                ev_out = pathlib.Path(args.write_connected_evidence_json)
                ev_out.parent.mkdir(parents=True, exist_ok=True)
                ev_out.write_text(
                    json.dumps(evidence_payload, indent=2, sort_keys=True) + "\n",
                    encoding="utf-8",
                )
            output["am_instrument_parse"] = {
                "ok": ev_ok,
                "status": ev_status,
                "executed_tests": parsed_inst["executed_tests"],
                "passed_tests": parsed_inst["passed_tests"],
                "failures": parsed_inst["failures"],
                "errors": parsed_inst["errors"],
                "skipped_tests": parsed_inst["skipped_tests"],
                "installed_device_apk_sha256": installed_apk_sha or None,
                "installed_device_test_apk_sha256": installed_test_sha or None,
                "failure_reasons": evidence_payload["failure_reasons"],
            }
            if not ev_ok:
                overall_ok = False

    derived_details: Dict[str, Any] = {}
    if derive_json_map:
        for label, json_p_str in derive_json_map.items():
            d_res = derive_outcome_from_json_path(json_p_str)
            derived_details[label] = d_res
            outcome_map[label] = d_res["status"]
            if d_res["status"] != "passed":
                overall_ok = False

    if derive_junit_map:
        for label, xml_p_str in derive_junit_map.items():
            d_res = derive_outcome_from_junit_path(xml_p_str)
            derived_details[label] = d_res
            outcome_map[label] = d_res["status"]
            if d_res["status"] != "passed":
                overall_ok = False

    if args.derive_stage_outcomes_from_report:
        st_outcomes, st_errors = derive_stage_outcomes_from_validation_report(
            args.derive_stage_outcomes_from_report
        )
        derived_details["validation_report_stages"] = {
            "stage_outcomes": st_outcomes,
            "errors": st_errors,
        }
        if not st_outcomes:
            overall_ok = False
        for st_id, st_val in st_outcomes.items():
            outcome_map[st_id] = st_val
            if st_val != "passed":
                overall_ok = False

    if derived_details:
        output["derived_outcomes"] = derived_details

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
