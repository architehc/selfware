#!/usr/bin/env python3
"""Verify Mobile Substrate Repository Contracts & MS8 Artifact-Hash-Bound Evidence (`P1 #9`).

Enforces 1:1 correspondence between shipped mobile code, documentation, CI workflows,
and executed simulator/emulator/device receipts (`formal/MobileSubstrateP0P1SafetyInvariants.lean` `MS8`,
`AGENTS.md` Rules 3 & 4 — Measured, Honest Status, Fail-Closed):

  1. C99 & JNI ABI Surface Parity:
     - Byte-for-byte identity between `crates/selfware-mobile/include/selfware_mobile.h`
       and `mobile/ios/SelfwareSubstrate/Sources/CSelfwareMobile/include/c_selfware_mobile.h`.
     - Exact symbol-set and count parity (`150` `sw_mobile_*` C99 exports) against Rust
       `#[no_mangle] pub [unsafe] extern "C" fn sw_mobile_*` definitions in
       `crates/selfware-mobile/src/`.
     - Exact `JNIEXPORT ... JNICALL Java_design_selfware_substrate_bridge_SelfwareCoreJni_*`
       export count (`115` unique symbols) in
       `mobile/android/SelfwareSubstrate/app/src/main/cpp/selfware_jni.c`.
     - Exact correspondence with the C99 and JNI export counts documented in `mobile/README.md`
       (rejecting stale legacy counts).
  2. Native iOS Deployment Target (`>= 17.0`):
     - Verifies `iOS: "17.0"`, `IPHONEOS_DEPLOYMENT_TARGET: "17.0"`, and every target
       `deploymentTarget` in `mobile/ios/SelfwareSubstrateApp/project.yml` is `>= 17.0`.
     - Inspects `mobile/ios/SelfwareSubstrate/Package.swift` (`.iOS(.vN)`), reporting the
       exact `Package.swift` major version honestly and enforcing `N >= 17` whenever
       `require_package_swift_ios17=True` (`--require-package-swift-ios17`).
  3. Release Version Alignment (`0.9.26`):
     - Verifies `version = "0.9.26"` in root `Cargo.toml`, `MARKETING_VERSION: "0.9.26"` in
       `mobile/ios/SelfwareSubstrateApp/project.yml`, `versionName = "0.9.26"` in
       `mobile/android/SelfwareSubstrate/app/build.gradle.kts`, and `v0.9.26` in `mobile/README.md`.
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
import struct
import subprocess
import sys
import zipfile
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple, Union

SCHEMA_VERSION = "selfware.mobile_artifact_bound_evidence.v2"

EXPECTED_C99_SYMBOL_COUNT = 150
EXPECTED_JNI_SYMBOL_COUNT = 115
EXPECTED_RELEASE_VERSION = "0.9.26"
MIN_IOS_MAJOR_VERSION = 17

CANONICAL_FOUR_ARTIFACTS: Tuple[str, ...] = (
    "apk",
    "android_test_apk",
    "ipa",
    "xcframework",
)

CANONICAL_ANDROID_SUITES: Tuple[str, ...] = (
    "android_unit_tests",
    "android_instrumentation",
)
CANONICAL_IOS_XCFRAMEWORK_SUITES: Tuple[str, ...] = (
    "ios_unit_tests",
)
CANONICAL_IOS_RELEASE_SUITES: Tuple[str, ...] = (
    "ios_unit_tests",
    "ios_ui_tests",
)
CANONICAL_RUST_RELEASE_SUITES: Tuple[str, ...] = (
    "rust_mobile_core",
)
OPTIONAL_CANONICAL_SUITES: Tuple[str, ...] = (
    "macos_preview",
    "browserstack_device_matrix",
)
ALL_CANONICAL_SUITE_IDS: Tuple[str, ...] = (
    "rust_mobile_core",
    "macos_preview",
    "android_unit_tests",
    "android_instrumentation",
    "ios_unit_tests",
    "ios_ui_tests",
    "browserstack_device_matrix",
)

ALLOWED_EXPLICIT_IGNORED_BENCHMARKS: Tuple[str, ...] = (
    "bench_matvec_batch_q8_0_b8_vs_b1_speedup",
    "bench_kv_compression_and_flash_attention_matrix",
)
_IGNORED_BENCHMARK_ALLOWED_SUITES: Tuple[str, ...] = (
    "rust_mobile_core",
)

_GIT_SHA40_LOWER_RE = re.compile(r"^[0-9a-f]{40}$")
_ZERO_GIT_SHA40 = "0" * 40
_NON_CARGO_ZERO_TEST_LOG_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\bOK\s*\(\s*0\s+tests?\s*\)", re.IGNORECASE),
    re.compile(r"\bTests\s+run:\s*0\b", re.IGNORECASE),
    re.compile(r"\bExecuted\s+0\s+tests?\b", re.IGNORECASE),
)
_CARGO_ZERO_PASSED_SNIPPET_RE = re.compile(r"\btest\s+result:\s+\w+\.\s+0\s+passed;", re.IGNORECASE)
_ZERO_TEST_LOG_PATTERNS: Tuple[re.Pattern[str], ...] = _NON_CARGO_ZERO_TEST_LOG_PATTERNS + (
    _CARGO_ZERO_PASSED_SNIPPET_RE,
)
_CARGO_IGNORED_LINE_RE = re.compile(
    r"^\s*test\s+([A-Za-z0-9_:]+)\s+\.\.\.\s+ignored(?:\s*,.*)?$",
    re.MULTILINE,
)
_CARGO_SUMMARY_LINE_RE = re.compile(
    r"test\s+result:\s+\w+\.\s+(\d+)\s+passed;\s+(\d+)\s+failed;\s+(\d+)\s+ignored;\s+(\d+)\s+measured;\s+(\d+)\s+filtered\s+out"
)
_APK_SIG_BLOCK_MAGIC = b"APK Sig Block 42"
_APK_SIG_SCHEME_V2_ID = 0x7109871A
_APK_SIG_SCHEME_V3_ID = 0xF05368C0
_APK_SIG_SCHEME_V31_ID = 0x1B93AD61

DECISION_CERTIFIED_RELEASE = "certified_artifact_bound_release"
DECISION_VERIFIED_CI_SUBSET = "verified_ci_artifact_bound_subset"
DECISION_BLOCKED_MISSING_DIGEST = "blocked_missing_or_empty_digest"
DECISION_BLOCKED_HASH_MISMATCH = "blocked_artifact_hash_mismatch"
DECISION_BLOCKED_FAILED_SUITE = "blocked_failed_verification_suite"

EVIDENCE_TIER_HOST = "host_evidence"
EVIDENCE_TIER_PHYSICAL_DEVICE = "physical_device_certification"

CANONICAL_SIX_POSITIVE_PATHS: Tuple[str, ...] = (
    "enrolled_root_attestation",
    "desktop_signed_approvals",
    "delayed_permission_cancellation",
    "crash_safe_rollback",
    "process_restart_recovery",
    "complete_erasure",
)

_EMULATOR_OR_SIMULATOR_TOKENS: Tuple[str, ...] = (
    "simulator",
    "iphonesimulator",
    "sdk_gphone",
    "emulator",
    "ranchu",
    "goldfish",
    "testavd",
    "generic_x86",
    "generic_arm64",
    "vbox",
)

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
    """Verify `nm -gU` / `nm -D --defined-only` output exports all 150 declared `sw_mobile_*` C99 symbols."""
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
    """Verify `0.9.26` release version alignment across `Cargo.toml`, `crates/selfware-mobile/Cargo.toml`, `project.yml`, `build.gradle.kts`, and `mobile/README.md`."""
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


def is_valid_git_sha40(value: Any) -> bool:
    """Return True iff `value` is an exact 40-lowercase-hex non-zero Git commit SHA (`MC-1`)."""
    if not isinstance(value, str):
        return False
    if value != value.strip():
        return False
    if not value or value == _ZERO_GIT_SHA40:
        return False
    if "$" in value or "{" in value or "}" in value:
        return False
    return bool(_GIT_SHA40_LOWER_RE.match(value))


def required_canonical_suites_for_artifacts(required_artifacts: Sequence[str]) -> Tuple[str, ...]:
    """Determine the required canonical verification suite IDs for `required_artifacts` (`MC-1`)."""
    req_norm = tuple(normalize_artifact_key(k) for k in required_artifacts)
    is_full_four = set(req_norm) >= set(CANONICAL_FOUR_ARTIFACTS)
    ordered: List[str] = []
    if is_full_four:
        ordered.extend(CANONICAL_RUST_RELEASE_SUITES)
    if "apk" in req_norm or "android_test_apk" in req_norm:
        ordered.extend(CANONICAL_ANDROID_SUITES)
    if "ipa" in req_norm:
        ordered.extend(CANONICAL_IOS_RELEASE_SUITES)
    elif "xcframework" in req_norm:
        ordered.extend(CANONICAL_IOS_XCFRAMEWORK_SUITES)
    deduped: List[str] = []
    for item in ordered:
        if item not in deduped:
            deduped.append(item)
    return tuple(deduped)


def _read_u32_len_prefixed(buf: bytes, offset: int) -> Tuple[bytes, int]:
    if offset + 4 > len(buf):
        raise ValueError("apk_sig_block_truncated_u32_prefix")
    length = struct.unpack_from("<I", buf, offset)[0]
    end = offset + 4 + length
    if end > len(buf):
        raise ValueError("apk_sig_block_truncated_payload")
    return buf[offset + 4 : end], end


def extract_apk_signing_cert_sha256(apk_path: Union[str, os.PathLike[str]]) -> Optional[str]:
    """Extract Signer #1 X.509 DER certificate SHA-256 from APK Signature Scheme v2/v3 or META-INF (`MC-2`).

    Returns `None` only when the archive carries no embedded signing block / META-INF certificate;
    raises `ValueError` on symlinked, missing, or corrupt signing block structures.
    """
    p = pathlib.Path(apk_path)
    if p.is_symlink():
        raise ValueError(f"symlink_apk_rejected:{p}")
    if not p.is_file():
        raise ValueError(f"missing_apk_file:{p}")
    data = p.read_bytes()
    if len(data) < 22:
        return None

    # Locate ZIP End of Central Directory (EOCD) record (`PK\x05\x06`)
    max_comment = min(len(data), 22 + 65535)
    tail = data[len(data) - max_comment :]
    eocd_rel = tail.rfind(b"PK\x05\x06")
    if eocd_rel != -1:
        eocd_pos = (len(data) - max_comment) + eocd_rel
        if eocd_pos + 20 <= len(data):
            cd_offset = struct.unpack_from("<I", data, eocd_pos + 16)[0]
            if 32 <= cd_offset <= eocd_pos and data[cd_offset - 16 : cd_offset] == _APK_SIG_BLOCK_MAGIC:
                footer_size = struct.unpack_from("<Q", data, cd_offset - 24)[0]
                block_start = cd_offset - 8 - footer_size
                if block_start < 0 or block_start + 8 > cd_offset - 24:
                    raise ValueError("apk_sig_block_invalid_bounds")
                header_size = struct.unpack_from("<Q", data, block_start)[0]
                if header_size != footer_size:
                    raise ValueError("apk_sig_block_size_mismatch")
                pairs_buf = data[block_start + 8 : cd_offset - 24]
                pos = 0
                scheme_payloads: Dict[int, bytes] = {}
                while pos < len(pairs_buf):
                    if pos + 12 > len(pairs_buf):
                        raise ValueError("apk_sig_block_pair_truncated")
                    pair_len = struct.unpack_from("<Q", pairs_buf, pos)[0]
                    pos += 8
                    if pair_len < 4 or pos + pair_len > len(pairs_buf):
                        raise ValueError("apk_sig_block_pair_length_invalid")
                    pair_id = struct.unpack_from("<I", pairs_buf, pos)[0]
                    scheme_payloads[pair_id] = pairs_buf[pos + 4 : pos + pair_len]
                    pos += pair_len
                for scheme_id in (_APK_SIG_SCHEME_V31_ID, _APK_SIG_SCHEME_V3_ID, _APK_SIG_SCHEME_V2_ID):
                    if scheme_id in scheme_payloads:
                        signers, _ = _read_u32_len_prefixed(scheme_payloads[scheme_id], 0)
                        first_signer, _ = _read_u32_len_prefixed(signers, 0)
                        signed_data, _ = _read_u32_len_prefixed(first_signer, 0)
                        _, after_digests = _read_u32_len_prefixed(signed_data, 0)
                        certs_buf, _ = _read_u32_len_prefixed(signed_data, after_digests)
                        first_cert_der, _ = _read_u32_len_prefixed(certs_buf, 0)
                        if not first_cert_der:
                            raise ValueError("apk_sig_block_empty_certificate")
                        return hashlib.sha256(first_cert_der).hexdigest()

    # Fallback: check META-INF/*.RSA / *.EC / *.DSA / *.DER inside valid ZIP archives
    if zipfile.is_zipfile(p):
        with zipfile.ZipFile(p, "r") as zf:
            cert_entries = sorted(
                name
                for name in zf.namelist()
                if name.upper().startswith("META-INF/")
                and name.upper().endswith((".RSA", ".EC", ".DSA", ".DER", ".CRT"))
            )
            if cert_entries:
                cert_blob = zf.read(cert_entries[0])
                if cert_blob:
                    return hashlib.sha256(cert_blob).hexdigest()
    return None


def parse_cargo_test_log_accounting(log_text: str) -> Dict[str, Any]:
    """Parse `cargo test` output for strict `MC-7` ignored-test & zero-filter accounting."""
    clean_text = re.sub(r"\x1b\[[0-9;]*[A-Za-z]", "", log_text)
    suites = 0
    passed = 0
    failed = 0
    ignored = 0
    filtered_out = 0
    for m in _CARGO_SUMMARY_LINE_RE.finditer(clean_text):
        suites += 1
        passed += int(m.group(1))
        failed += int(m.group(2))
        ignored += int(m.group(3))
        filtered_out += int(m.group(5))

    observed_ignored_names = [m.group(1) for m in _CARGO_IGNORED_LINE_RE.finditer(clean_text)]
    explicit_benchmarks: List[str] = []
    unexpected_ignored: List[str] = []
    seen_leaves: Set[str] = set()
    for full_name in observed_ignored_names:
        leaf = full_name.rsplit("::", 1)[-1]
        if leaf in ALLOWED_EXPLICIT_IGNORED_BENCHMARKS and leaf not in seen_leaves:
            seen_leaves.add(leaf)
            explicit_benchmarks.append(full_name)
        else:
            unexpected_ignored.append(full_name)

    errors: List[str] = []
    if suites <= 0 or passed <= 0:
        errors.append(f"no_passing_cargo_tests:suites={suites},passed={passed}")
    if failed > 0:
        errors.append(f"cargo_test_failures:{failed}")
    if filtered_out > 0:
        errors.append(f"cargo_test_filtered_out_forbidden:{filtered_out}")
    if unexpected_ignored:
        joined_unexp = ",".join(unexpected_ignored)
        errors.append(f"unexpected_ignored_tests:{joined_unexp}")
    if ignored != len(explicit_benchmarks):
        errors.append(
            f"ignored_count_mismatch:summary_ignored={ignored},explicit_benchmarks={len(explicit_benchmarks)}"
        )

    return {
        "ok": len(errors) == 0,
        "suites": suites,
        "executed_tests": passed,
        "failed_tests": failed,
        "ignored_tests": ignored,
        "filtered_out_tests": filtered_out,
        "explicit_ignored_benchmarks": explicit_benchmarks,
        "unexpected_ignored_tests": unexpected_ignored,
        "errors": errors,
    }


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


def _log_contains_zero_executed_tests(text: str) -> bool:
    clean_text = re.sub(r"\x1b\[[0-9;]*[A-Za-z]", "", text)
    if any(pat.search(clean_text) is not None for pat in _NON_CARGO_ZERO_TEST_LOG_PATTERNS):
        return True
    cargo_summaries = list(_CARGO_SUMMARY_LINE_RE.finditer(clean_text))
    if cargo_summaries:
        total_cargo_passed = sum(int(m.group(1)) for m in cargo_summaries)
        return total_cargo_passed <= 0
    return _CARGO_ZERO_PASSED_SNIPPET_RE.search(clean_text) is not None


def _validate_suite_ignored_accounting(
    suite_id: str,
    entry: Mapping[str, Any],
    prefix: str,
    checked: Dict[str, Any],
    failures: List[str],
) -> None:
    """Enforce explicit `ignored_tests` & `explicit_ignored_benchmarks` accounting (`MC-7`)."""
    if "filtered_out_tests" in entry:
        fo_val = entry["filtered_out_tests"]
        checked[f"{prefix}filtered_out_tests"] = fo_val
        fo_int = _as_strict_int(fo_val)
        if fo_int is None or fo_int != 0:
            failures.append(f"{prefix}filtered_out_tests_forbidden={fo_val!r}")

    if "unexpected_ignored_tests" in entry:
        unexp = entry["unexpected_ignored_tests"]
        checked[f"{prefix}unexpected_ignored_tests"] = unexp
        if not isinstance(unexp, Sequence) or isinstance(unexp, (str, bytes)) or len(unexp) > 0:
            failures.append(f"{prefix}unexpected_ignored_tests={unexp!r}")

    if "ignored_tests" not in entry:
        failures.append(f"{prefix}missing_ignored_tests_accounting")
        return

    ign_raw = entry["ignored_tests"]
    checked[f"{prefix}ignored_tests"] = ign_raw
    ign_int = _as_strict_int(ign_raw)
    if ign_int is None or ign_int < 0:
        failures.append(f"{prefix}invalid_ignored_tests={ign_raw!r}")
        return

    raw_benches = entry.get("explicit_ignored_benchmarks", [])
    if not isinstance(raw_benches, Sequence) or isinstance(raw_benches, (str, bytes)):
        failures.append(f"{prefix}invalid_explicit_ignored_benchmarks_container")
        return

    bench_list: List[str] = []
    seen_leaves: Set[str] = set()
    for item in raw_benches:
        if not isinstance(item, str) or not item.strip():
            failures.append(f"{prefix}invalid_explicit_ignored_benchmark_entry={item!r}")
            continue
        clean_name = item.strip()
        leaf = clean_name.rsplit("::", 1)[-1]
        if suite_id not in _IGNORED_BENCHMARK_ALLOWED_SUITES:
            failures.append(f"{prefix}ignored_benchmark_not_permitted_for_suite:{clean_name}")
            continue
        if leaf not in ALLOWED_EXPLICIT_IGNORED_BENCHMARKS:
            failures.append(f"{prefix}unexpected_ignored_test:{clean_name}")
            continue
        if leaf in seen_leaves:
            failures.append(f"{prefix}duplicate_explicit_ignored_benchmark:{clean_name}")
            continue
        seen_leaves.add(leaf)
        bench_list.append(clean_name)

    checked[f"{prefix}explicit_ignored_benchmarks"] = bench_list
    if ign_int != len(bench_list):
        failures.append(
            f"{prefix}unaccounted_ignored_tests:ignored_tests={ign_int},explicit_ignored_benchmarks={len(bench_list)}"
        )


def _expected_artifact_keys_for_suite(
    suite_id: str,
    available_digests: Mapping[str, str],
) -> Tuple[str, ...]:
    if suite_id in ("android_unit_tests", "android_instrumentation"):
        if "apk" in available_digests:
            return ("apk",)
        if "android_test_apk" in available_digests:
            return ("android_test_apk",)
    elif suite_id == "ios_unit_tests":
        if "xcframework" in available_digests:
            return ("xcframework",)
        if "ipa" in available_digests:
            return ("ipa",)
    elif suite_id == "ios_ui_tests":
        if "ipa" in available_digests:
            return ("ipa",)
        if "xcframework" in available_digests:
            return ("xcframework",)
    elif suite_id in ("rust_mobile_core", "macos_preview"):
        if "xcframework" in available_digests:
            return ("xcframework", "apk") if "apk" in available_digests else ("xcframework",)
        if "apk" in available_digests:
            return ("apk",)
    return tuple(available_digests.keys())


def _evaluate_receipt_provenance_and_suites(
    receipt_dict: Mapping[str, Any],
    *,
    required_artifacts: Sequence[str],
    disk_digests: Mapping[str, str],
    disk_apk_cert_sha256: Optional[str],
    expected_git_sha: Optional[str] = None,
    suite_log_paths: Optional[Mapping[str, Union[str, os.PathLike[str]]]] = None,
    required_suites_override: Optional[Sequence[str]] = None,
) -> Tuple[bool, str, List[str], Dict[str, Any]]:
    """Enforce `MC-1`, `MC-2`, and `MC-7` provenance, canonical suites, log digests, and ignored-test gates."""
    checked: Dict[str, Any] = {}
    missing_digest_errors: List[str] = []
    hash_mismatch_errors: List[str] = []
    suite_failures: List[str] = []

    _check_execution_mapping_honesty(receipt_dict, "", checked, suite_failures)

    # 1. Exact 40-lowercase-hex git_sha check (MC-1)
    raw_git_sha = receipt_dict.get("git_sha")
    raw_git_commit = receipt_dict.get("git_commit")
    if raw_git_sha is None and raw_git_commit is not None:
        raw_git_sha = raw_git_commit
    if raw_git_sha is not None and raw_git_commit is not None and raw_git_sha != raw_git_commit:
        suite_failures.append(f"conflicting_git_sha_fields:git_sha={raw_git_sha!r},git_commit={raw_git_commit!r}")
    checked["git_sha"] = raw_git_sha
    if not is_valid_git_sha40(raw_git_sha):
        suite_failures.append(f"invalid_or_placeholder_git_sha:{raw_git_sha!r}")
    elif expected_git_sha is not None:
        if not is_valid_git_sha40(expected_git_sha):
            suite_failures.append(f"invalid_expected_git_sha:{expected_git_sha!r}")
        elif raw_git_sha != expected_git_sha:
            suite_failures.append(f"git_sha_mismatch:receipt={raw_git_sha},expected={expected_git_sha}")

    # Top-level boolean / string summary fields, if present, must also be honest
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
                suite_failures.append(f"{bk}={val!r}")

    if "passed" in receipt_dict and isinstance(receipt_dict["passed"], bool):
        val = receipt_dict["passed"]
        checked["passed"] = val
        if val is not True:
            suite_failures.append(f"passed={val!r}")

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
                suite_failures.append(f"{sk}={val!r}")

    # Reject any non-canonical suite names in `outcomes` if present
    outcomes_map = receipt_dict.get("outcomes")
    if outcomes_map is not None:
        if not isinstance(outcomes_map, Mapping) or len(outcomes_map) == 0:
            suite_failures.append("empty_or_invalid_outcomes_mapping")
        else:
            for name, val in outcomes_map.items():
                s_name = str(name).strip()
                checked[f"outcomes.{s_name}"] = val
                if s_name not in ALL_CANONICAL_SUITE_IDS:
                    suite_failures.append(f"non_canonical_suite_id_in_outcomes:{s_name}")
                if not _is_passed_value(val):
                    suite_failures.append(f"outcomes.{s_name}={val!r}")

    # 2. Canonical `suites` mapping required (MC-1)
    suites_obj = receipt_dict.get("suites")
    if not isinstance(suites_obj, Mapping) or len(suites_obj) == 0:
        suite_failures.append("missing_or_empty_canonical_suites_mapping")
        return False, DECISION_BLOCKED_FAILED_SUITE, suite_failures, checked

    default_required_suites = required_canonical_suites_for_artifacts(required_artifacts)
    req_norm_set = {normalize_artifact_key(k) for k in required_artifacts}
    is_full_four = req_norm_set >= set(CANONICAL_FOUR_ARTIFACTS)
    if required_suites_override is not None:
        cleaned_req_suites = tuple(str(s).strip() for s in required_suites_override if str(s).strip())
        if not cleaned_req_suites:
            suite_failures.append("empty_required_suites_forbidden")
        for s_req in cleaned_req_suites:
            if s_req not in ALL_CANONICAL_SUITE_IDS:
                suite_failures.append(f"non_canonical_required_suite_id:{s_req}")
        if is_full_four:
            for canon_req in default_required_suites:
                if canon_req not in cleaned_req_suites:
                    suite_failures.append(f"full_release_cannot_omit_required_canonical_suite:{canon_req}")
        required_suites = cleaned_req_suites
    else:
        required_suites = default_required_suites
    checked["required_canonical_suites"] = list(required_suites)

    for raw_suite_name in suites_obj.keys():
        suite_name = str(raw_suite_name).strip()
        if suite_name not in ALL_CANONICAL_SUITE_IDS:
            suite_failures.append(f"non_canonical_suite_id:{suite_name}")

    for req_suite in required_suites:
        if req_suite not in suites_obj:
            suite_failures.append(f"missing_required_canonical_suite:{req_suite}")

    # Extract receipt APK signing certificate digest if APK is required (MC-2)
    req_norm = tuple(normalize_artifact_key(k) for k in required_artifacts)
    receipt_apk_cert_sha: Optional[str] = None
    if "apk" in req_norm:
        art_container = receipt_dict.get("artifacts")
        if isinstance(art_container, Mapping):
            for raw_k, raw_v in art_container.items():
                if normalize_artifact_key(str(raw_k)) == "apk" and isinstance(raw_v, Mapping):
                    cand = raw_v.get("signing_cert_sha256")
                    if cand is not None:
                        receipt_apk_cert_sha = str(cand).strip().lower() if isinstance(cand, str) else ""
        if receipt_apk_cert_sha is None and "apk_signing_cert_sha256" in receipt_dict:
            cand_top = receipt_dict.get("apk_signing_cert_sha256")
            receipt_apk_cert_sha = str(cand_top).strip().lower() if isinstance(cand_top, str) else ""

        if disk_apk_cert_sha256 is not None:
            if not is_valid_nonzero_sha256(receipt_apk_cert_sha):
                missing_digest_errors.append("missing_or_placeholder_apk_signing_cert_sha256")
            elif receipt_apk_cert_sha != disk_apk_cert_sha256:
                hash_mismatch_errors.append(
                    f"apk_signing_cert_sha256_mismatch:staged={disk_apk_cert_sha256},receipt={receipt_apk_cert_sha}"
                )
        elif receipt_apk_cert_sha is not None and not is_valid_nonzero_sha256(receipt_apk_cert_sha):
            missing_digest_errors.append("invalid_apk_signing_cert_sha256")

    norm_log_paths: Dict[str, pathlib.Path] = {}
    if suite_log_paths:
        for sk_name, sp_val in suite_log_paths.items():
            norm_log_paths[str(sk_name).strip()] = pathlib.Path(sp_val)

    for raw_name, val in suites_obj.items():
        suite_id = str(raw_name).strip()
        label = f"suites.{suite_id}"
        if not isinstance(val, Mapping):
            checked[label] = val
            suite_failures.append(f"{label}_must_be_structured_mapping")
            continue

        raw_v = val.get("outcome", val.get("status", val.get("passed")))
        checked[label] = raw_v
        if not _is_passed_value(raw_v):
            suite_failures.append(f"{label}={raw_v!r}")

        _check_execution_mapping_honesty(val, f"{label}.", checked, suite_failures)

        # Require executed_tests > 0 explicitly (MC-1)
        if "executed_tests" not in val:
            suite_failures.append(f"{label}.missing_executed_tests")
        else:
            exec_int = _as_strict_int(val.get("executed_tests"))
            if exec_int is None or exec_int <= 0:
                suite_failures.append(f"{label}.executed_tests={val.get('executed_tests')!r}")

        for text_field in ("session_log", "summary", "details"):
            t_val = val.get(text_field)
            if isinstance(t_val, str) and _log_contains_zero_executed_tests(t_val):
                suite_failures.append(f"{label}.{text_field}_reports_zero_executed_tests")

        # Require explicit ignored_tests & explicit_ignored_benchmarks accounting (MC-7)
        _validate_suite_ignored_accounting(suite_id, val, f"{label}.", checked, suite_failures)

        # Require non-empty 64-hex artifact_sha256 bound to the verified artifact digest (MC-1 & MC-2)
        suite_art_raw = val.get("artifact_sha256")
        if not is_valid_nonzero_sha256(suite_art_raw):
            missing_digest_errors.append(f"{label}.missing_or_placeholder_artifact_sha256")
        else:
            suite_art_hex = str(suite_art_raw).strip().lower()
            expected_art_keys = _expected_artifact_keys_for_suite(suite_id, disk_digests)
            allowed_digests = {disk_digests[k] for k in expected_art_keys if k in disk_digests}
            if allowed_digests and suite_art_hex not in allowed_digests:
                hash_mismatch_errors.append(
                    f"{label}.artifact_sha256_mismatch:got={suite_art_hex},expected_one_of={sorted(allowed_digests)}"
                )

        # Android instrumentation 1:1 tested-APK vs staged-APK & signing cert binding (MC-2)
        if suite_id == "android_instrumentation" and "apk" in disk_digests:
            tested_apk_raw = val.get("tested_apk_sha256", val.get("artifact_sha256"))
            if not is_valid_nonzero_sha256(tested_apk_raw):
                missing_digest_errors.append(f"{label}.missing_or_placeholder_tested_apk_sha256")
            else:
                tested_apk_hex = str(tested_apk_raw).strip().lower()
                if tested_apk_hex != disk_digests["apk"]:
                    hash_mismatch_errors.append(
                        f"{label}.tested_apk_sha256_mismatch:staged={disk_digests['apk']},tested={tested_apk_hex}"
                    )

            tested_cert_raw = val.get("tested_signing_cert_sha256")
            expected_cert = disk_apk_cert_sha256 or (
                receipt_apk_cert_sha if is_valid_nonzero_sha256(receipt_apk_cert_sha) else None
            )
            if expected_cert is not None:
                if tested_cert_raw is None:
                    missing_digest_errors.append(f"{label}.missing_tested_signing_cert_sha256")
                elif not is_valid_nonzero_sha256(tested_cert_raw):
                    missing_digest_errors.append(f"{label}.invalid_tested_signing_cert_sha256")
                elif str(tested_cert_raw).strip().lower() != expected_cert:
                    hash_mismatch_errors.append(
                        f"{label}.tested_signing_cert_sha256_mismatch:expected={expected_cert},tested={str(tested_cert_raw).strip().lower()}"
                    )

            if "android_test_apk" in disk_digests and "test_artifact_sha256" in val:
                t_art_raw = val.get("test_artifact_sha256")
                if not is_valid_nonzero_sha256(t_art_raw):
                    missing_digest_errors.append(f"{label}.invalid_test_artifact_sha256")
                elif str(t_art_raw).strip().lower() != disk_digests["android_test_apk"]:
                    hash_mismatch_errors.append(
                        f"{label}.test_artifact_sha256_mismatch:staged={disk_digests['android_test_apk']},receipt={str(t_art_raw).strip().lower()}"
                    )

        # Require non-empty 64-hex executed_log_sha256 & verify on-disk log when provided (MC-1)
        log_sha_raw = val.get("executed_log_sha256")
        if not is_valid_nonzero_sha256(log_sha_raw):
            missing_digest_errors.append(f"{label}.missing_or_placeholder_executed_log_sha256")
        else:
            log_sha_hex = str(log_sha_raw).strip().lower()
            checked[f"{label}.executed_log_sha256"] = log_sha_hex
            if suite_id in norm_log_paths:
                lp = norm_log_paths[suite_id]
                try:
                    disk_log_sha, _ = _sha256_regular_file(lp)
                except ValueError as exc:
                    missing_digest_errors.append(f"{label}.invalid_executed_log_file:{exc}")
                else:
                    if disk_log_sha != log_sha_hex:
                        hash_mismatch_errors.append(
                            f"{label}.executed_log_sha256_mismatch:disk={disk_log_sha},receipt={log_sha_hex}"
                        )
                    else:
                        log_text = lp.read_text(encoding="utf-8", errors="replace")
                        if _log_contains_zero_executed_tests(log_text):
                            suite_failures.append(f"{label}.executed_log_contains_zero_tests")
                        if suite_id == "rust_mobile_core" and "test result:" in log_text:
                            cargo_acc = parse_cargo_test_log_accounting(log_text)
                            if not cargo_acc["ok"]:
                                for cerr in cargo_acc["errors"]:
                                    suite_failures.append(f"{label}.cargo_log_{cerr}")

    sessions = receipt_dict.get("sessions")
    if isinstance(sessions, Sequence) and not isinstance(sessions, (str, bytes)):
        if len(sessions) == 0:
            suite_failures.append("empty_sessions_list")
        for idx, sess in enumerate(sessions):
            label = f"sessions[{idx}]"
            if isinstance(sess, Mapping):
                raw_v = sess.get("outcome", sess.get("status", sess.get("passed")))
                _check_execution_mapping_honesty(sess, f"{label}.", checked, suite_failures)
            else:
                raw_v = sess
            checked[label] = raw_v
            if not _is_passed_value(raw_v):
                suite_failures.append(f"{label}={raw_v!r}")

    if hash_mismatch_errors:
        return False, DECISION_BLOCKED_HASH_MISMATCH, hash_mismatch_errors, checked
    if missing_digest_errors:
        return False, DECISION_BLOCKED_MISSING_DIGEST, missing_digest_errors, checked
    if suite_failures:
        return False, DECISION_BLOCKED_FAILED_SUITE, suite_failures, checked
    return True, "", [], checked


def verify_physical_device_positive_paths_receipt(
    platform_receipt: Mapping[str, Any],
    *,
    expected_platform: str,
    expected_artifact_sha256: Optional[str] = None,
    expected_git_sha: Optional[str] = None,
) -> Dict[str, Any]:
    """Fail-closed verifier for physical iOS or physical Android 6-positive-path hardware receipts.

    Simulator, Android Emulator (`TestAVD` / `ranchu` / `sdk_gphone`), and Host-JNI/JVM runs are
    strictly rejected here so they remain labeled `host_evidence` (`AGENTS.md` Rule 3).
    """
    norm_expected = expected_platform.strip().lower()
    if norm_expected not in ("ios", "android"):
        return {
            "ok": False,
            "platform": norm_expected,
            "evidence_tier": EVIDENCE_TIER_HOST,
            "errors": [f"unsupported_expected_platform:{expected_platform!r}"],
        }
    if not isinstance(platform_receipt, Mapping):
        return {
            "ok": False,
            "platform": norm_expected,
            "evidence_tier": EVIDENCE_TIER_HOST,
            "errors": [f"{norm_expected}_physical_receipt_not_a_mapping"],
        }

    errors: List[str] = []
    rec_tier = str(platform_receipt.get("evidence_tier", "")).strip().lower()
    if rec_tier != EVIDENCE_TIER_PHYSICAL_DEVICE:
        errors.append(f"{norm_expected}_invalid_evidence_tier:{rec_tier!r}")

    rec_platform = str(platform_receipt.get("platform", "")).strip().lower()
    allowed_platforms = ("ios", "ipados") if norm_expected == "ios" else ("android",)
    if rec_platform not in allowed_platforms:
        errors.append(f"{norm_expected}_platform_mismatch:{rec_platform!r}")

    if expected_git_sha is not None:
        rec_git = platform_receipt.get("git_sha")
        if not is_valid_git_sha40(rec_git):
            errors.append(f"{norm_expected}_invalid_or_missing_git_sha:{rec_git!r}")
        elif str(rec_git) != expected_git_sha:
            errors.append(f"{norm_expected}_git_sha_mismatch:expected={expected_git_sha},got={rec_git}")

    device_model = str(platform_receipt.get("device_model", "")).strip()
    os_version = str(platform_receipt.get("os_version", "")).strip()
    hw_ident = str(platform_receipt.get("hardware_identifier", "")).strip()
    if not device_model or not os_version:
        errors.append(f"{norm_expected}_missing_device_model_or_os_version")

    combined_hw_str = f"{device_model} {os_version} {hw_ident}".lower()
    for sim_tok in _EMULATOR_OR_SIMULATOR_TOKENS:
        if sim_tok in combined_hw_str:
            errors.append(f"{norm_expected}_simulator_or_emulator_hardware_rejected:{sim_tok}")

    if norm_expected == "ios":
        is_sim = platform_receipt.get("is_simulator")
        if not (isinstance(is_sim, bool) and is_sim is False):
            errors.append(f"ios_is_simulator_must_be_false:{is_sim!r}")
        sep_ok = platform_receipt.get("secure_enclave_available")
        if not (isinstance(sep_ok, bool) and sep_ok is True):
            errors.append(f"ios_secure_enclave_available_must_be_true:{sep_ok!r}")
    else:
        is_emu = platform_receipt.get("is_emulator")
        if not (isinstance(is_emu, bool) and is_emu is False):
            errors.append(f"android_is_emulator_must_be_false:{is_emu!r}")
        hw_ks = platform_receipt.get("hardware_keystore_backed")
        if not (isinstance(hw_ks, bool) and hw_ks is True):
            errors.append(f"android_hardware_keystore_backed_must_be_true:{hw_ks!r}")

    prov = platform_receipt.get("session_provenance")
    if not isinstance(prov, Mapping):
        errors.append(f"{norm_expected}_missing_session_provenance")
    else:
        provider = str(prov.get("provider", "")).strip()
        session_ref = str(
            prov.get("session_id") or prov.get("build_id") or prov.get("device_udid") or prov.get("device_serial") or ""
        ).strip()
        if not provider or not session_ref:
            errors.append(f"{norm_expected}_incomplete_session_provenance")

    art_sha_raw = platform_receipt.get("artifact_sha256")
    if expected_artifact_sha256 is not None or art_sha_raw is not None:
        if not is_valid_nonzero_sha256(art_sha_raw):
            errors.append(f"{norm_expected}_missing_or_invalid_artifact_sha256")
        elif expected_artifact_sha256 is not None:
            got_art = str(art_sha_raw).strip().lower()
            exp_art = expected_artifact_sha256.strip().lower()
            if got_art != exp_art:
                errors.append(f"{norm_expected}_artifact_sha256_mismatch:expected={exp_art},got={got_art}")

    pos_paths = platform_receipt.get("positive_paths")
    verified_paths: Dict[str, bool] = {}
    if not isinstance(pos_paths, Mapping):
        errors.append(f"{norm_expected}_missing_positive_paths_mapping")
    else:
        for req_path in CANONICAL_SIX_POSITIVE_PATHS:
            entry = pos_paths.get(req_path)
            if not isinstance(entry, Mapping):
                verified_paths[req_path] = False
                errors.append(f"{norm_expected}_missing_positive_path:{req_path}")
                continue
            passed_val = entry.get("passed")
            detail_val = str(entry.get("detail", "")).strip()
            is_pass = isinstance(passed_val, bool) and passed_val is True
            verified_paths[req_path] = is_pass
            if not is_pass:
                errors.append(f"{norm_expected}_positive_path_not_passed:{req_path}={passed_val!r}")
            if not detail_val:
                errors.append(f"{norm_expected}_positive_path_missing_detail:{req_path}")

    ok = len(errors) == 0
    return {
        "ok": ok,
        "platform": norm_expected,
        "device_model": device_model,
        "os_version": os_version,
        "evidence_tier": EVIDENCE_TIER_PHYSICAL_DEVICE if ok else EVIDENCE_TIER_HOST,
        "verified_positive_paths": verified_paths,
        "errors": errors,
    }


def verify_dual_platform_physical_device_certification(
    ios_receipt: Optional[Mapping[str, Any]],
    android_receipt: Optional[Mapping[str, Any]],
    *,
    expected_ios_artifact_sha256: Optional[str] = None,
    expected_android_artifact_sha256: Optional[str] = None,
    expected_git_sha: Optional[str] = None,
) -> Dict[str, Any]:
    """Require BOTH physical iOS and physical Android 6-positive-path receipts for device certification."""
    errors: List[str] = []
    if ios_receipt is None:
        ios_res: Dict[str, Any] = {
            "ok": False,
            "platform": "ios",
            "evidence_tier": EVIDENCE_TIER_HOST,
            "errors": ["missing_physical_ios_receipt"],
        }
        errors.extend(ios_res["errors"])
    else:
        ios_res = verify_physical_device_positive_paths_receipt(
            ios_receipt,
            expected_platform="ios",
            expected_artifact_sha256=expected_ios_artifact_sha256,
            expected_git_sha=expected_git_sha,
        )
        errors.extend(ios_res["errors"])

    if android_receipt is None:
        android_res: Dict[str, Any] = {
            "ok": False,
            "platform": "android",
            "evidence_tier": EVIDENCE_TIER_HOST,
            "errors": ["missing_physical_android_receipt"],
        }
        errors.extend(android_res["errors"])
    else:
        android_res = verify_physical_device_positive_paths_receipt(
            android_receipt,
            expected_platform="android",
            expected_artifact_sha256=expected_android_artifact_sha256,
            expected_git_sha=expected_git_sha,
        )
        errors.extend(android_res["errors"])

    both_ok = bool(ios_res["ok"] and android_res["ok"])
    return {
        "ok": both_ok,
        "evidence_tier": EVIDENCE_TIER_PHYSICAL_DEVICE if both_ok else EVIDENCE_TIER_HOST,
        "physical_device_certified": both_ok,
        "required_positive_paths": list(CANONICAL_SIX_POSITIVE_PATHS),
        "ios": ios_res,
        "android": android_res,
        "errors": errors,
    }


def verify_receipt_bound_to_artifacts(
    receipt_dict: Mapping[str, Any],
    artifact_paths: Mapping[str, Union[str, os.PathLike[str]]],
    *,
    required_artifacts: Sequence[str] = CANONICAL_FOUR_ARTIFACTS,
    expected_git_sha: Optional[str] = None,
    suite_log_paths: Optional[Mapping[str, Union[str, os.PathLike[str]]]] = None,
    required_suites: Optional[Sequence[str]] = None,
    physical_ios_receipt: Optional[Mapping[str, Any]] = None,
    physical_android_receipt: Optional[Mapping[str, Any]] = None,
    require_physical_device_certification: bool = False,
) -> Dict[str, Any]:
    """Fail-closed Lean `MS8` + `MC-1`/`MC-2`/`MC-7` validator binding executed test receipts to on-disk artifact SHA-256 digests.

    Precedence matches `evaluateReleaseSignOff` in `formal/MobileSubstrateP0P1SafetyInvariants.lean`:
      1. Any missing, unreadable, empty, symlinked, zero, or placeholder SHA-256 digest
         across `required_artifacts`, `artifact_sha256`, or `executed_log_sha256`
         -> `blocked_missing_or_empty_digest`.
      2. Any SHA-256 mismatch between `receipt_dict` and live on-disk `artifact_paths`,
         `tested_apk_sha256`, `signing_cert_sha256`, or `executed_log_sha256`
         -> `blocked_artifact_hash_mismatch`.
      3. Invalid/placeholder `git_sha`, non-canonical/bogus suite names, missing required
         canonical suites for the target platform, `executed_tests <= 0` / `"OK (0 tests)"`,
         unaccounted or unexpected `ignored_tests`, or non-`passed` outcome
         -> `blocked_failed_verification_suite`.
      4. All 4 canonical mobile artifacts matched & all canonical suites passed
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
    disk_apk_cert_sha256: Optional[str] = None

    for key in all_keys_to_check:
        if key not in norm_paths:
            missing_or_invalid_errors.append(f"missing_artifact_path_for:{key}")
            continue
        try:
            disk_sha = compute_artifact_sha256(norm_paths[key])
            disk_digests[key] = disk_sha
            if key == "apk":
                disk_apk_cert_sha256 = extract_apk_signing_cert_sha256(norm_paths[key])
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

    suites_ok, fail_decision, suite_failures, checked_outcomes = _evaluate_receipt_provenance_and_suites(
        receipt_dict,
        required_artifacts=req_norm,
        disk_digests=disk_digests,
        disk_apk_cert_sha256=disk_apk_cert_sha256,
        expected_git_sha=expected_git_sha,
        suite_log_paths=suite_log_paths,
        required_suites_override=required_suites,
    )
    if not suites_ok:
        return {
            "ok": False,
            "decision": fail_decision,
            "required_artifacts": list(req_norm),
            "staged_sha256": disk_digests,
            "receipt_sha256": normalized_receipt_digests,
            "checked_outcomes": checked_outcomes,
            "errors": suite_failures,
        }

    # Classify host/simulator/emulator/JVM evidence vs dual-platform physical-device certification (Rule 3)
    embedded_phys = receipt_dict.get("physical_device_evidence")
    eff_ios_phys: Optional[Mapping[str, Any]] = physical_ios_receipt
    eff_android_phys: Optional[Mapping[str, Any]] = physical_android_receipt
    if isinstance(embedded_phys, Mapping):
        if eff_ios_phys is None and isinstance(embedded_phys.get("ios"), Mapping):
            eff_ios_phys = embedded_phys.get("ios")
        if eff_android_phys is None and isinstance(embedded_phys.get("android"), Mapping):
            eff_android_phys = embedded_phys.get("android")

    claimed_tier_raw = str(receipt_dict.get("evidence_tier", "")).strip().lower()
    claimed_phys_bool = receipt_dict.get("physical_device_certified")
    if claimed_tier_raw and claimed_tier_raw not in (EVIDENCE_TIER_HOST, EVIDENCE_TIER_PHYSICAL_DEVICE):
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_FAILED_SUITE,
            "evidence_tier": EVIDENCE_TIER_HOST,
            "physical_device_certified": False,
            "required_artifacts": list(req_norm),
            "staged_sha256": disk_digests,
            "receipt_sha256": normalized_receipt_digests,
            "checked_outcomes": checked_outcomes,
            "errors": [f"invalid_receipt_evidence_tier:{claimed_tier_raw!r}"],
        }

    claims_physical_cert = (
        claimed_tier_raw == EVIDENCE_TIER_PHYSICAL_DEVICE or claimed_phys_bool is True
    )
    has_any_physical_inputs = (
        eff_ios_phys is not None
        or eff_android_phys is not None
        or embedded_phys is not None
    )

    phys_eval: Optional[Dict[str, Any]] = None
    physical_device_certified = False
    if claims_physical_cert or require_physical_device_certification or has_any_physical_inputs:
        exp_ios_sha = disk_digests.get("ipa") or disk_digests.get("xcframework")
        exp_android_sha = disk_digests.get("apk")
        resolved_git_for_phys = str(
            expected_git_sha or receipt_dict.get("git_sha") or receipt_dict.get("git_commit") or ""
        ).strip()
        phys_eval = verify_dual_platform_physical_device_certification(
            eff_ios_phys,
            eff_android_phys,
            expected_ios_artifact_sha256=exp_ios_sha,
            expected_android_artifact_sha256=exp_android_sha,
            expected_git_sha=resolved_git_for_phys if is_valid_git_sha40(resolved_git_for_phys) else None,
        )
        physical_device_certified = bool(phys_eval["ok"])
        if claims_physical_cert and not physical_device_certified:
            return {
                "ok": False,
                "decision": DECISION_BLOCKED_FAILED_SUITE,
                "evidence_tier": EVIDENCE_TIER_HOST,
                "physical_device_certified": False,
                "required_artifacts": list(req_norm),
                "staged_sha256": disk_digests,
                "receipt_sha256": normalized_receipt_digests,
                "checked_outcomes": checked_outcomes,
                "physical_device_verification": phys_eval,
                "errors": ["unverified_physical_device_certification_claim"] + list(phys_eval["errors"]),
            }
        if require_physical_device_certification and not physical_device_certified:
            return {
                "ok": False,
                "decision": DECISION_BLOCKED_FAILED_SUITE,
                "evidence_tier": EVIDENCE_TIER_HOST,
                "physical_device_certified": False,
                "required_artifacts": list(req_norm),
                "staged_sha256": disk_digests,
                "receipt_sha256": normalized_receipt_digests,
                "checked_outcomes": checked_outcomes,
                "physical_device_verification": phys_eval,
                "errors": ["physical_device_certification_required_got_host_evidence"] + list(phys_eval["errors"]),
            }

    evidence_tier = (
        EVIDENCE_TIER_PHYSICAL_DEVICE if physical_device_certified else EVIDENCE_TIER_HOST
    )
    is_full_four = set(req_norm) >= set(CANONICAL_FOUR_ARTIFACTS)
    decision = DECISION_CERTIFIED_RELEASE if is_full_four else DECISION_VERIFIED_CI_SUBSET
    result_payload: Dict[str, Any] = {
        "ok": True,
        "decision": decision,
        "evidence_tier": evidence_tier,
        "physical_device_certified": physical_device_certified,
        "full_four_artifact_release_certified": is_full_four,
        "git_sha": receipt_dict.get("git_sha", receipt_dict.get("git_commit")),
        "required_artifacts": list(req_norm),
        "staged_sha256": disk_digests,
        "receipt_sha256": normalized_receipt_digests,
        "checked_outcomes": checked_outcomes,
        "errors": [],
    }
    if phys_eval is not None:
        result_payload["physical_device_verification"] = phys_eval
    return result_payload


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


def _resolve_repo_git_sha40(repo_root: pathlib.Path) -> str:
    try:
        proc = subprocess.run(
            ["git", "-C", str(repo_root), "rev-parse", "HEAD"],
            capture_output=True,
            text=True,
            check=False,
            timeout=10,
        )
    except OSError as exc:
        raise ValueError(f"failed_to_resolve_git_sha:{exc}") from exc
    candidate = proc.stdout.strip()
    if proc.returncode != 0 or not is_valid_git_sha40(candidate):
        raise ValueError(f"invalid_resolved_git_sha:{candidate!r}")
    return candidate


def _parse_kv_multi_pairs(pairs: Sequence[str], flag_name: str) -> Dict[str, List[str]]:
    parsed: Dict[str, List[str]] = {}
    for item in pairs:
        if "=" not in item:
            raise ValueError(f"{flag_name} expects KEY=VALUE, got {item!r}")
        k, v = item.split("=", 1)
        k_clean = k.strip()
        v_clean = v.strip()
        if not k_clean or not v_clean:
            raise ValueError(f"{flag_name} contains empty key or value in {item!r}")
        parsed.setdefault(k_clean, []).append(v_clean)
    return parsed


def emit_artifact_bound_receipt(
    out_path: pathlib.Path,
    artifact_paths: Mapping[str, Union[str, os.PathLike[str]]],
    outcomes: Mapping[str, str],
    *,
    git_sha: Optional[str] = None,
    repo_root: pathlib.Path = DEFAULT_REPO_ROOT,
    suite_executed_tests: Optional[Mapping[str, int]] = None,
    suite_ignored_tests: Optional[Mapping[str, int]] = None,
    suite_explicit_ignored_benchmarks: Optional[Mapping[str, Sequence[str]]] = None,
    suite_log_paths: Optional[Mapping[str, Union[str, os.PathLike[str]]]] = None,
    apk_signing_cert_sha256: Optional[str] = None,
    tested_apk_sha256: Optional[str] = None,
    tested_apk_signing_cert_sha256: Optional[str] = None,
    physical_ios_receipt_path: Optional[Union[str, os.PathLike[str]]] = None,
    physical_android_receipt_path: Optional[Union[str, os.PathLike[str]]] = None,
) -> Dict[str, Any]:
    """Compute live on-disk SHA-256 digests and emit an honest provenance-bound receipt JSON (`MC-1`, `MC-2`, `MC-7`)."""
    if not artifact_paths:
        raise ValueError("cannot_emit_receipt_without_artifacts")
    if not outcomes:
        raise ValueError("cannot_emit_receipt_without_outcomes")

    resolved_sha = git_sha if git_sha is not None else _resolve_repo_git_sha40(repo_root)
    if not is_valid_git_sha40(resolved_sha):
        raise ValueError(f"invalid_or_placeholder_git_sha:{resolved_sha!r}")

    derived_status = _derive_overall_status_from_outcomes(outcomes)
    normalized_outcomes: Dict[str, str] = {}
    for k, v in outcomes.items():
        s_key = str(k).strip()
        if s_key not in ALL_CANONICAL_SUITE_IDS:
            raise ValueError(f"non_canonical_suite_id:{s_key}")
        clean_v = str(v).strip().lower()
        normalized_outcomes[s_key] = "dry_run" if clean_v == "dry-run" else clean_v

    artifacts_payload: Dict[str, Dict[str, str]] = {}
    disk_digests: Dict[str, str] = {}
    detected_apk_cert: Optional[str] = None
    for raw_k, raw_p in artifact_paths.items():
        norm_k = normalize_artifact_key(raw_k)
        p = pathlib.Path(raw_p)
        sha = compute_artifact_sha256(p)
        disk_digests[norm_k] = sha
        entry_payload: Dict[str, str] = {
            "path": str(p),
            "sha256": sha,
        }
        if norm_k == "apk":
            detected_apk_cert = extract_apk_signing_cert_sha256(p)
            cert_hex = (
                apk_signing_cert_sha256.strip().lower()
                if isinstance(apk_signing_cert_sha256, str) and apk_signing_cert_sha256.strip()
                else detected_apk_cert
            )
            if cert_hex is not None:
                if not is_valid_nonzero_sha256(cert_hex):
                    raise ValueError(f"invalid_apk_signing_cert_sha256:{cert_hex!r}")
                if detected_apk_cert is not None and cert_hex != detected_apk_cert:
                    raise ValueError(
                        f"apk_signing_cert_sha256_mismatch:disk={detected_apk_cert},arg={cert_hex}"
                    )
                entry_payload["signing_cert_sha256"] = cert_hex
                detected_apk_cert = cert_hex
        artifacts_payload[norm_k] = entry_payload

    exec_counts = dict(suite_executed_tests or {})
    ign_counts = dict(suite_ignored_tests or {})
    ign_benches = {k: list(v) for k, v in (suite_explicit_ignored_benchmarks or {}).items()}
    log_map = {str(k).strip(): pathlib.Path(v) for k, v in (suite_log_paths or {}).items()}

    suites_payload: Dict[str, Dict[str, Any]] = {}
    for suite_id, suite_status in normalized_outcomes.items():
        if suite_id not in log_map:
            raise ValueError(f"missing_suite_log_for:{suite_id}")
        lp = log_map[suite_id]
        log_sha, _ = _sha256_regular_file(lp)
        log_text = lp.read_text(encoding="utf-8", errors="replace")
        if _log_contains_zero_executed_tests(log_text):
            raise ValueError(f"suite_log_reports_zero_executed_tests:{suite_id}")

        if suite_id == "rust_mobile_core" and "test result:" in log_text and suite_id not in exec_counts:
            cargo_acc = parse_cargo_test_log_accounting(log_text)
            if not cargo_acc["ok"]:
                joined_err = ";".join(cargo_acc["errors"])
                raise ValueError(f"rust_mobile_core_log_failed_gate:{joined_err}")
            exec_counts[suite_id] = int(cargo_acc["executed_tests"])
            ign_counts[suite_id] = int(cargo_acc["ignored_tests"])
            ign_benches[suite_id] = list(cargo_acc["explicit_ignored_benchmarks"])

        if suite_id not in exec_counts or int(exec_counts[suite_id]) <= 0:
            raise ValueError(f"missing_or_zero_executed_tests_for:{suite_id}")

        expected_keys = _expected_artifact_keys_for_suite(suite_id, disk_digests)
        if not expected_keys:
            raise ValueError(f"no_bound_artifact_available_for_suite:{suite_id}")
        primary_art_sha = disk_digests[expected_keys[0]]

        s_benches = list(ign_benches.get(suite_id, []))
        s_ign = int(ign_counts.get(suite_id, len(s_benches)))

        suite_entry: Dict[str, Any] = {
            "status": suite_status,
            "executed_tests": int(exec_counts[suite_id]),
            "failed_tests": 0 if suite_status == "passed" else 1,
            "ignored_tests": s_ign,
            "explicit_ignored_benchmarks": s_benches,
            "artifact_sha256": primary_art_sha,
            "executed_log_sha256": log_sha,
        }
        if suite_id == "android_instrumentation" and "apk" in disk_digests:
            t_apk_sha = (
                tested_apk_sha256.strip().lower()
                if isinstance(tested_apk_sha256, str) and tested_apk_sha256.strip()
                else disk_digests["apk"]
            )
            suite_entry["tested_apk_sha256"] = t_apk_sha
            t_cert_sha = (
                tested_apk_signing_cert_sha256.strip().lower()
                if isinstance(tested_apk_signing_cert_sha256, str) and tested_apk_signing_cert_sha256.strip()
                else detected_apk_cert
            )
            if t_cert_sha is not None:
                suite_entry["tested_signing_cert_sha256"] = t_cert_sha
            if "android_test_apk" in disk_digests:
                suite_entry["test_artifact_sha256"] = disk_digests["android_test_apk"]
        suites_payload[suite_id] = suite_entry

    evidence_tier = EVIDENCE_TIER_HOST
    physical_device_certified = False
    physical_device_evidence: Optional[Dict[str, Any]] = None
    if physical_ios_receipt_path is not None or physical_android_receipt_path is not None:
        if physical_ios_receipt_path is None or physical_android_receipt_path is None:
            raise ValueError("both_physical_ios_and_physical_android_receipts_required")
        ios_p = pathlib.Path(physical_ios_receipt_path)
        and_p = pathlib.Path(physical_android_receipt_path)
        ios_sha, _ = _sha256_regular_file(ios_p)
        and_sha, _ = _sha256_regular_file(and_p)
        ios_obj = json.loads(ios_p.read_text(encoding="utf-8"))
        and_obj = json.loads(and_p.read_text(encoding="utf-8"))
        exp_ios_art = disk_digests.get("ipa") or disk_digests.get("xcframework")
        exp_and_art = disk_digests.get("apk")
        dual_res = verify_dual_platform_physical_device_certification(
            ios_obj,
            and_obj,
            expected_ios_artifact_sha256=exp_ios_art,
            expected_android_artifact_sha256=exp_and_art,
            expected_git_sha=resolved_sha,
        )
        if not dual_res["ok"]:
            joined_phys_err = ";".join(dual_res["errors"])
            raise ValueError(f"physical_device_receipt_verification_failed:{joined_phys_err}")
        evidence_tier = EVIDENCE_TIER_PHYSICAL_DEVICE
        physical_device_certified = True
        physical_device_evidence = {
            "ios": ios_obj,
            "ios_receipt_sha256": ios_sha,
            "android": and_obj,
            "android_receipt_sha256": and_sha,
        }

    receipt: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "generated_utc": utc_now_iso(),
        "git_sha": resolved_sha,
        "status": derived_status,
        "verified": derived_status == "passed",
        "evidence_tier": evidence_tier,
        "physical_device_certified": physical_device_certified,
        "artifacts": artifacts_payload,
        "outcomes": normalized_outcomes,
        "suites": suites_payload,
    }
    if physical_device_evidence is not None:
        receipt["physical_device_evidence"] = physical_device_evidence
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
        help="Verify C99/Rust/JNI/README export parity, iOS 17.0+ targets, and v0.9.26 version alignment.",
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
        "--git-sha",
        default="",
        help="Exact 40-lowercase-hex Git commit SHA for --emit-receipt (defaults to `git rev-parse HEAD`).",
    )
    ap.add_argument(
        "--expected-git-sha",
        default="",
        help="Exact 40-lowercase-hex Git commit SHA required during --verify-receipt.",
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
        help="Canonical suite outcome SUITE=passed|failed (repeatable; used with --emit-receipt).",
    )
    ap.add_argument(
        "--suite-tests",
        action="append",
        default=[],
        help="Executed passing test count SUITE=COUNT (repeatable; COUNT > 0 required for --emit-receipt).",
    )
    ap.add_argument(
        "--suite-ignored",
        action="append",
        default=[],
        help="Explicit ignored test count SUITE=COUNT (repeatable; default 0).",
    )
    ap.add_argument(
        "--explicit-ignored-benchmark",
        action="append",
        default=[],
        help="Named explicit ignored benchmark SUITE=BENCH_NAME (repeatable; MC-7 accounting).",
    )
    ap.add_argument(
        "--suite-log",
        action="append",
        default=[],
        help="Executed suite log file binding SUITE=LOG_PATH (repeatable; hashed & verified fail-closed).",
    )
    ap.add_argument(
        "--apk-signing-cert-sha256",
        default="",
        help="64-hex SHA-256 of staged APK signing certificate (auto-extracted from APK when omitted).",
    )
    ap.add_argument(
        "--tested-apk-sha256",
        default="",
        help="64-hex SHA-256 of the APK actually installed/tested during android_instrumentation.",
    )
    ap.add_argument(
        "--tested-apk-signing-cert-sha256",
        default="",
        help="64-hex SHA-256 of the signing certificate on the device-installed tested APK.",
    )
    ap.add_argument(
        "--required-artifacts",
        default=",".join(CANONICAL_FOUR_ARTIFACTS),
        help="Comma-separated required artifact keys for --verify-receipt (default: apk,android_test_apk,ipa,xcframework).",
    )
    ap.add_argument(
        "--required-suites",
        default="",
        help="Optional comma-separated canonical suite IDs for intermediate CI subset --verify-receipt (cannot reduce full 4-artifact release requirements).",
    )
    ap.add_argument(
        "--verify-nm-c99-exports",
        action="append",
        default=[],
        help="Verify `nm -gU` / `nm -D --defined-only` dump file exports all 150 declared `sw_mobile_*` C99 symbols (PATH or LABEL=PATH, repeatable).",
    )
    ap.add_argument(
        "--physical-ios-receipt",
        default="",
        help="Physical iOS 6-positive-path JSON receipt path (must have is_simulator=false & Secure Enclave).",
    )
    ap.add_argument(
        "--physical-android-receipt",
        default="",
        help="Physical Android 6-positive-path JSON receipt path (must have is_emulator=false & hardware Keystore).",
    )
    ap.add_argument(
        "--require-physical-device-certification",
        action="store_true",
        help="Fail closed if receipt only carries simulator/emulator/JVM host_evidence rather than physical iOS + Android certification.",
    )
    ap.add_argument(
        "--verify-physical-device-receipts",
        action="store_true",
        help="Standalone fail-closed check of --physical-ios-receipt and --physical-android-receipt.",
    )
    return ap


def _parse_int_kv_map(raw_map: Mapping[str, str], flag_name: str) -> Dict[str, int]:
    out: Dict[str, int] = {}
    for k, v in raw_map.items():
        if not re.match(r"^-?\d+$", v):
            raise ValueError(f"{flag_name} requires integer values, got {k}={v!r}")
        out[k] = int(v)
    return out


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = build_arg_parser().parse_args(argv)
    if not (
        args.check_repo_contracts
        or args.emit_receipt
        or args.verify_receipt
        or args.verify_nm_c99_exports
        or args.verify_physical_device_receipts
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
        suite_tests_raw = _parse_kv_pairs(args.suite_tests, "--suite-tests") if args.suite_tests else {}
        suite_ignored_raw = _parse_kv_pairs(args.suite_ignored, "--suite-ignored") if args.suite_ignored else {}
        suite_tests_map = _parse_int_kv_map(suite_tests_raw, "--suite-tests")
        suite_ignored_map = _parse_int_kv_map(suite_ignored_raw, "--suite-ignored")
        suite_benches_map = (
            _parse_kv_multi_pairs(args.explicit_ignored_benchmark, "--explicit-ignored-benchmark")
            if args.explicit_ignored_benchmark
            else {}
        )
        suite_logs_map = _parse_kv_pairs(args.suite_log, "--suite-log") if args.suite_log else {}
    except ValueError as exc:
        print(json.dumps({"ok": False, "error": str(exc)}, indent=2))
        return 1

    if args.emit_receipt:
        try:
            emitted = emit_artifact_bound_receipt(
                pathlib.Path(args.emit_receipt),
                artifact_map,
                outcome_map,
                git_sha=args.git_sha if args.git_sha else None,
                repo_root=resolved_repo_root,
                suite_executed_tests=suite_tests_map,
                suite_ignored_tests=suite_ignored_map,
                suite_explicit_ignored_benchmarks=suite_benches_map,
                suite_log_paths=suite_logs_map,
                apk_signing_cert_sha256=args.apk_signing_cert_sha256 or None,
                tested_apk_sha256=args.tested_apk_sha256 or None,
                tested_apk_signing_cert_sha256=args.tested_apk_signing_cert_sha256 or None,
                physical_ios_receipt_path=args.physical_ios_receipt if args.physical_ios_receipt else None,
                physical_android_receipt_path=args.physical_android_receipt if args.physical_android_receipt else None,
            )
            output["emitted_receipt"] = emitted
        except ValueError as exc:
            output["emit_error"] = str(exc)
            overall_ok = False

    if args.verify_physical_device_receipts:
        ios_phys_obj: Optional[Mapping[str, Any]] = None
        and_phys_obj: Optional[Mapping[str, Any]] = None
        phys_load_errors: List[str] = []
        if args.physical_ios_receipt:
            ip = pathlib.Path(args.physical_ios_receipt)
            if ip.is_file() and not ip.is_symlink():
                ios_phys_obj = json.loads(ip.read_text(encoding="utf-8"))
            else:
                phys_load_errors.append(f"missing_or_symlink_physical_ios_receipt:{ip}")
        if args.physical_android_receipt:
            ap_path = pathlib.Path(args.physical_android_receipt)
            if ap_path.is_file() and not ap_path.is_symlink():
                and_phys_obj = json.loads(ap_path.read_text(encoding="utf-8"))
            else:
                phys_load_errors.append(f"missing_or_symlink_physical_android_receipt:{ap_path}")
        exp_ios_art_standalone: Optional[str] = None
        exp_and_art_standalone: Optional[str] = None
        if "ipa" in artifact_map:
            exp_ios_art_standalone = compute_artifact_sha256(pathlib.Path(artifact_map["ipa"]))
        elif "xcframework" in artifact_map:
            exp_ios_art_standalone = compute_artifact_sha256(pathlib.Path(artifact_map["xcframework"]))
        if "apk" in artifact_map:
            exp_and_art_standalone = compute_artifact_sha256(pathlib.Path(artifact_map["apk"]))
        dual_standalone = verify_dual_platform_physical_device_certification(
            ios_phys_obj,
            and_phys_obj,
            expected_ios_artifact_sha256=exp_ios_art_standalone,
            expected_android_artifact_sha256=exp_and_art_standalone,
            expected_git_sha=args.expected_git_sha if args.expected_git_sha else None,
        )
        if phys_load_errors:
            dual_standalone["ok"] = False
            dual_standalone["physical_device_certified"] = False
            dual_standalone["evidence_tier"] = EVIDENCE_TIER_HOST
            dual_standalone["errors"] = phys_load_errors + list(dual_standalone["errors"])
        output["physical_device_certification"] = dual_standalone
        if not dual_standalone["ok"]:
            overall_ok = False

    if args.verify_receipt:
        rec_path = pathlib.Path(args.verify_receipt)
        if not rec_path.is_file():
            output["receipt_verification"] = {
                "ok": False,
                "decision": DECISION_BLOCKED_MISSING_DIGEST,
                "evidence_tier": EVIDENCE_TIER_HOST,
                "physical_device_certified": False,
                "errors": [f"missing_receipt_file:{rec_path}"],
            }
            overall_ok = False
        else:
            rec_obj = json.loads(rec_path.read_text(encoding="utf-8"))
            req_list = [x.strip() for x in str(args.required_artifacts).split(",") if x.strip()]
            req_suites_list: Optional[List[str]] = None
            if str(args.required_suites).strip():
                req_suites_list = [x.strip() for x in str(args.required_suites).split(",") if x.strip()]
            ext_ios_phys: Optional[Mapping[str, Any]] = None
            ext_and_phys: Optional[Mapping[str, Any]] = None
            if args.physical_ios_receipt:
                ext_ios_phys = json.loads(pathlib.Path(args.physical_ios_receipt).read_text(encoding="utf-8"))
            if args.physical_android_receipt:
                ext_and_phys = json.loads(pathlib.Path(args.physical_android_receipt).read_text(encoding="utf-8"))
            ver_res = verify_receipt_bound_to_artifacts(
                rec_obj,
                artifact_map,
                required_artifacts=req_list,
                expected_git_sha=args.expected_git_sha if args.expected_git_sha else None,
                suite_log_paths=suite_logs_map if suite_logs_map else None,
                required_suites=req_suites_list,
                physical_ios_receipt=ext_ios_phys,
                physical_android_receipt=ext_and_phys,
                require_physical_device_certification=bool(args.require_physical_device_certification),
            )
            output["receipt_verification"] = ver_res
            if not ver_res["ok"]:
                overall_ok = False

    output["ok"] = overall_ok
    print(json.dumps(output, indent=2, sort_keys=True))
    return 0 if overall_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
