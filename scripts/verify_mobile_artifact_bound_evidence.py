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
       export count (`146` unique symbols) in
       `mobile/android/SelfwareSubstrate/app/src/main/cpp/selfware_jni.c`.
     - Exact correspondence with the C99 and JNI export counts documented in `mobile/README.md`
       (rejecting stale legacy counts).
  2. Native iOS Deployment Target (`>= 17.0`):
     - Verifies `iOS: "17.0"`, `IPHONEOS_DEPLOYMENT_TARGET: "17.0"`, and every target
       `deploymentTarget` in `mobile/ios/SelfwareSubstrateApp/project.yml` is `>= 17.0`.
     - Inspects `mobile/ios/SelfwareSubstrate/Package.swift` (`.iOS(.vN)`), reporting the
       exact `Package.swift` major version honestly and enforcing `N >= 17` whenever
       `require_package_swift_ios17=True` (`--require-package-swift-ios17`).
  3. Release Version & SDK Minimum Alignment (`0.9.22` / `versionCode = 922` / `iOS >= 17.0` / `Android API 29+`):
     - Verifies `version = "0.9.22"` in root `Cargo.toml` and `crates/selfware-mobile/Cargo.toml`,
       `MARKETING_VERSION: "0.9.22"` in `mobile/ios/SelfwareSubstrateApp/project.yml`,
       `versionName = "0.9.22"`, `versionCode = 922`, `minSdk = 29`, and `targetSdk = 35` in
       `mobile/android/SelfwareSubstrate/app/build.gradle.kts`, and `v0.9.22` in `mobile/README.md`.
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
import hmac
import json
import os
import pathlib
import re
import struct
import subprocess
import sys
import xml.etree.ElementTree as ET
import zipfile
from typing import Any, Dict, FrozenSet, List, Mapping, Optional, Sequence, Set, Tuple, Union

SCHEMA_VERSION = "selfware.mobile_artifact_bound_evidence.v1"

EXPECTED_C99_SYMBOL_COUNT = 146
EXPECTED_JNI_SYMBOL_COUNT = 146
EXPECTED_WIDGET_KIND_COUNT = 28
EXPECTED_SWL_ACTION_COUNT = 10
EXPECTED_RELEASE_VERSION = "0.9.22"
EXPECTED_ANDROID_VERSION_CODE = 922
EXPECTED_ANDROID_MIN_SDK = 29
EXPECTED_ANDROID_TARGET_SDK = 35
MIN_IOS_MAJOR_VERSION = 17

REQUIRED_NEW_WIDGET_NAMES: Tuple[str, ...] = (
    "Grid",
    "SuggestionChips",
    "KanbanBoard",
    "FlashcardDeck",
)
REQUIRED_SWL_PERIPHERAL_ACTION = "InvokePeripheral"

EXPECTED_TOKEN_CALLBACK_V2_TYPEDEF = (
    "typedef int32_t (*SwMobileTokenCallbackV2)(const char *token_utf8, void *user_data);"
)
_EXACT_TOKEN_CALLBACK_V2_RE = re.compile(
    r"\btypedef\s+int32_t\s*\(\s*\*\s*SwMobileTokenCallbackV2\s*\)\s*"
    r"\(\s*const\s+char\s*\*\s*token_utf8\s*,\s*void\s*\*\s*user_data\s*\)\s*;"
)
_BOOL_TOKEN_CALLBACK_V2_RE = re.compile(
    r"\btypedef\s+(?:bool|_Bool)\s*\(\s*\*\s*SwMobileTokenCallbackV2\s*\)"
)
_ANY_TOKEN_CALLBACK_V2_TYPEDEF_RE = re.compile(
    r"\btypedef\s+[^;]*?\(\s*\*\s*SwMobileTokenCallbackV2\s*\)[^;]*;"
)

STORE_SUBMISSION_VERSION_DOCS: Tuple[Tuple[str, bool, bool], ...] = (
    ("mobile/store-submission/README.md", True, True),
    ("mobile/store-submission/android/play_store_metadata.md", True, False),
    ("mobile/store-submission/android/play_store_manifest_checklist.md", True, True),
    ("mobile/store-submission/ios/app_store_connect_metadata.md", False, True),
    ("mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md", False, False),
    ("mobile/store-submission/compose_store_assets.py", False, False),
)

_STORE_DOC_WIDGET_COUNT_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(
        r"\b(\d+)\s+(?:Pre-Compiled\s+)?Native\s+(?:SwiftUI\s+|Material\s+3\s+(?:Jetpack\s+)?Compose\s+|120\s*Hz\s+|`?UiNodeKind`?\s+)?Widgets\b",
        re.IGNORECASE,
    ),
    re.compile(r"\bAll\s+(\d+)\s+Widgets\b", re.IGNORECASE),
    re.compile(r"\bRESPONSIVE\s+GRID\s+·\s+(\d+)\s+WIDGETS\b", re.IGNORECASE),
    re.compile(r'\("WIDGETS",\s*"(\d+)"', re.IGNORECASE),
    re.compile(r"\b(\d+)\s+NATIVE\s+(?:120\s*HZ\s+)?WIDGETS\b", re.IGNORECASE),
    re.compile(r"\b(\d+)-widget\b", re.IGNORECASE),
)
_STORE_DOC_SWL_ACTION_COUNT_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(
        r"\b(\d+)\s+(?:Closed\s+)?(?:strictly\s+)?local\s+(?:SWL\s+|workflow\s+)?(?:actions|data\s+operations|operations)\b",
        re.IGNORECASE,
    ),
    re.compile(r"\bAll\s+(\d+)\s+Actions\b", re.IGNORECASE),
    re.compile(r"\b(\d+)\s+SWL\s+actions\b", re.IGNORECASE),
)
_STALE_LAN_MTLS_RE = re.compile(r"\bLAN\s+mTLS\b", re.IGNORECASE)

CANONICAL_FOUR_ARTIFACTS: Tuple[str, ...] = (
    "apk",
    "android_test_apk",
    "ipa",
    "xcframework",
)

CANONICAL_ANDROID_JVM_SUITES: Tuple[str, ...] = (
    "android_jvm_unit_tests",
    "android_unit",
    "android.s1",
)
CANONICAL_ANDROID_CONNECTED_SUITES: Tuple[str, ...] = (
    "android_connected_emulator_tests",
    "android_connected_emulator_junit",
    "android_connected_junit",
    "android_emulator",
    "android_junit",
    "android_suite",
    "android.s3",
    "android_device_tests",
    "browserstack_android_espresso",
)
CANONICAL_ANDROID_AUX_SUITES: Tuple[str, ...] = (
    "android.s2",
)
CANONICAL_ANDROID_SUITES: FrozenSet[str] = frozenset(
    CANONICAL_ANDROID_JVM_SUITES + CANONICAL_ANDROID_CONNECTED_SUITES + CANONICAL_ANDROID_AUX_SUITES
)
CANONICAL_ANDROID_REQUIRED_FOR_APK: FrozenSet[str] = frozenset(
    CANONICAL_ANDROID_JVM_SUITES + CANONICAL_ANDROID_CONNECTED_SUITES
)
CANONICAL_ANDROID_REQUIRED_FOR_RELEASE_TEST_APK: FrozenSet[str] = frozenset(
    CANONICAL_ANDROID_CONNECTED_SUITES
)

CANONICAL_IOS_SWIFTPM_SUITES: Tuple[str, ...] = (
    "ios_swiftpm_tests",
    "ios.s1",
)
CANONICAL_IOS_SIM_OR_DEVICE_SUITES: Tuple[str, ...] = (
    "ios_simulator_tests",
    "ios_swiftpm_and_simulator_tests",
    "ios_simulator_xctest",
    "ios_simulator",
    "ios_tests",
    "ios_xctest",
    "ios_suite",
    "ios.s2",
    "ios.s3",
    "ios_device_tests",
    "browserstack_ios_xcuitest",
)
CANONICAL_IOS_SUITES: FrozenSet[str] = frozenset(
    CANONICAL_IOS_SWIFTPM_SUITES + CANONICAL_IOS_SIM_OR_DEVICE_SUITES
)
CANONICAL_IOS_REQUIRED_FOR_XCFRAMEWORK: FrozenSet[str] = CANONICAL_IOS_SUITES
CANONICAL_IOS_REQUIRED_FOR_IPA: FrozenSet[str] = frozenset(CANONICAL_IOS_SIM_OR_DEVICE_SUITES)

CANONICAL_RUST_AND_REPO_SUITES: Tuple[str, ...] = (
    "repo_abi_and_version_contracts",
    "rust_mobile_core",
    "rust.core",
    "macos.preview",
    "sim_report",
)
CANONICAL_ALL_SUITES: FrozenSet[str] = (
    CANONICAL_ANDROID_SUITES | CANONICAL_IOS_SUITES | frozenset(CANONICAL_RUST_AND_REPO_SUITES)
)

REQUIRED_CANONICAL_SUITES_BY_ARTIFACT_ROLE: Dict[str, FrozenSet[str]] = {
    "apk": CANONICAL_ANDROID_REQUIRED_FOR_APK,
    "android_test_apk": CANONICAL_ANDROID_REQUIRED_FOR_APK,
    "xcframework": CANONICAL_IOS_REQUIRED_FOR_XCFRAMEWORK,
    "ipa": CANONICAL_IOS_REQUIRED_FOR_IPA,
    "ios_sim_app": CANONICAL_IOS_REQUIRED_FOR_IPA,
    "rust_core": frozenset(("rust_mobile_core", "rust.core")),
}

RECEIPT_INTEGRITY_ALGORITHM = "hmac-sha256-v1"
_DEFAULT_RECEIPT_HMAC_DOMAIN_KEY = b"SELFWARE_MS8_ARTIFACT_BOUND_RECEIPT_INTEGRITY_SEAL_V1"
_RECEIPT_SEAL_EXCLUDED_KEYS: FrozenSet[str] = frozenset(
    ("receipt_integrity_algorithm", "receipt_integrity_hmac_sha256")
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
    "ios_sim_app": "ios_sim_app",
    "sim_app": "ios_sim_app",
    ".app": "ios_sim_app",
    "rust_core": "rust_core",
    "selfware_mobile": "rust_core",
}

_SHA256_HEX_RE = re.compile(r"^[0-9a-fA-F]{64}$")
_ZERO_SHA256 = "0" * 64
_GIT_COMMIT_SHA_RE = re.compile(r"^[0-9a-fA-F]{40}$")
_ZERO_GIT_COMMIT_SHA = "0" * 40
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
    ("stale_v0_9_17_claim", re.compile(r"\bv?0\.9\.17\b", re.IGNORECASE)),
    ("stale_v0_9_20_claim", re.compile(r"\bv?0\.9\.20\b", re.IGNORECASE)),
    ("stale_min_sdk_31_claim", re.compile(r"\bminSdk\s*=\s*31\b")),
    ("stale_android_12_min_target", re.compile(r"Android\s+12\+\s*/\s*API\s+31\+", re.IGNORECASE)),
    ("stale_lan_mtls_claim", re.compile(r"\bLAN\s+mTLS\b", re.IGNORECASE)),
)
_README_WIDGET_COUNT_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\b(\d+)-[Ww]idget\b"),
    re.compile(r"\*\*(\d+)\s+strictly\s+declarative,\s+pre-compiled\s+native\s+widgets\*\*", re.IGNORECASE),
    re.compile(r"###\s+(\d+)\s+Pre-Compiled\s+Native\s+Interactive\s+Widgets", re.IGNORECASE),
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
    widget_counts: List[int] = []
    for pat in _README_WIDGET_COUNT_PATTERNS:
        for match in pat.finditer(readme_text):
            widget_counts.append(int(match.group(1)))

    return {
        "documented_c99_counts": c99_counts,
        "documented_jni_counts": jni_counts,
        "documented_widget_counts": widget_counts,
        "versions_found": versions_found,
        "ios_targets_found": ios_targets_found,
        "stale_claims": stale_hits,
    }


def _verify_token_callback_v2_typedef(header_text: str, label: str) -> List[str]:
    cleaned = strip_c_and_rust_comments(header_text)
    errs: List[str] = []
    if _BOOL_TOKEN_CALLBACK_V2_RE.search(cleaned):
        errs.append(f"{label}_regressed_bool_SwMobileTokenCallbackV2")
    any_typedefs = _ANY_TOKEN_CALLBACK_V2_TYPEDEF_RE.findall(cleaned)
    exact_typedefs = _EXACT_TOKEN_CALLBACK_V2_RE.findall(cleaned)
    if len(exact_typedefs) != 1 or len(any_typedefs) != 1:
        errs.append(f"{label}_missing_or_invalid_int32_SwMobileTokenCallbackV2_typedef")
    return errs


def _find_duplicates(items: Sequence[str]) -> List[str]:
    seen: Set[str] = set()
    dups: Set[str] = set()
    for item in items:
        if item in seen:
            dups.add(item)
        seen.add(item)
    return sorted(dups)


def verify_header_and_abi_contracts(
    repo_root: pathlib.Path,
    *,
    expected_c99_count: Optional[int] = EXPECTED_C99_SYMBOL_COUNT,
    expected_jni_count: Optional[int] = EXPECTED_JNI_SYMBOL_COUNT,
    expected_widget_count: Optional[int] = EXPECTED_WIDGET_KIND_COUNT,
) -> Dict[str, Any]:
    """Verify 1:1 parity across C99 headers (including exact `int32_t` `SwMobileTokenCallbackV2`), Rust `#[no_mangle]` exports, `selfware_jni.c`, and `mobile/README.md`."""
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

    crate_text = crate_bytes.decode("utf-8")
    ios_text = ios_bytes.decode("utf-8")
    cb_errors = _verify_token_callback_v2_typedef(crate_text, "crate_c99_header")
    cb_errors.extend(_verify_token_callback_v2_typedef(ios_text, "ios_c99_header"))
    errors.extend(cb_errors)

    crate_syms = extract_c99_header_symbols(crate_text)
    ios_syms = extract_c99_header_symbols(ios_text)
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
    doc_widgets = readme_meta["documented_widget_counts"]
    if not doc_c99:
        errors.append("readme_missing_documented_c99_symbol_count")
    elif any(val != c99_count for val in doc_c99):
        errors.append(f"readme_c99_count_mismatch:documented={doc_c99},measured={c99_count}")

    if not doc_jni:
        errors.append("readme_missing_documented_jni_symbol_count")
    elif any(val != jni_count for val in doc_jni):
        errors.append(f"readme_jni_count_mismatch:documented={doc_jni},measured={jni_count}")

    if expected_widget_count is not None and doc_widgets:
        if any(val != expected_widget_count for val in doc_widgets):
            errors.append(
                f"readme_widget_count_mismatch:documented={doc_widgets},expected={expected_widget_count}"
            )

    if readme_meta["stale_claims"]:
        errors.append(f"readme_contains_stale_claims:{','.join(readme_meta['stale_claims'])}")

    return {
        "ok": len(errors) == 0,
        "headers_byte_identical": headers_byte_identical,
        "sw_mobile_token_callback_v2_int32_verified": len(cb_errors) == 0,
        "crate_header_sha256": crate_sha,
        "ios_header_sha256": ios_sha,
        "c99_header_symbol_count": c99_count,
        "rust_ffi_symbol_count": len(rust_set),
        "jni_export_count": jni_count,
        "readme_documented_c99_counts": doc_c99,
        "readme_documented_jni_counts": doc_jni,
        "readme_documented_widget_counts": doc_widgets,
        "missing_in_rust": missing_in_rust,
        "extra_in_rust": extra_in_rust,
        "errors": errors,
    }


verify_abi_and_readme_parity = verify_header_and_abi_contracts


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
    require_package_swift_ios17: bool = True,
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

    deploy_script_path = repo_root / "mobile" / "ios" / "deploy_iphone_x.sh"
    deploy_script_targets: List[str] = []
    if deploy_script_path.is_file():
        deploy_text = deploy_script_path.read_text(encoding="utf-8")
        deploy_script_targets = re.findall(
            r"\bIPHONEOS_DEPLOYMENT_TARGET=(\d+(?:\.\d+)?)\b",
            deploy_text,
        )
        if not deploy_script_targets:
            errors.append("deploy_iphone_x_sh_missing_IPHONEOS_DEPLOYMENT_TARGET")
        for d_val in deploy_script_targets:
            d_major, _ = _parse_major_minor(d_val)
            if d_major < min_ios_major:
                errors.append(f"deploy_iphone_x_sh_target_below_{min_ios_major}:{d_val}")
        if re.search(r"arm64-apple-ios16(?:\.0)?\b|\biOS\s+16(?:\.0)?\+", deploy_text):
            errors.append("deploy_iphone_x_sh_stale_ios16_claim")

    return {
        "ok": len(errors) == 0,
        "min_ios_major_required": min_ios_major,
        "require_package_swift_ios17": require_package_swift_ios17,
        "project_yml_options_ios": options_ios,
        "project_yml_iphoneos_deployment_target": build_setting_ios,
        "project_yml_target_deployment_targets": target_deployments,
        "deploy_script_iphoneos_deployment_targets": deploy_script_targets,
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


def _verify_store_submission_docs_version_alignment(
    repo_root: pathlib.Path,
    *,
    expected_version: str,
    expected_version_code: int,
    min_ios_major: int = MIN_IOS_MAJOR_VERSION,
) -> Tuple[Dict[str, Any], List[str]]:
    errors: List[str] = []
    details: Dict[str, Any] = {}
    for rel_path, require_vcode, require_ios in STORE_SUBMISSION_VERSION_DOCS:
        doc_path = repo_root / rel_path
        if doc_path.is_symlink() or not doc_path.is_file():
            errors.append(f"missing_required_store_submission_doc:{doc_path}")
            continue
        text = doc_path.read_text(encoding="utf-8")
        found_versions = sorted(set(re.findall(r"\bv?(0\.\d+\.\d+(?:-[A-Za-z0-9.]+)?)\b", text)))
        if expected_version not in found_versions:
            errors.append(f"store_doc_missing_version:{rel_path}:expected={expected_version}")
        conflicting = [v for v in found_versions if v != expected_version]
        if conflicting:
            errors.append(
                f"store_doc_stale_or_conflicting_versions:{rel_path}:got={','.join(conflicting)},expected={expected_version}"
            )

        vcodes_raw = re.findall(r"\bversionCode\s*=\s*(\d+)\b", text)
        vcodes_raw.extend(
            re.findall(
                r"`versionName`\s*/\s*`versionCode`\s*\|\s*`\"[^\"]+\"`\s*/\s*`(\d+)`",
                text,
            )
        )
        vcodes = [int(c) for c in vcodes_raw]
        if require_vcode and not vcodes:
            errors.append(f"store_doc_missing_versionCode:{rel_path}")
        elif vcodes and any(c != expected_version_code for c in vcodes):
            errors.append(
                f"store_doc_versionCode_mismatch:{rel_path}:got={vcodes},expected={expected_version_code}"
            )

        mkt_raw = re.findall(r'\bMARKETING_VERSION\s*=\s*"?(0\.\d+\.\d+(?:-[A-Za-z0-9.]+)?)"?', text)
        if mkt_raw and any(v != expected_version for v in mkt_raw):
            errors.append(
                f"store_doc_MARKETING_VERSION_mismatch:{rel_path}:got={mkt_raw},expected={expected_version}"
            )

        if require_ios:
            if re.search(
                r"(?:Minimum\s+iOS:\*\*\s*`16(?:\.0)?`|IPHONEOS_DEPLOYMENT_TARGET\s*=\s*\"16(?:\.0)?\"|\(`?iOS\s+16(?:\.0)?\+`?\))",
                text,
                re.IGNORECASE,
            ):
                errors.append(f"store_doc_stale_ios16_claim:{rel_path}")
            ios_mentions = re.findall(
                r"(?:Minimum\s+iOS:\*\*\s*`(\d+)(?:\.\d+)?`|IPHONEOS_DEPLOYMENT_TARGET\s*=\s*\"(\d+)(?:\.\d+)?\"|\(`?iOS\s+(\d+)(?:\.\d+)?\+`?\))",
                text,
            )
            ios_majors = [int(next(g for g in grp if g)) for grp in ios_mentions if any(grp)]
            if not ios_majors:
                errors.append(f"store_doc_missing_ios_minimum_target:{rel_path}")
            elif any(m < min_ios_major for m in ios_majors):
                errors.append(
                    f"store_doc_ios_target_below_{min_ios_major}:{rel_path}:got={ios_majors}"
                )

        c99_doc_counts = [
            int(m.group(1))
            for pat in _README_C99_COUNT_PATTERNS
            for m in pat.finditer(text)
        ]
        jni_doc_counts = [
            int(m.group(1))
            for pat in _README_JNI_COUNT_PATTERNS
            for m in pat.finditer(text)
        ]
        if c99_doc_counts and any(c != EXPECTED_C99_SYMBOL_COUNT for c in c99_doc_counts):
            errors.append(
                f"store_doc_c99_count_mismatch:{rel_path}:got={c99_doc_counts},expected={EXPECTED_C99_SYMBOL_COUNT}"
            )
        if jni_doc_counts and any(c != EXPECTED_JNI_SYMBOL_COUNT for c in jni_doc_counts):
            errors.append(
                f"store_doc_jni_count_mismatch:{rel_path}:got={jni_doc_counts},expected={EXPECTED_JNI_SYMBOL_COUNT}"
            )

        if _STALE_LAN_MTLS_RE.search(text):
            errors.append(f"store_doc_stale_lan_mtls_claim:{rel_path}")

        widget_doc_counts = [
            int(m.group(1))
            for pat in _STORE_DOC_WIDGET_COUNT_PATTERNS
            for m in pat.finditer(text)
        ]
        action_doc_counts = [
            int(m.group(1))
            for pat in _STORE_DOC_SWL_ACTION_COUNT_PATTERNS
            for m in pat.finditer(text)
        ]
        require_widgets = rel_path in (
            "mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md",
            "mobile/store-submission/compose_store_assets.py",
        )
        require_actions = rel_path in (
            "mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md",
            "mobile/store-submission/compose_store_assets.py",
        )
        if require_widgets and not widget_doc_counts:
            errors.append(f"store_doc_missing_widget_count:{rel_path}")
        elif widget_doc_counts and any(w != EXPECTED_WIDGET_KIND_COUNT for w in widget_doc_counts):
            errors.append(
                f"store_doc_widget_count_mismatch:{rel_path}:got={widget_doc_counts},expected={EXPECTED_WIDGET_KIND_COUNT}"
            )

        if require_actions and not action_doc_counts:
            errors.append(f"store_doc_missing_swl_action_count:{rel_path}")
        elif action_doc_counts and any(a != EXPECTED_SWL_ACTION_COUNT for a in action_doc_counts):
            errors.append(
                f"store_doc_swl_action_count_mismatch:{rel_path}:got={action_doc_counts},expected={EXPECTED_SWL_ACTION_COUNT}"
            )

        if rel_path == "mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md":
            missing_widgets = [w for w in REQUIRED_NEW_WIDGET_NAMES if w not in text]
            if missing_widgets:
                joined_mw = ",".join(missing_widgets)
                errors.append(f"store_doc_missing_widget_names:{rel_path}:{joined_mw}")
            if REQUIRED_SWL_PERIPHERAL_ACTION not in text:
                errors.append(
                    f"store_doc_missing_swl_action_name:{rel_path}:{REQUIRED_SWL_PERIPHERAL_ACTION}"
                )

        details[rel_path] = {
            "versions_found": found_versions,
            "version_codes_found": vcodes,
            "marketing_versions_found": mkt_raw,
            "c99_counts_found": c99_doc_counts,
            "jni_counts_found": jni_doc_counts,
            "widget_counts_found": widget_doc_counts,
            "swl_action_counts_found": action_doc_counts,
        }

    app_privacy_path = (
        repo_root / "mobile" / "ios" / "SelfwareSubstrateApp" / "Resources" / "PrivacyInfo.xcprivacy"
    )
    store_privacy_path = repo_root / "mobile" / "store-submission" / "ios" / "PrivacyInfo.xcprivacy"
    if app_privacy_path.is_file() or store_privacy_path.is_file():
        if not app_privacy_path.is_file() or app_privacy_path.is_symlink():
            errors.append(f"missing_or_symlink_app_privacy_manifest:{app_privacy_path}")
        elif not store_privacy_path.is_file() or store_privacy_path.is_symlink():
            errors.append(f"missing_or_symlink_store_privacy_manifest:{store_privacy_path}")
        else:
            app_priv_text = app_privacy_path.read_text(encoding="utf-8")
            store_priv_text = store_privacy_path.read_text(encoding="utf-8")
            for label_p, p_txt in (
                ("app_PrivacyInfo.xcprivacy", app_priv_text),
                ("store_PrivacyInfo.xcprivacy", store_priv_text),
            ):
                for req_token in (
                    "NSPrivacyAccessedAPICategoryUserDefaults",
                    "CA92.1",
                    "NSPrivacyAccessedAPICategoryDiskSpace",
                    "E174.1",
                    "85F4.1",
                    "NSPrivacyAccessedAPICategoryFileTimestamp",
                    "C617.1",
                    "NSPrivacyAccessedAPICategorySystemBootTime",
                    "35F9.1",
                ):
                    if req_token not in p_txt:
                        errors.append(f"privacy_manifest_missing_{req_token}:{label_p}")
            app_reasons = sorted(re.findall(r"<string>([A-Z0-9]{4}\.\d+|NSPrivacyAccessedAPICategory[A-Za-z]+)</string>", app_priv_text))
            store_reasons = sorted(re.findall(r"<string>([A-Z0-9]{4}\.\d+|NSPrivacyAccessedAPICategory[A-Za-z]+)</string>", store_priv_text))
            if app_reasons != store_reasons:
                errors.append(
                    f"privacy_manifest_drift_between_app_and_store_submission:app={app_reasons},store={store_reasons}"
                )
            details["ios_privacy_manifest_sync"] = {
                "app_categories_and_reasons": app_reasons,
                "store_categories_and_reasons": store_reasons,
                "byte_identical": app_priv_text == store_priv_text,
            }

    return details, errors


def verify_xcode_project_hygiene(
    repo_root: pathlib.Path,
    *,
    allow_generated_xcodeproj: bool = False,
) -> Dict[str, Any]:
    """Ensure generated `SelfwareSubstrate.xcodeproj` is never committed or left dirty in repo-contract mode."""
    xcodeproj_rel = "mobile/ios/SelfwareSubstrateApp/SelfwareSubstrate.xcodeproj"
    xcodeproj_path = repo_root / xcodeproj_rel
    errors: List[str] = []

    exists_on_disk = xcodeproj_path.exists() or xcodeproj_path.is_symlink()
    if exists_on_disk and not allow_generated_xcodeproj:
        errors.append(f"untracked_or_generated_xcodeproj_present:{xcodeproj_rel}")

    git_tracked = False
    git_dirty = False
    if (repo_root / ".git").exists():
        try:
            proc_ls = subprocess.run(
                ["git", "-C", str(repo_root), "ls-files", "--", xcodeproj_rel],
                capture_output=True,
                text=True,
                check=False,
            )
            if proc_ls.returncode == 0 and proc_ls.stdout.strip():
                git_tracked = True
                errors.append(f"tracked_xcodeproj_committed_in_git:{xcodeproj_rel}")

            if not allow_generated_xcodeproj:
                proc_st = subprocess.run(
                    ["git", "-C", str(repo_root), "status", "--porcelain", "--", xcodeproj_rel],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                if proc_st.returncode == 0 and proc_st.stdout.strip():
                    git_dirty = True
                    errors.append(f"dirty_xcodeproj_in_git_status:{xcodeproj_rel}")
        except OSError:
            pass

    return {
        "ok": len(errors) == 0,
        "xcodeproj_rel_path": xcodeproj_rel,
        "allow_generated_xcodeproj": allow_generated_xcodeproj,
        "exists_on_disk": exists_on_disk,
        "git_tracked": git_tracked,
        "git_dirty": git_dirty,
        "errors": errors,
    }


def verify_version_alignment(
    repo_root: pathlib.Path,
    *,
    expected_version: str = EXPECTED_RELEASE_VERSION,
    expected_version_code: Optional[int] = None,
    expected_android_min_sdk: int = EXPECTED_ANDROID_MIN_SDK,
    expected_android_target_sdk: int = EXPECTED_ANDROID_TARGET_SDK,
) -> Dict[str, Any]:
    """Verify `0.9.22` (`versionCode = 922`) and Android `minSdk = 29` / `targetSdk = 35` alignment across root `Cargo.toml`, `crates/selfware-mobile/Cargo.toml`, `project.yml`, `build.gradle.kts`, `mobile/README.md`, and `mobile/store-submission/**`."""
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

    store_docs_details, store_docs_errors = _verify_store_submission_docs_version_alignment(
        repo_root,
        expected_version=expected_version,
        expected_version_code=want_version_code,
    )
    errors.extend(store_docs_errors)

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
        "store_submission_docs": store_docs_details,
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


def is_valid_git_commit_sha(value: Any) -> bool:
    """Return True iff `value` is a canonical non-zero 40-char lowercase/uppercase hex Git commit SHA-1."""
    if not isinstance(value, str):
        return False
    s = value.strip().lower()
    if not s or s == _ZERO_GIT_COMMIT_SHA:
        return False
    return bool(_GIT_COMMIT_SHA_RE.match(s))


def resolve_git_commit_sha(
    repo_root: pathlib.Path = DEFAULT_REPO_ROOT,
    *,
    explicit_sha: Optional[str] = None,
    strict_provenance: bool = False,
) -> str:
    """Resolve and validate a non-empty 40-hex Git commit SHA from explicit arg, CI environment, or `git rev-parse HEAD`."""
    if explicit_sha is not None and str(explicit_sha).strip():
        clean_exp = str(explicit_sha).strip().lower()
        if not is_valid_git_commit_sha(clean_exp):
            raise ValueError(f"invalid_git_commit_sha:{explicit_sha!r}")
        return clean_exp

    for env_name in ("SELFWARE_GIT_COMMIT_SHA", "GITHUB_SHA"):
        env_val = os.environ.get(env_name, "").strip()
        if env_val:
            if not is_valid_git_commit_sha(env_val):
                raise ValueError(f"invalid_env_{env_name.lower()}:{env_val!r}")
            return env_val.lower()

    candidates: List[pathlib.Path] = [pathlib.Path(repo_root)]
    if not strict_provenance and pathlib.Path(repo_root).resolve() != DEFAULT_REPO_ROOT.resolve():
        if not (pathlib.Path(repo_root) / ".git").exists():
            candidates.append(DEFAULT_REPO_ROOT)

    for cand_root in candidates:
        try:
            proc = subprocess.run(
                ["git", "-C", str(cand_root), "rev-parse", "HEAD"],
                capture_output=True,
                text=True,
                check=False,
                timeout=10,
            )
        except Exception:
            proc = None
        if proc is not None and proc.returncode == 0:
            head_sha = proc.stdout.strip().lower()
            if is_valid_git_commit_sha(head_sha):
                return head_sha

    raise ValueError(f"unable_to_resolve_40_hex_git_commit_sha:{repo_root}")


def _resolve_receipt_hmac_key(hmac_key: Optional[Union[str, bytes]] = None) -> bytes:
    if hmac_key is not None:
        if isinstance(hmac_key, bytes):
            if not hmac_key:
                raise ValueError("empty_receipt_hmac_key")
            return hmac_key
        s = str(hmac_key).strip()
        if not s:
            raise ValueError("empty_receipt_hmac_key")
        return s.encode("utf-8")
    env_key = os.environ.get("SELFWARE_RECEIPT_HMAC_KEY", "").strip()
    if env_key:
        return env_key.encode("utf-8")
    return _DEFAULT_RECEIPT_HMAC_DOMAIN_KEY


def compute_receipt_integrity_seal(
    receipt_dict: Mapping[str, Any],
    *,
    hmac_key: Optional[Union[str, bytes]] = None,
) -> str:
    """Compute canonical HMAC-SHA256 integrity seal over a receipt dictionary (excluding seal fields)."""
    canonical_body: Dict[str, Any] = {
        str(k): v
        for k, v in receipt_dict.items()
        if str(k) not in _RECEIPT_SEAL_EXCLUDED_KEYS
    }
    serialized = json.dumps(
        canonical_body,
        sort_keys=True,
        separators=(",", ":"),
        ensure_ascii=True,
    ).encode("utf-8")
    domain_payload = b"SELFWARE_MS8_RECEIPT_CANONICAL_V1\x00" + serialized
    return hmac.new(
        _resolve_receipt_hmac_key(hmac_key),
        domain_payload,
        hashlib.sha256,
    ).hexdigest()


def seal_receipt_dict(
    receipt_dict: Dict[str, Any],
    *,
    hmac_key: Optional[Union[str, bytes]] = None,
) -> Dict[str, Any]:
    """Attach `receipt_integrity_algorithm` and `receipt_integrity_hmac_sha256` in-place and return `receipt_dict`."""
    receipt_dict["receipt_integrity_algorithm"] = RECEIPT_INTEGRITY_ALGORITHM
    receipt_dict["receipt_integrity_hmac_sha256"] = compute_receipt_integrity_seal(
        receipt_dict,
        hmac_key=hmac_key,
    )
    return receipt_dict


def evaluate_canonical_suite_coverage(
    receipt_dict: Mapping[str, Any],
    valid_passing_suites: Set[str],
    required_artifacts: Sequence[str],
) -> List[str]:
    """Enforce canonical suite naming and required per-artifact-role suite coverage (`Concurrent #8` / `MC-1`)."""
    errs: List[str] = []
    declared_suite_names: Set[str] = set()
    for map_key in ("outcomes", "suites", "suite_evidence"):
        sub_obj = receipt_dict.get(map_key)
        if isinstance(sub_obj, Mapping):
            for raw_s in sub_obj.keys():
                declared_suite_names.add(str(raw_s).strip())

    if not declared_suite_names:
        errs.append("missing_canonical_suite_outcomes_mapping")
    else:
        for s_name in sorted(declared_suite_names):
            if s_name not in CANONICAL_ALL_SUITES:
                errs.append(f"non_canonical_suite_name:{s_name}")

    canonical_passing = {s for s in valid_passing_suites if s in CANONICAL_ALL_SUITES}
    req_roles = tuple(normalize_artifact_key(str(r)) for r in required_artifacts if str(r).strip())
    for role in req_roles:
        allowed_suites = REQUIRED_CANONICAL_SUITES_BY_ARTIFACT_ROLE.get(role)
        if allowed_suites is None:
            errs.append(f"unsupported_artifact_role_for_canonical_suite_gate:{role}")
            continue
        if not (canonical_passing & allowed_suites):
            errs.append(f"missing_required_canonical_suite_for_artifact:{role}")

    if set(req_roles) >= set(CANONICAL_FOUR_ARTIFACTS):
        if not (canonical_passing & CANONICAL_ANDROID_REQUIRED_FOR_RELEASE_TEST_APK):
            errs.append("missing_required_connected_android_suite_for_full_release:android_test_apk")

    return errs


def _normalize_gha_yaml_scalar(raw_val: Optional[str]) -> str:
    if raw_val is None:
        return ""
    s = raw_val.strip()
    if "#" in s and not (s.startswith(("'", '"')) and s.endswith(("'", '"'))):
        # Strip trailing inline YAML comment outside quotes
        in_sq = False
        in_dq = False
        cut_idx: Optional[int] = None
        for idx, ch in enumerate(s):
            if ch == "'" and not in_dq:
                in_sq = not in_sq
            elif ch == '"' and not in_sq:
                in_dq = not in_dq
            elif ch == "#" and not in_sq and not in_dq and (idx == 0 or s[idx - 1].isspace()):
                cut_idx = idx
                break
        if cut_idx is not None:
            s = s[:cut_idx].strip()
    if len(s) >= 2 and ((s[0] == "'" and s[-1] == "'") or (s[0] == '"' and s[-1] == '"')):
        s = s[1:-1].strip()
    return s


def _is_gha_if_always_false(raw_expr: Optional[str]) -> bool:
    if raw_expr is None:
        return False
    norm = _normalize_gha_yaml_scalar(raw_expr)
    if norm.startswith("${{") and norm.endswith("}}"):
        norm = norm[3:-2].strip()
    lowered = re.sub(r"\s+", " ", norm).strip().lower()
    if lowered in ("false", "0", "!true", "not true", "(false)"):
        return True
    if re.search(r"(?:^|&&)\s*false\s*(?:$|&&)", lowered):
        return True
    return False


def _is_gha_continue_on_error_enabled(raw_expr: Optional[str]) -> bool:
    if raw_expr is None:
        return False
    norm = _normalize_gha_yaml_scalar(raw_expr)
    if not norm:
        return False
    if norm.startswith("${{") and norm.endswith("}}"):
        norm = norm[3:-2].strip()
    lowered = norm.strip().lower()
    return lowered not in ("false", "0", "no")


def parse_github_workflow_active_steps(yaml_text: str) -> Dict[str, Any]:
    """Pure-stdlib structural parser for GitHub Actions workflow jobs & steps (`MC-8`).

    Ignores YAML `#` comment lines and strips `#` comment lines from `run:` blocks into `run_active`,
    recording `if:` and `continue-on-error:` at both job and step levels so CI contract tests verify
    steps are active, unskipped (`if != false`), and fail-closed (`continue-on-error != true`).
    """
    lines = yaml_text.replace("\r\n", "\n").replace("\r", "\n").split("\n")
    jobs: Dict[str, Dict[str, Any]] = {}
    in_jobs = False
    jobs_indent = 0

    cur_job_id: Optional[str] = None
    job_indent: Optional[int] = None
    in_steps = False
    steps_indent: Optional[int] = None
    step_item_indent: Optional[int] = None
    cur_step: Optional[Dict[str, Any]] = None
    in_run_block = False
    run_block_min_indent: Optional[int] = None

    def _finalize_step() -> None:
        nonlocal cur_step
        if cur_step is None or cur_job_id is None:
            return
        job_obj = jobs[cur_job_id]
        run_lines: List[str] = cur_step.pop("_run_lines", [])
        raw_run = "\n".join(run_lines).strip()
        active_run = "\n".join(
            rl for rl in run_lines if not rl.lstrip().startswith("#")
        ).strip()
        cur_step["run_raw"] = raw_run
        cur_step["run_active"] = active_run
        step_disabled = _is_gha_if_always_false(cur_step.get("if")) or bool(job_obj["is_disabled_if"])
        step_coe = _is_gha_continue_on_error_enabled(cur_step.get("continue_on_error")) or bool(
            job_obj["has_continue_on_error"]
        )
        cur_step["is_disabled_if"] = step_disabled
        cur_step["has_continue_on_error"] = step_coe
        cur_step["is_active_fail_closed"] = (not step_disabled) and (not step_coe)
        job_obj["steps"].append(cur_step)
        cur_step = None

    for raw_line in lines:
        stripped = raw_line.strip()
        indent = len(raw_line) - len(raw_line.lstrip(" "))

        if in_run_block and cur_step is not None:
            if not stripped:
                cur_step["_run_lines"].append("")
                continue
            if run_block_min_indent is None:
                if step_item_indent is not None and indent > step_item_indent + 2:
                    run_block_min_indent = indent
                    cur_step["_run_lines"].append(raw_line[run_block_min_indent:])
                    continue
                in_run_block = False
                run_block_min_indent = None
            elif indent >= run_block_min_indent:
                cur_step["_run_lines"].append(raw_line[run_block_min_indent:])
                continue
            else:
                in_run_block = False
                run_block_min_indent = None

        if not stripped or stripped.startswith("#"):
            continue

        if not in_jobs:
            if re.match(r"^jobs:\s*(?:#.*)?$", raw_line):
                in_jobs = True
                jobs_indent = indent
            continue

        if indent <= jobs_indent and not raw_line.startswith(" " * (jobs_indent + 1)):
            _finalize_step()
            in_jobs = False
            cur_job_id = None
            in_steps = False
            continue

        if job_indent is None or indent == job_indent:
            m_job = re.match(r"^\s*([A-Za-z0-9_-]+):\s*(?:#.*)?$", raw_line)
            if m_job and (job_indent is None or indent == job_indent):
                _finalize_step()
                job_indent = indent
                cur_job_id = m_job.group(1)
                in_steps = False
                steps_indent = None
                step_item_indent = None
                jobs[cur_job_id] = {
                    "job_id": cur_job_id,
                    "name": cur_job_id,
                    "if": None,
                    "continue_on_error": None,
                    "is_disabled_if": False,
                    "has_continue_on_error": False,
                    "steps": [],
                }
                continue

        if cur_job_id is None or job_indent is None:
            continue

        job_obj = jobs[cur_job_id]
        if in_steps and steps_indent is not None and indent <= steps_indent:
            if not raw_line.lstrip(" ").startswith("- "):
                _finalize_step()
                in_steps = False
                steps_indent = None
                step_item_indent = None

        if not in_steps:
            if indent == job_indent + 2:
                m_steps = re.match(r"^\s*steps:\s*(?:#.*)?$", raw_line)
                if m_steps:
                    in_steps = True
                    steps_indent = indent
                    step_item_indent = None
                    continue
                m_jkv = re.match(r"^\s*([A-Za-z0-9_-]+):\s*(.*)$", raw_line)
                if m_jkv:
                    jk, jv = m_jkv.group(1), m_jkv.group(2)
                    if jk == "name":
                        job_obj["name"] = _normalize_gha_yaml_scalar(jv)
                    elif jk == "if":
                        job_obj["if"] = _normalize_gha_yaml_scalar(jv)
                        job_obj["is_disabled_if"] = _is_gha_if_always_false(jv)
                    elif jk == "continue-on-error":
                        job_obj["continue_on_error"] = _normalize_gha_yaml_scalar(jv)
                        job_obj["has_continue_on_error"] = _is_gha_continue_on_error_enabled(jv)
            continue

        # Inside `steps:`
        m_item = re.match(r"^(\s*)-\s+(.*)$", raw_line)
        if m_item and (step_item_indent is None or len(m_item.group(1)) == step_item_indent):
            _finalize_step()
            step_item_indent = len(m_item.group(1))
            cur_step = {
                "name": "",
                "id": "",
                "uses": "",
                "if": None,
                "continue_on_error": None,
                "_run_lines": [],
            }
            rest = m_item.group(2).strip()
            m_inline_kv = re.match(r"^([A-Za-z0-9_-]+):\s*(.*)$", rest)
            if m_inline_kv:
                sk, sv = m_inline_kv.group(1), m_inline_kv.group(2)
                if sk in ("name", "id", "uses"):
                    cur_step[sk] = _normalize_gha_yaml_scalar(sv)
                elif sk == "if":
                    cur_step["if"] = _normalize_gha_yaml_scalar(sv)
                elif sk == "continue-on-error":
                    cur_step["continue_on_error"] = _normalize_gha_yaml_scalar(sv)
                elif sk == "run":
                    sv_s = sv.strip()
                    if sv_s.startswith(("|", ">")):
                        in_run_block = True
                        run_block_min_indent = None
                    else:
                        cur_step["_run_lines"].append(_normalize_gha_yaml_scalar(sv))
            continue

        if cur_step is not None and step_item_indent is not None and indent == step_item_indent + 2:
            m_skv = re.match(r"^\s*([A-Za-z0-9_-]+):\s*(.*)$", raw_line)
            if m_skv:
                sk, sv = m_skv.group(1), m_skv.group(2)
                if sk in ("name", "id", "uses"):
                    cur_step[sk] = _normalize_gha_yaml_scalar(sv)
                elif sk == "if":
                    cur_step["if"] = _normalize_gha_yaml_scalar(sv)
                elif sk == "continue-on-error":
                    cur_step["continue_on_error"] = _normalize_gha_yaml_scalar(sv)
                elif sk == "run":
                    sv_s = sv.strip()
                    if sv_s.startswith(("|", ">")):
                        in_run_block = True
                        run_block_min_indent = None
                    else:
                        cur_step["_run_lines"].append(_normalize_gha_yaml_scalar(sv))

    _finalize_step()
    all_steps: List[Dict[str, Any]] = []
    active_steps: List[Dict[str, Any]] = []
    for job_id, job_info in jobs.items():
        for st in job_info["steps"]:
            enriched = dict(st)
            enriched["job_id"] = job_id
            all_steps.append(enriched)
            if st["is_active_fail_closed"]:
                active_steps.append(enriched)
    return {
        "jobs": jobs,
        "all_steps": all_steps,
        "active_steps": active_steps,
    }


_PLACEHOLDER_IDENTITY_TOKENS: Tuple[str, ...] = (
    "dry_run",
    "dry-run",
    "skipped",
    "unexecuted",
    "simulated",
    "unverified",
    "none",
    "null",
    "placeholder",
    "mock",
    "todo",
    "tbd",
    "unknown",
    "fake",
)


def is_valid_identity_token(value: Any) -> bool:
    """Return True iff `value` is a non-empty, non-placeholder identity string without control characters."""
    if not isinstance(value, str):
        return False
    s = value.strip()
    if not s or any(ord(ch) < 0x20 for ch in s):
        return False
    if s.lower() in _PLACEHOLDER_IDENTITY_TOKENS:
        return False
    return True


def _sha256_regular_file(path: pathlib.Path) -> Tuple[str, int]:
    if path.is_symlink():
        raise ValueError(f"symlink_rejected:{path}")
    if not path.is_file():
        raise ValueError(f"not_a_regular_file:{path}")
    open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    fd = os.open(os.fspath(path), open_flags)
    h = hashlib.sha256()
    total = 0
    with os.fdopen(fd, "rb") as fh:
        while True:
            chunk = fh.read(1024 * 1024)
            if not chunk:
                break
            total += len(chunk)
            h.update(chunk)
    if total <= 0:
        raise ValueError(f"empty_zero_byte_artifact:{path}")
    return h.hexdigest(), total


def measure_session_log_sha256(log_path: Union[str, os.PathLike[str]]) -> str:
    """Measure fail-closed 64-hex SHA-256 of an existing non-symlink non-empty execution log file."""
    p = pathlib.Path(log_path)
    digest, _ = _sha256_regular_file(p)
    text = p.read_text(encoding="utf-8", errors="replace")
    if not text.strip():
        raise ValueError(f"whitespace_only_execution_log:{p}")
    return digest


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


def _is_release_signing_required(explicit_flag: Optional[bool] = None) -> bool:
    """Return True when release APK signing certificates must be present (`SELFWARE_REQUIRE_RELEASE_SIGNING=1`)."""
    if explicit_flag is not None:
        return bool(explicit_flag)
    env_raw = os.environ.get("SELFWARE_REQUIRE_RELEASE_SIGNING", "").strip().lower()
    return env_raw in ("1", "true", "yes")


def _read_u32_len_prefixed(buf: bytes, offset: int) -> Tuple[bytes, int]:
    if offset + 4 > len(buf):
        raise ValueError("apk_sig_block_truncated_u32_prefix")
    length = struct.unpack_from("<I", buf, offset)[0]
    end = offset + 4 + length
    if end > len(buf):
        raise ValueError("apk_sig_block_truncated_payload")
    return buf[offset + 4 : end], end


def _validate_apk_scheme_signers_and_extract_cert(scheme_id: int, scheme_payload: bytes) -> str:
    """Validate every signer in an APK Signature Scheme v2/v3/v3.1 block fail-closed (`MC-5` / `B-P2-23`).

    Every signer MUST carry a non-empty X.509 DER certificate, at least one signature record
    (`uint32 sig_algo_id` + non-empty `uint32`-length-prefixed `sig_bytes`), and a non-empty
    `public_key`. Fails closed with `apk_signing_block_empty_signatures` if `signatures` is empty
    or contains zero non-empty signature records.
    """
    signers_buf, signers_end = _read_u32_len_prefixed(scheme_payload, 0)
    if signers_end != len(scheme_payload):
        raise ValueError("apk_sig_block_trailing_bytes_after_signers")
    if len(signers_buf) == 0:
        raise ValueError("apk_signing_block_empty_signers")

    signer_cert_digests: List[str] = []
    signer_pos = 0
    while signer_pos < len(signers_buf):
        signer, signer_pos = _read_u32_len_prefixed(signers_buf, signer_pos)
        if len(signer) == 0:
            raise ValueError("apk_signing_block_empty_signers")

        signed_data, cursor = _read_u32_len_prefixed(signer, 0)
        _, after_digests = _read_u32_len_prefixed(signed_data, 0)
        certs_buf, _ = _read_u32_len_prefixed(signed_data, after_digests)
        if len(certs_buf) == 0:
            raise ValueError("apk_sig_block_empty_certificate")
        first_cert_der, _ = _read_u32_len_prefixed(certs_buf, 0)
        if not first_cert_der:
            raise ValueError("apk_sig_block_empty_certificate")

        signatures_buf: Optional[bytes] = None
        pub_key_buf: Optional[bytes] = None
        if scheme_id in (_APK_SIG_SCHEME_V3_ID, _APK_SIG_SCHEME_V31_ID) and cursor + 8 <= len(signer):
            # Canonical APK Signature Scheme v3 signer layout:
            # [u32-len signed_data][u32 min_sdk][u32 max_sdk][u32-len signatures][u32-len public_key]
            try:
                cand_sigs, after_v3_sigs = _read_u32_len_prefixed(signer, cursor + 8)
                cand_pk, after_v3_pk = _read_u32_len_prefixed(signer, after_v3_sigs)
                if after_v3_pk == len(signer):
                    signatures_buf = cand_sigs
                    pub_key_buf = cand_pk
            except ValueError:
                signatures_buf = None
                pub_key_buf = None

        if signatures_buf is None or pub_key_buf is None:
            signatures_buf, after_sigs = _read_u32_len_prefixed(signer, cursor)
            pub_key_buf, after_pk = _read_u32_len_prefixed(signer, after_sigs)
            if after_pk != len(signer):
                raise ValueError("apk_sig_block_signer_trailing_bytes")

        if len(signatures_buf) == 0:
            raise ValueError("apk_signing_block_empty_signatures")

        sig_pos = 0
        valid_sig_count = 0
        while sig_pos < len(signatures_buf):
            sig_record, sig_pos = _read_u32_len_prefixed(signatures_buf, sig_pos)
            if len(sig_record) < 8:
                raise ValueError("apk_signing_block_empty_signatures")
            _sig_algo_id = struct.unpack_from("<I", sig_record, 0)[0]
            sig_bytes, sig_rec_end = _read_u32_len_prefixed(sig_record, 4)
            if sig_rec_end != len(sig_record):
                raise ValueError("apk_sig_block_signature_record_trailing_bytes")
            if len(sig_bytes) == 0:
                raise ValueError("apk_signing_block_empty_signatures")
            valid_sig_count += 1

        if valid_sig_count < 1:
            raise ValueError("apk_signing_block_empty_signatures")
        if len(pub_key_buf) == 0:
            raise ValueError("apk_signing_block_empty_public_key")

        signer_cert_digests.append(hashlib.sha256(first_cert_der).hexdigest())

    if not signer_cert_digests:
        raise ValueError("apk_signing_block_empty_signers")
    return signer_cert_digests[0]


def extract_apk_signing_cert_sha256(apk_path: Union[str, os.PathLike[str]]) -> Optional[str]:
    """Extract Signer #1 X.509 DER certificate SHA-256 from APK Signature Scheme v2/v3 or META-INF (`MC-2`, `MC-5`).

    Validates all embedded APK Signature Scheme v2/v3/v3.1 blocks fail-closed: every signer MUST
    include at least one non-empty signature record (`sig_algo_id` + non-empty `sig_bytes`), raising
    `ValueError("apk_signing_block_empty_signatures")` if any `signatures` list is empty.
    Returns `None` only when the archive carries no embedded v2/v3 signing block or META-INF certificate.
    """
    p = pathlib.Path(apk_path)
    if p.is_symlink():
        raise ValueError(f"symlink_apk_rejected:{p}")
    if not p.is_file():
        raise ValueError(f"missing_apk_file:{p}")
    data = p.read_bytes()
    if len(data) < 22:
        return None

    max_comment = min(len(data), 22 + 65535)
    tail = data[len(data) - max_comment :]
    eocd_rel = tail.rfind(b"PK\x05\x06")
    if eocd_rel != -1:
        eocd_pos = (len(data) - max_comment) + eocd_rel
        if eocd_pos + 22 <= len(data):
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

                validated_scheme_certs: Dict[int, str] = {}
                for scheme_id in (_APK_SIG_SCHEME_V31_ID, _APK_SIG_SCHEME_V3_ID, _APK_SIG_SCHEME_V2_ID):
                    if scheme_id in scheme_payloads:
                        validated_scheme_certs[scheme_id] = _validate_apk_scheme_signers_and_extract_cert(
                            scheme_id,
                            scheme_payloads[scheme_id],
                        )
                for scheme_id in (_APK_SIG_SCHEME_V31_ID, _APK_SIG_SCHEME_V3_ID, _APK_SIG_SCHEME_V2_ID):
                    if scheme_id in validated_scheme_certs:
                        return validated_scheme_certs[scheme_id]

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
                if not cert_blob:
                    raise ValueError("apk_meta_inf_empty_certificate")
                return hashlib.sha256(cert_blob).hexdigest()
    return None


def _extract_receipt_tested_apk_digests(
    receipt_dict: Mapping[str, Any],
) -> Tuple[Optional[str], Optional[str]]:
    """Extract non-tautological on-device `(tested_apk_sha256, tested_test_apk_sha256)` from `receipt_dict` (`MC-2` / `B-P2-21`).

    Reads ONLY explicit on-device measured fields (`tested_apk_sha256`, `installed_device_apk_sha256`,
    `post_test_installed_sha256`, and their `*_test_apk_*` counterparts). NEVER defaults or falls back
    to host-staged `artifact_sha256`, `apk_sha256`, or `artifacts["apk"]["sha256"]`.
    """
    tested_apk: Optional[str] = None
    tested_test_apk: Optional[str] = None

    for apk_k in ("tested_apk_sha256", "installed_device_apk_sha256", "post_test_installed_sha256"):
        if apk_k in receipt_dict and receipt_dict[apk_k] is not None:
            tested_apk = str(receipt_dict[apk_k]).strip().lower()
            break

    for tapk_k in (
        "tested_test_apk_sha256",
        "installed_device_test_apk_sha256",
        "post_test_installed_test_apk_sha256",
    ):
        if tapk_k in receipt_dict and receipt_dict[tapk_k] is not None:
            tested_test_apk = str(receipt_dict[tapk_k]).strip().lower()
            break

    connected_suite_names = set(CANONICAL_ANDROID_CONNECTED_SUITES) | {"android_instrumentation"}
    for map_k in ("suite_evidence", "suites", "outcomes"):
        sub_map = receipt_dict.get(map_k)
        if not isinstance(sub_map, Mapping):
            continue
        for s_name_raw, s_val in sub_map.items():
            if str(s_name_raw) not in connected_suite_names or not isinstance(s_val, Mapping):
                continue
            if tested_apk is None:
                for apk_k in ("tested_apk_sha256", "installed_device_apk_sha256", "post_test_installed_sha256"):
                    if apk_k in s_val and s_val[apk_k] is not None:
                        tested_apk = str(s_val[apk_k]).strip().lower()
                        break
            if tested_test_apk is None:
                for tapk_k in (
                    "tested_test_apk_sha256",
                    "installed_device_test_apk_sha256",
                    "post_test_installed_test_apk_sha256",
                ):
                    if tapk_k in s_val and s_val[tapk_k] is not None:
                        tested_test_apk = str(s_val[tapk_k]).strip().lower()
                        break

    return tested_apk, tested_test_apk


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

    if "passed" in entry:
        p_val = entry["passed"]
        checked[f"{prefix}passed"] = p_val
        p_int = _as_strict_int(p_val)
        if p_int is None or p_int <= 0:
            failures.append(f"{prefix}passed={p_val!r}")

    if "session_id" in entry and entry["session_id"] is not None:
        sid_val = entry["session_id"]
        checked[f"{prefix}session_id"] = sid_val
        if not is_valid_identity_token(sid_val):
            failures.append(f"{prefix}invalid_session_id={sid_val!r}")

    for id_k in ("build_id", "simulator_udid", "device_udid", "device_serial"):
        if id_k in entry and entry[id_k] is not None:
            id_val = entry[id_k]
            checked[f"{prefix}{id_k}"] = id_val
            if not is_valid_identity_token(id_val):
                failures.append(f"{prefix}invalid_{id_k}={id_val!r}")

    if "session_log_sha256" in entry and entry["session_log_sha256"] is not None:
        lsha_val = entry["session_log_sha256"]
        checked[f"{prefix}session_log_sha256"] = lsha_val
        if not is_valid_nonzero_sha256(lsha_val):
            failures.append(f"{prefix}invalid_session_log_sha256={lsha_val!r}")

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


def _has_positive_measured_counts(entry: Mapping[str, Any]) -> Tuple[bool, List[str]]:
    """Require explicit `executed_tests > 0`, `passed_tests > 0` (`<= executed_tests`), and explicit zero failure counts (`P2 #10d`)."""
    reasons: List[str] = []
    exec_val = _as_strict_int(entry.get("executed_tests"))
    pass_val = _as_strict_int(entry.get("passed_tests"))
    if exec_val is None or exec_val <= 0:
        reasons.append(f"missing_or_nonpositive_executed_tests:{entry.get('executed_tests')!r}")
    if pass_val is None or pass_val <= 0:
        reasons.append(f"missing_or_nonpositive_passed_tests:{entry.get('passed_tests')!r}")
    if exec_val is not None and pass_val is not None and pass_val > exec_val:
        reasons.append(f"passed_tests_exceeds_executed_tests:{pass_val}>{exec_val}")

    zero_fail_keys_present = 0
    for fk in ("failed_tests", "failures", "failed"):
        if fk in entry:
            zero_fail_keys_present += 1
            fv = _as_strict_int(entry[fk])
            if fv is None or fv != 0:
                reasons.append(f"nonzero_or_invalid_{fk}:{entry[fk]!r}")
    if zero_fail_keys_present == 0:
        reasons.append("missing_explicit_zero_failed_tests")

    zero_skip_keys_present = 0
    for sk in ("skipped_tests", "skipped"):
        if sk in entry:
            zero_skip_keys_present += 1
            sv = _as_strict_int(entry[sk])
            if sv is None or sv != 0:
                reasons.append(f"nonzero_or_invalid_{sk}:{entry[sk]!r}")
    if zero_skip_keys_present == 0:
        reasons.append("missing_explicit_zero_skipped_tests")

    for ek in ("error_tests", "errors"):
        if ek in entry:
            ev = _as_strict_int(entry[ek])
            if ev is None or ev != 0:
                reasons.append(f"nonzero_or_invalid_{ek}:{entry[ek]!r}")

    return len(reasons) == 0, reasons


def _verify_device_upstream_manifest_binding(data: Mapping[str, Any]) -> List[str]:
    """Fail closed when `upstream_manifest_artifacts` is supplied unless installed device SHA-256 matches AND pre/post installed SHA-256s are both present and identical (`P2 #10d`)."""
    errs: List[str] = []
    if "installed_device_apk_sha256" in data and data["installed_device_apk_sha256"] is not None:
        if not is_valid_nonzero_sha256(str(data["installed_device_apk_sha256"]).strip().lower()):
            errs.append("invalid_installed_device_apk_sha256")
    if "installed_device_test_apk_sha256" in data and data["installed_device_test_apk_sha256"] is not None:
        if not is_valid_nonzero_sha256(str(data["installed_device_test_apk_sha256"]).strip().lower()):
            errs.append("invalid_installed_device_test_apk_sha256")
    if "tested_apk_sha256" in data and data["tested_apk_sha256"] is not None:
        if not is_valid_nonzero_sha256(str(data["tested_apk_sha256"]).strip().lower()):
            errs.append("invalid_tested_apk_sha256")
    if "tested_test_apk_sha256" in data and data["tested_test_apk_sha256"] is not None:
        if not is_valid_nonzero_sha256(str(data["tested_test_apk_sha256"]).strip().lower()):
            errs.append("invalid_tested_test_apk_sha256")

    if "upstream_manifest_artifacts" not in data or data["upstream_manifest_artifacts"] is None:
        return errs

    upstream_arts = data.get("upstream_manifest_artifacts")
    if not isinstance(upstream_arts, Mapping) or len(upstream_arts) == 0:
        errs.append("invalid_or_empty_upstream_manifest_artifacts")
        return errs

    norm_up: Dict[str, str] = {}
    for raw_k, raw_v in upstream_arts.items():
        nk = normalize_artifact_key(str(raw_k))
        sha = (
            str(raw_v.get("sha256", "")).strip().lower()
            if isinstance(raw_v, Mapping)
            else str(raw_v or "").strip().lower()
        )
        if not is_valid_nonzero_sha256(sha):
            errs.append(f"invalid_upstream_manifest_sha256_for:{nk}")
        else:
            norm_up[nk] = sha

    pre_obj = (
        data.get("pre_test_device_verification")
        if isinstance(data.get("pre_test_device_verification"), Mapping)
        else {}
    )
    post_obj = (
        data.get("post_test_device_verification")
        if isinstance(data.get("post_test_device_verification"), Mapping)
        else {}
    )

    if "apk" in norm_up:
        exp_apk = norm_up["apk"]
        inst_apk = str(data.get("installed_device_apk_sha256") or "").strip().lower()
        pre_apk = str(
            data.get("pre_test_installed_sha256")
            or pre_obj.get("installed_device_apk_sha256")
            or ""
        ).strip().lower()
        post_apk = str(
            data.get("post_test_installed_sha256")
            or post_obj.get("installed_device_apk_sha256")
            or ""
        ).strip().lower()
        if not is_valid_nonzero_sha256(inst_apk):
            errs.append("missing_or_invalid_installed_device_apk_sha256")
        elif inst_apk != exp_apk:
            errs.append(f"installed_device_apk_sha256_mismatch:{inst_apk}!={exp_apk}")
        if not is_valid_nonzero_sha256(pre_apk):
            errs.append("missing_or_invalid_pre_test_installed_sha256")
        if not is_valid_nonzero_sha256(post_apk):
            errs.append("missing_or_invalid_post_test_installed_sha256")
        if is_valid_nonzero_sha256(pre_apk) and is_valid_nonzero_sha256(post_apk):
            if pre_apk != post_apk:
                errs.append(f"pre_post_installed_sha256_mismatch:{pre_apk}!={post_apk}")
            if pre_apk != exp_apk:
                errs.append(f"pre_test_installed_sha256_upstream_mismatch:{pre_apk}!={exp_apk}")
        if "tested_apk_sha256" in data and data["tested_apk_sha256"] is not None:
            t_apk = str(data["tested_apk_sha256"]).strip().lower()
            if is_valid_nonzero_sha256(t_apk) and t_apk != exp_apk:
                errs.append(f"tested_apk_sha256_upstream_mismatch:{t_apk}!={exp_apk}")

    if "android_test_apk" in norm_up:
        exp_test = norm_up["android_test_apk"]
        inst_test = str(data.get("installed_device_test_apk_sha256") or "").strip().lower()
        pre_test = str(
            data.get("pre_test_installed_test_apk_sha256")
            or pre_obj.get("installed_device_test_apk_sha256")
            or ""
        ).strip().lower()
        post_test = str(
            data.get("post_test_installed_test_apk_sha256")
            or post_obj.get("installed_device_test_apk_sha256")
            or ""
        ).strip().lower()
        if not is_valid_nonzero_sha256(inst_test):
            errs.append("missing_or_invalid_installed_device_test_apk_sha256")
        elif inst_test != exp_test:
            errs.append(f"installed_device_test_apk_sha256_mismatch:{inst_test}!={exp_test}")
        if not is_valid_nonzero_sha256(pre_test):
            errs.append("missing_or_invalid_pre_test_installed_test_apk_sha256")
        if not is_valid_nonzero_sha256(post_test):
            errs.append("missing_or_invalid_post_test_installed_test_apk_sha256")
        if is_valid_nonzero_sha256(pre_test) and is_valid_nonzero_sha256(post_test):
            if pre_test != post_test:
                errs.append(f"pre_post_installed_test_apk_sha256_mismatch:{pre_test}!={post_test}")
            if pre_test != exp_test:
                errs.append(f"pre_test_installed_test_apk_sha256_upstream_mismatch:{pre_test}!={exp_test}")
        if "tested_test_apk_sha256" in data and data["tested_test_apk_sha256"] is not None:
            t_test = str(data["tested_test_apk_sha256"]).strip().lower()
            if is_valid_nonzero_sha256(t_test) and t_test != exp_test:
                errs.append(f"tested_test_apk_sha256_upstream_mismatch:{t_test}!={exp_test}")

    for bk, exp_b in norm_up.items():
        if bk in ("apk", "android_test_apk"):
            continue
        inst_b = str(
            data.get(f"installed_device_{bk}_sha256")
            or data.get("installed_bundle_binary_sha256")
            or data.get("bundle_binary_sha256")
            or data.get("installed_device_apk_sha256")
            or ""
        ).strip().lower()
        pre_b = str(
            data.get("pre_test_installed_sha256")
            or pre_obj.get(f"installed_device_{bk}_sha256")
            or pre_obj.get("installed_bundle_binary_sha256")
            or ""
        ).strip().lower()
        post_b = str(
            data.get("post_test_installed_sha256")
            or post_obj.get(f"installed_device_{bk}_sha256")
            or post_obj.get("installed_bundle_binary_sha256")
            or ""
        ).strip().lower()
        if not is_valid_nonzero_sha256(inst_b):
            errs.append(f"missing_or_invalid_installed_{bk}_sha256")
        elif inst_b != exp_b:
            errs.append(f"installed_{bk}_sha256_mismatch:{inst_b}!={exp_b}")
        if not is_valid_nonzero_sha256(pre_b):
            errs.append(f"missing_or_invalid_pre_test_installed_{bk}_sha256")
        if not is_valid_nonzero_sha256(post_b):
            errs.append(f"missing_or_invalid_post_test_installed_{bk}_sha256")
        if is_valid_nonzero_sha256(pre_b) and is_valid_nonzero_sha256(post_b):
            if pre_b != post_b:
                errs.append(f"pre_post_installed_{bk}_sha256_mismatch:{pre_b}!={post_b}")
            if pre_b != exp_b:
                errs.append(f"pre_test_installed_{bk}_sha256_upstream_mismatch:{pre_b}!={exp_b}")

    return errs


_BOOL_OUTCOME_KEY_RE = re.compile(r"(?:_passed$|TestsPassed$|SuitePassed$)")


def _evaluate_receipt_outcomes(
    receipt_dict: Mapping[str, Any],
    *,
    require_release_grade_evidence: bool = False,
    required_artifacts: Optional[Sequence[str]] = None,
    expected_commit_sha: Optional[str] = None,
    strict_provenance: bool = False,
    repo_root: pathlib.Path = DEFAULT_REPO_ROOT,
    hmac_key: Optional[Union[str, bytes]] = None,
    unmodified_receipt_for_seal: Optional[Mapping[str, Any]] = None,
) -> Tuple[bool, List[str], Dict[str, Any]]:
    """Evaluate all BrowserStack / simulator / emulator / CI outcomes in `receipt_dict` fail-closed.

    Rejects bare `{"status": "passed"}`, `{"outcomes": {"suite": "passed"}}`, arbitrary/unrelated
    suite names (`outcomes={"unrelated_suite": "passed"}`), missing required canonical suites per
    artifact role, missing/mismatched 40-hex `git_commit_sha`, missing/non-zero `skipped_tests`,
    missing 64-hex `log_sha256`, or invalid HMAC-SHA256 receipt integrity seal (`Concurrent #8`, `MC-1`).
    """
    checked: Dict[str, Any] = {}
    failures: List[str] = []

    _check_execution_mapping_honesty(receipt_dict, "", checked, failures)
    failures.extend(_verify_device_upstream_manifest_binding(receipt_dict))

    raw_git_sha = receipt_dict.get("git_commit_sha")
    checked["git_commit_sha"] = raw_git_sha
    if not is_valid_git_commit_sha(raw_git_sha):
        failures.append(f"missing_or_invalid_git_commit_sha:{raw_git_sha!r}")
    else:
        clean_rec_git_sha = str(raw_git_sha).strip().lower()
        eff_expected_commit: Optional[str] = None
        if expected_commit_sha is not None and str(expected_commit_sha).strip():
            raw_exp_c = str(expected_commit_sha).strip().lower()
            if not is_valid_git_commit_sha(raw_exp_c):
                failures.append(f"invalid_expected_commit_sha:{expected_commit_sha!r}")
            else:
                eff_expected_commit = raw_exp_c
        elif strict_provenance:
            try:
                eff_expected_commit = resolve_git_commit_sha(
                    repo_root,
                    strict_provenance=True,
                )
            except ValueError as exc:
                failures.append(f"strict_provenance_commit_resolution_failed:{exc}")
        if eff_expected_commit is not None and clean_rec_git_sha != eff_expected_commit:
            failures.append(
                f"git_commit_sha_mismatch:expected={eff_expected_commit},receipt={clean_rec_git_sha}"
            )

    top_cnt_strict_ok, top_cnt_reasons = _has_positive_measured_counts(receipt_dict)
    checked["top_level_counts_valid"] = top_cnt_strict_ok
    if not top_cnt_strict_ok:
        for tcr in top_cnt_reasons:
            failures.append(f"top_level.{tcr}")

    raw_top_log_sha = receipt_dict.get("log_sha256")
    checked["log_sha256"] = raw_top_log_sha
    if not is_valid_nonzero_sha256(raw_top_log_sha):
        failures.append(f"missing_or_invalid_top_level_log_sha256:{raw_top_log_sha!r}")

    seal_target = unmodified_receipt_for_seal if unmodified_receipt_for_seal is not None else receipt_dict
    rec_alg = seal_target.get("receipt_integrity_algorithm")
    rec_seal = seal_target.get("receipt_integrity_hmac_sha256")
    checked["receipt_integrity_algorithm"] = rec_alg
    if rec_alg != RECEIPT_INTEGRITY_ALGORITHM:
        failures.append(f"missing_or_invalid_receipt_integrity_algorithm:{rec_alg!r}")
    if not is_valid_nonzero_sha256(rec_seal):
        failures.append(f"missing_or_invalid_receipt_integrity_hmac_sha256:{rec_seal!r}")
    elif rec_alg == RECEIPT_INTEGRITY_ALGORITHM:
        try:
            expected_seal = compute_receipt_integrity_seal(seal_target, hmac_key=hmac_key)
            if not hmac.compare_digest(str(rec_seal).strip().lower(), expected_seal.lower()):
                failures.append("receipt_integrity_hmac_sha256_mismatch")
        except ValueError as exc:
            failures.append(f"receipt_integrity_hmac_key_error:{exc}")

    for rk, rval in receipt_dict.items():
        rk_str = str(rk)
        if _BOOL_OUTCOME_KEY_RE.search(rk_str) and (isinstance(rval, bool) or rk_str != "passed"):
            checked[rk_str] = rval
            if not (isinstance(rval, bool) and rval is True):
                failures.append(f"{rk_str}={rval!r}")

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

    measured_suite_count = 0
    valid_suite_evidence_names: Set[str] = set()
    valid_passing_canonical_suites: Set[str] = set()

    if "suite_evidence" in receipt_dict:
        suite_ev_obj = receipt_dict["suite_evidence"]
        if not isinstance(suite_ev_obj, Mapping) or len(suite_ev_obj) == 0:
            failures.append("empty_or_invalid_suite_evidence_mapping")
        else:
            for s_name_raw, s_ev in suite_ev_obj.items():
                s_name = str(s_name_raw)
                label = f"suite_evidence.{s_name}"
                if not isinstance(s_ev, Mapping):
                    failures.append(f"{label}_not_a_mapping")
                    continue
                _check_execution_mapping_honesty(s_ev, f"{label}.", checked, failures)
                failures.extend(_verify_device_upstream_manifest_binding(s_ev))

                raw_st = s_ev.get("status", "passed")
                checked[label] = raw_st
                if not _is_passed_value(raw_st):
                    failures.append(f"{label}.status={raw_st!r}")
                cnt_ok, cnt_reasons = _has_positive_measured_counts(s_ev)
                if not cnt_ok:
                    for cr in cnt_reasons:
                        failures.append(f"{label}.{cr}")

                ev_src = s_ev.get("evidence_source")
                if not isinstance(ev_src, str) or not ev_src.strip() or ev_src.strip().lower().startswith(
                    ("manual", "fabricated")
                ):
                    failures.append(f"{label}.missing_or_fabricated_evidence_source:{ev_src!r}")

                s_log_sha = s_ev.get("log_sha256")
                if not is_valid_nonzero_sha256(s_log_sha):
                    failures.append(f"{label}.missing_or_invalid_log_sha256:{s_log_sha!r}")

                art_shas = s_ev.get("artifact_sha256s")
                if not isinstance(art_shas, Mapping) or len(art_shas) == 0:
                    failures.append(f"{label}.missing_or_empty_artifact_sha256s")
                else:
                    for ak_raw, asha_raw in art_shas.items():
                        if not is_valid_nonzero_sha256(asha_raw):
                            failures.append(f"{label}.invalid_artifact_sha256:{ak_raw}")

                if (
                    _is_passed_value(raw_st)
                    and cnt_ok
                    and isinstance(ev_src, str)
                    and bool(ev_src.strip())
                    and is_valid_nonzero_sha256(s_log_sha)
                    and isinstance(art_shas, Mapping)
                    and len(art_shas) > 0
                ):
                    valid_suite_evidence_names.add(s_name)
                    measured_suite_count += 1

    for map_key in ("outcomes", "suites"):
        if map_key in receipt_dict:
            sub = receipt_dict.get(map_key)
            if not isinstance(sub, Mapping) or len(sub) == 0:
                failures.append(f"empty_or_invalid_{map_key}_mapping")
            else:
                for name_raw, val in sub.items():
                    name = str(name_raw)
                    label = f"{map_key}.{name}"
                    if isinstance(val, Mapping):
                        raw_v = val.get("outcome", val.get("status", val.get("passed")))
                        _check_execution_mapping_honesty(val, f"{label}.", checked, failures)
                        failures.extend(_verify_device_upstream_manifest_binding(val))
                        checked[label] = raw_v
                        if not _is_passed_value(raw_v):
                            failures.append(f"{label}={raw_v!r}")
                        cnt_ok, cnt_reasons = _has_positive_measured_counts(val)
                        if not cnt_ok:
                            for cr in cnt_reasons:
                                failures.append(f"{label}.{cr}")
                        if not is_valid_nonzero_sha256(val.get("log_sha256")):
                            failures.append(f"{label}.missing_or_invalid_log_sha256")
                        elif cnt_ok and _is_passed_value(raw_v):
                            measured_suite_count += 1
                            if name in CANONICAL_ALL_SUITES:
                                valid_passing_canonical_suites.add(name)
                    else:
                        checked[label] = val
                        if not _is_passed_value(val):
                            failures.append(f"{label}={val!r}")
                        elif name not in valid_suite_evidence_names:
                            failures.append(f"{label}_missing_measured_suite_evidence")
                        elif name in CANONICAL_ALL_SUITES:
                            valid_passing_canonical_suites.add(name)

    if "outcomes" not in receipt_dict and "suites" not in receipt_dict:
        for s_ev_name in valid_suite_evidence_names:
            if s_ev_name in CANONICAL_ALL_SUITES:
                valid_passing_canonical_suites.add(s_ev_name)

    if "sessions" in receipt_dict:
        sessions = receipt_dict.get("sessions")
        if not isinstance(sessions, Sequence) or isinstance(sessions, (str, bytes)) or len(sessions) == 0:
            failures.append("empty_or_invalid_sessions_list")
        else:
            for idx, sess in enumerate(sessions):
                label = f"sessions[{idx}]"
                if not isinstance(sess, Mapping):
                    checked[label] = sess
                    failures.append(f"{label}_missing_measured_session_counts")
                    continue
                raw_v = sess.get("outcome", sess.get("status", sess.get("passed")))
                _check_execution_mapping_honesty(sess, f"{label}.", checked, failures)
                failures.extend(_verify_device_upstream_manifest_binding(sess))
                checked[label] = raw_v
                if not _is_passed_value(raw_v):
                    failures.append(f"{label}={raw_v!r}")
                cnt_ok, cnt_reasons = _has_positive_measured_counts(sess)
                if not cnt_ok:
                    for cr in cnt_reasons:
                        failures.append(f"{label}.{cr}")
                elif _is_passed_value(raw_v):
                    measured_suite_count += 1

    eff_req_roles: Tuple[str, ...]
    if required_artifacts is not None:
        eff_req_roles = tuple(normalize_artifact_key(str(k)) for k in required_artifacts if str(k).strip())
    else:
        eff_req_roles = tuple(_extract_receipt_artifact_digests(receipt_dict).keys())
    failures.extend(
        evaluate_canonical_suite_coverage(
            receipt_dict,
            valid_passing_canonical_suites,
            eff_req_roles,
        )
    )

    if not checked:
        failures.append("no_verification_outcomes_present_in_receipt")
    elif measured_suite_count <= 0:
        failures.append("missing_measured_test_execution_counts_or_suite_evidence")

    needs_session_and_log = bool(
        require_release_grade_evidence
        or (
            "upstream_manifest_artifacts" in receipt_dict
            and receipt_dict["upstream_manifest_artifacts"] is not None
        )
    )
    if needs_session_and_log:
        has_valid_sid = is_valid_identity_token(receipt_dict.get("session_id"))
        has_valid_log_sha = is_valid_nonzero_sha256(receipt_dict.get("session_log_sha256"))
        has_valid_target_id = any(
            is_valid_identity_token(receipt_dict.get(tk))
            for tk in ("build_id", "simulator_udid", "device_udid", "device_serial")
        )

        suite_ev_map = receipt_dict.get("suite_evidence")
        if isinstance(suite_ev_map, Mapping) and suite_ev_map:
            for s_name_raw, s_ev in suite_ev_map.items():
                if not isinstance(s_ev, Mapping):
                    continue
                if is_valid_identity_token(s_ev.get("session_id")):
                    has_valid_sid = True
                if is_valid_nonzero_sha256(s_ev.get("session_log_sha256")):
                    has_valid_log_sha = True
                if any(
                    is_valid_identity_token(s_ev.get(tk))
                    for tk in ("build_id", "simulator_udid", "device_udid", "device_serial")
                ):
                    has_valid_target_id = True
                if require_release_grade_evidence:
                    ev_src_str = str(s_ev.get("evidence_source") or "")
                    if not ev_src_str.startswith("repo_contracts_json:"):
                        if not is_valid_identity_token(s_ev.get("session_id")) and not is_valid_identity_token(
                            receipt_dict.get("session_id")
                        ):
                            failures.append(f"suite_evidence.{s_name_raw}.missing_session_id")
                        if not is_valid_nonzero_sha256(s_ev.get("session_log_sha256")):
                            failures.append(f"suite_evidence.{s_name_raw}.missing_or_invalid_session_log_sha256")

        sessions_seq = receipt_dict.get("sessions")
        if isinstance(sessions_seq, Sequence) and not isinstance(sessions_seq, (str, bytes)):
            for idx, sess in enumerate(sessions_seq):
                if not isinstance(sess, Mapping):
                    continue
                if is_valid_identity_token(sess.get("session_id")):
                    has_valid_sid = True
                elif require_release_grade_evidence:
                    failures.append(f"sessions[{idx}].missing_session_id")
                if is_valid_nonzero_sha256(sess.get("session_log_sha256")):
                    has_valid_log_sha = True
                elif require_release_grade_evidence:
                    failures.append(f"sessions[{idx}].missing_or_invalid_session_log_sha256")
                if any(
                    is_valid_identity_token(sess.get(tk))
                    for tk in ("build_id", "simulator_udid", "device_udid", "device_serial")
                ):
                    has_valid_target_id = True

        if not has_valid_sid:
            failures.append("missing_or_invalid_receipt_session_id")
        if not has_valid_log_sha:
            failures.append("missing_or_invalid_receipt_session_log_sha256")
        if require_release_grade_evidence and not has_valid_target_id:
            failures.append(
                "missing_or_invalid_target_or_build_identity:require_build_id_or_simulator_udid_or_device_udid_or_device_serial"
            )

    return (len(failures) == 0), failures, checked


def verify_receipt_bound_to_artifacts(
    receipt_dict: Mapping[str, Any],
    artifact_paths: Mapping[str, Union[str, os.PathLike[str]]],
    *,
    required_artifacts: Sequence[str] = CANONICAL_FOUR_ARTIFACTS,
    expected_artifact_sha256s: Optional[Mapping[str, str]] = None,
    upstream_manifest_artifacts: Optional[Mapping[str, Any]] = None,
    require_release_grade_evidence: bool = False,
    session_log_paths: Optional[Mapping[str, Union[str, os.PathLike[str]]]] = None,
    expected_commit_sha: Optional[str] = None,
    strict_provenance: bool = False,
    repo_root: pathlib.Path = DEFAULT_REPO_ROOT,
    hmac_key: Optional[Union[str, bytes]] = None,
    tested_apk_sha256: Optional[str] = None,
    tested_test_apk_sha256: Optional[str] = None,
    require_release_signing: Optional[bool] = None,
) -> Dict[str, Any]:
    """Fail-closed Lean `MS8` validator binding executed test receipts to on-disk & expected artifact SHA-256 digests."""
    if not isinstance(receipt_dict, Mapping):
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_MISSING_DIGEST,
            "full_four_artifact_release_certified": False,
            "errors": ["receipt_dict_not_a_mapping"],
        }
    if not isinstance(artifact_paths, Mapping):
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_MISSING_DIGEST,
            "full_four_artifact_release_certified": False,
            "errors": ["artifact_paths_not_a_mapping"],
        }

    req_norm = tuple(normalize_artifact_key(k) for k in required_artifacts)
    if not req_norm:
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_MISSING_DIGEST,
            "full_four_artifact_release_certified": False,
            "errors": ["empty_required_artifacts_forbidden"],
        }

    norm_paths: Dict[str, pathlib.Path] = {
        normalize_artifact_key(str(k)): pathlib.Path(v) for k, v in artifact_paths.items()
    }
    receipt_digests = _extract_receipt_artifact_digests(receipt_dict)

    missing_or_invalid_errors: List[str] = []
    norm_cli_expected: Dict[str, str] = {}
    if expected_artifact_sha256s is not None:
        if not isinstance(expected_artifact_sha256s, Mapping):
            missing_or_invalid_errors.append("expected_artifact_sha256s_not_a_mapping")
        else:
            for raw_ek, raw_ev in expected_artifact_sha256s.items():
                nek = normalize_artifact_key(str(raw_ek))
                if not is_valid_nonzero_sha256(raw_ev):
                    missing_or_invalid_errors.append(f"invalid_expected_artifact_sha256_for:{nek}")
                else:
                    norm_cli_expected[nek] = str(raw_ev).strip().lower()

    norm_receipt_expected: Dict[str, str] = {}
    if "expected_artifact_sha256s" in receipt_dict and receipt_dict["expected_artifact_sha256s"] is not None:
        rec_exp_obj = receipt_dict["expected_artifact_sha256s"]
        if not isinstance(rec_exp_obj, Mapping) or len(rec_exp_obj) == 0:
            missing_or_invalid_errors.append("invalid_or_empty_receipt_expected_artifact_sha256s")
        else:
            for raw_rk, raw_rv in rec_exp_obj.items():
                nrk = normalize_artifact_key(str(raw_rk))
                if not is_valid_nonzero_sha256(raw_rv):
                    missing_or_invalid_errors.append(f"invalid_receipt_expected_sha256_for:{nrk}")
                else:
                    norm_receipt_expected[nrk] = str(raw_rv).strip().lower()

    norm_upstream_expected: Dict[str, str] = {}
    eff_upstream = (
        upstream_manifest_artifacts
        if upstream_manifest_artifacts is not None
        else receipt_dict.get("upstream_manifest_artifacts")
    )
    if eff_upstream is not None:
        if not isinstance(eff_upstream, Mapping) or len(eff_upstream) == 0:
            missing_or_invalid_errors.append("invalid_or_empty_upstream_manifest_artifacts")
        else:
            for raw_uk, raw_uv in eff_upstream.items():
                nuk = normalize_artifact_key(str(raw_uk))
                usha = (
                    raw_uv.get("sha256")
                    if isinstance(raw_uv, Mapping)
                    else raw_uv
                )
                if not is_valid_nonzero_sha256(usha):
                    missing_or_invalid_errors.append(f"invalid_upstream_manifest_sha256_for:{nuk}")
                else:
                    norm_upstream_expected[nuk] = str(usha).strip().lower()

    all_keys_to_check: List[str] = list(req_norm)
    for extra_k in sorted(set(norm_paths.keys()) | set(norm_cli_expected.keys()) | set(norm_receipt_expected.keys())):
        if extra_k not in all_keys_to_check:
            all_keys_to_check.append(extra_k)

    disk_digests: Dict[str, str] = {}
    disk_apk_signing_certs: Dict[str, Optional[str]] = {}
    normalized_receipt_digests: Dict[str, str] = {}
    enforce_rel_signing = _is_release_signing_required(require_release_signing)

    for key in all_keys_to_check:
        if key in norm_paths:
            try:
                disk_sha = compute_artifact_sha256(norm_paths[key])
                if key in ("apk", "android_test_apk"):
                    disk_cert = extract_apk_signing_cert_sha256(norm_paths[key])
                    disk_apk_signing_certs[key] = disk_cert
                    if enforce_rel_signing and disk_cert is None:
                        missing_or_invalid_errors.append(
                            f"missing_release_apk_signing_certificate:{key}"
                        )
                disk_digests[key] = disk_sha
            except ValueError as exc:
                missing_or_invalid_errors.append(f"invalid_staged_artifact_{key}:{exc}")
                continue
        elif key in req_norm:
            missing_or_invalid_errors.append(f"missing_artifact_path_for:{key}")
            continue

        rec_sha_raw = receipt_digests.get(key)
        if not is_valid_nonzero_sha256(rec_sha_raw):
            missing_or_invalid_errors.append(f"missing_or_placeholder_receipt_sha256_for:{key}")
            continue
        normalized_receipt_digests[key] = str(rec_sha_raw).strip().lower()

    rec_tested_apk, rec_tested_test_apk = _extract_receipt_tested_apk_digests(receipt_dict)
    connected_suite_names_set = set(CANONICAL_ANDROID_CONNECTED_SUITES) | {"android_instrumentation"}
    has_connected_android_suite = bool(eff_upstream is not None)
    for map_k in ("suite_evidence", "outcomes", "suites"):
        sub_m = receipt_dict.get(map_k)
        if isinstance(sub_m, Mapping) and any(str(sk) in connected_suite_names_set for sk in sub_m):
            has_connected_android_suite = True
            break

    clean_cli_tested_apk: Optional[str] = None
    if tested_apk_sha256 is not None and str(tested_apk_sha256).strip():
        cand_t_apk = str(tested_apk_sha256).strip().lower()
        if not is_valid_nonzero_sha256(cand_t_apk):
            missing_or_invalid_errors.append(f"invalid_tested_apk_sha256:{tested_apk_sha256!r}")
        else:
            clean_cli_tested_apk = cand_t_apk

    clean_cli_tested_test_apk: Optional[str] = None
    if tested_test_apk_sha256 is not None and str(tested_test_apk_sha256).strip():
        cand_t_tapk = str(tested_test_apk_sha256).strip().lower()
        if not is_valid_nonzero_sha256(cand_t_tapk):
            missing_or_invalid_errors.append(
                f"invalid_tested_test_apk_sha256:{tested_test_apk_sha256!r}"
            )
        else:
            clean_cli_tested_test_apk = cand_t_tapk

    if rec_tested_apk is not None and not is_valid_nonzero_sha256(rec_tested_apk):
        missing_or_invalid_errors.append(f"invalid_receipt_tested_apk_sha256:{rec_tested_apk!r}")
    if rec_tested_test_apk is not None and not is_valid_nonzero_sha256(rec_tested_test_apk):
        missing_or_invalid_errors.append(
            f"invalid_receipt_tested_test_apk_sha256:{rec_tested_test_apk!r}"
        )

    if strict_provenance and "apk" in all_keys_to_check and has_connected_android_suite:
        if rec_tested_apk is None:
            missing_or_invalid_errors.append("strict_provenance_missing_tested_apk_sha256")
        if eff_upstream is not None and "android_test_apk" in all_keys_to_check and rec_tested_test_apk is None:
            missing_or_invalid_errors.append("strict_provenance_missing_tested_test_apk_sha256")

    rec_artifacts_obj = receipt_dict.get("artifacts")
    if isinstance(rec_artifacts_obj, Mapping):
        for raw_ak, raw_aval in rec_artifacts_obj.items():
            nak = normalize_artifact_key(str(raw_ak))
            if nak in ("apk", "android_test_apk") and isinstance(raw_aval, Mapping):
                if "signing_cert_sha256" in raw_aval and raw_aval["signing_cert_sha256"] is not None:
                    if not is_valid_nonzero_sha256(raw_aval["signing_cert_sha256"]):
                        missing_or_invalid_errors.append(
                            f"invalid_receipt_signing_cert_sha256_for:{nak}"
                        )

    if missing_or_invalid_errors:
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_MISSING_DIGEST,
            "full_four_artifact_release_certified": False,
            "required_artifacts": list(req_norm),
            "staged_sha256": disk_digests,
            "receipt_sha256": normalized_receipt_digests,
            "errors": missing_or_invalid_errors,
        }

    mismatches: List[str] = []
    for key in all_keys_to_check:
        rec_sha = normalized_receipt_digests[key]
        if key in disk_digests and disk_digests[key] != rec_sha:
            mismatches.append(
                f"sha256_drift_{key}:staged={disk_digests[key]},receipt={rec_sha}"
            )
        if key in norm_cli_expected:
            if norm_cli_expected[key] != rec_sha:
                mismatches.append(
                    f"expected_sha256_receipt_mismatch_{key}:expected={norm_cli_expected[key]},receipt={rec_sha}"
                )
            if key in disk_digests and norm_cli_expected[key] != disk_digests[key]:
                mismatches.append(
                    f"expected_sha256_disk_mismatch_{key}:expected={norm_cli_expected[key]},staged={disk_digests[key]}"
                )
        if key in norm_receipt_expected and norm_receipt_expected[key] != rec_sha:
            mismatches.append(
                f"receipt_expected_sha256_mismatch_{key}:expected={norm_receipt_expected[key]},receipt={rec_sha}"
            )
        if key in norm_upstream_expected:
            if norm_upstream_expected[key] != rec_sha:
                mismatches.append(
                    f"upstream_manifest_sha256_mismatch_{key}:upstream={norm_upstream_expected[key]},receipt={rec_sha}"
                )
            if key in disk_digests and norm_upstream_expected[key] != disk_digests[key]:
                mismatches.append(
                    f"upstream_manifest_disk_sha256_mismatch_{key}:upstream={norm_upstream_expected[key]},staged={disk_digests[key]}"
                )

    suite_ev_obj = receipt_dict.get("suite_evidence")
    if isinstance(suite_ev_obj, Mapping):
        for s_name, s_ev in suite_ev_obj.items():
            if not isinstance(s_ev, Mapping):
                continue
            s_arts = s_ev.get("artifact_sha256s")
            if isinstance(s_arts, Mapping):
                for raw_ak, raw_asha in s_arts.items():
                    nak = normalize_artifact_key(str(raw_ak))
                    if is_valid_nonzero_sha256(raw_asha):
                        s_sha = str(raw_asha).strip().lower()
                        if nak in normalized_receipt_digests and s_sha != normalized_receipt_digests[nak]:
                            mismatches.append(
                                f"suite_evidence_sha256_mismatch_{s_name}_{nak}:suite={s_sha},receipt={normalized_receipt_digests[nak]}"
                            )
                        if nak in disk_digests and s_sha != disk_digests[nak]:
                            mismatches.append(
                                f"suite_evidence_disk_sha256_mismatch_{s_name}_{nak}:suite={s_sha},staged={disk_digests[nak]}"
                            )

    if isinstance(rec_artifacts_obj, Mapping):
        for raw_ak, raw_aval in rec_artifacts_obj.items():
            nak = normalize_artifact_key(str(raw_ak))
            if nak in ("apk", "android_test_apk") and isinstance(raw_aval, Mapping):
                rec_cert_raw = raw_aval.get("signing_cert_sha256")
                if is_valid_nonzero_sha256(rec_cert_raw) and nak in disk_apk_signing_certs:
                    rec_cert = str(rec_cert_raw).strip().lower()
                    disk_cert = disk_apk_signing_certs[nak]
                    if disk_cert != rec_cert:
                        mismatches.append(
                            f"apk_signing_cert_sha256_mismatch_{nak}:staged={disk_cert},receipt={rec_cert}"
                        )

    if "apk" in normalized_receipt_digests:
        staged_or_rec_apk = disk_digests.get("apk", normalized_receipt_digests["apk"])
        if rec_tested_apk is not None and is_valid_nonzero_sha256(rec_tested_apk):
            if rec_tested_apk != staged_or_rec_apk:
                mismatches.append(
                    f"tested_apk_sha256_mismatch:staged={staged_or_rec_apk},tested={rec_tested_apk}"
                )
        if clean_cli_tested_apk is not None:
            if clean_cli_tested_apk != staged_or_rec_apk:
                mismatches.append(
                    f"tested_apk_sha256_mismatch:staged={staged_or_rec_apk},tested={clean_cli_tested_apk}"
                )
            if rec_tested_apk is not None and is_valid_nonzero_sha256(rec_tested_apk) and rec_tested_apk != clean_cli_tested_apk:
                mismatches.append(
                    f"tested_apk_sha256_receipt_mismatch:cli={clean_cli_tested_apk},receipt={rec_tested_apk}"
                )

    if "android_test_apk" in normalized_receipt_digests:
        staged_or_rec_tapk = disk_digests.get(
            "android_test_apk",
            normalized_receipt_digests["android_test_apk"],
        )
        if rec_tested_test_apk is not None and is_valid_nonzero_sha256(rec_tested_test_apk):
            if rec_tested_test_apk != staged_or_rec_tapk:
                mismatches.append(
                    f"tested_test_apk_sha256_mismatch:staged={staged_or_rec_tapk},tested={rec_tested_test_apk}"
                )
        if clean_cli_tested_test_apk is not None:
            if clean_cli_tested_test_apk != staged_or_rec_tapk:
                mismatches.append(
                    f"tested_test_apk_sha256_mismatch:staged={staged_or_rec_tapk},tested={clean_cli_tested_test_apk}"
                )
            if (
                rec_tested_test_apk is not None
                and is_valid_nonzero_sha256(rec_tested_test_apk)
                and rec_tested_test_apk != clean_cli_tested_test_apk
            ):
                mismatches.append(
                    f"tested_test_apk_sha256_receipt_mismatch:cli={clean_cli_tested_test_apk},receipt={rec_tested_test_apk}"
                )

    if mismatches:
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_HASH_MISMATCH,
            "full_four_artifact_release_certified": False,
            "required_artifacts": list(req_norm),
            "staged_sha256": disk_digests,
            "receipt_sha256": normalized_receipt_digests,
            "errors": mismatches,
        }

    eff_receipt_dict: Dict[str, Any] = dict(receipt_dict)
    if upstream_manifest_artifacts is not None and "upstream_manifest_artifacts" not in eff_receipt_dict:
        eff_receipt_dict["upstream_manifest_artifacts"] = upstream_manifest_artifacts

    log_verification_errors: List[str] = []
    verified_on_disk_log_count = 0
    suite_ev_lookup = (
        eff_receipt_dict.get("suite_evidence")
        if isinstance(eff_receipt_dict.get("suite_evidence"), Mapping)
        else {}
    )
    if session_log_paths:
        for raw_lbl, raw_lp in session_log_paths.items():
            try:
                disk_log_sha = measure_session_log_sha256(raw_lp)
            except ValueError as exc:
                log_verification_errors.append(f"invalid_session_log_{raw_lbl}:{exc}")
                continue
            if raw_lbl == "__top__":
                rec_top_lsha = str(eff_receipt_dict.get("log_sha256") or "").strip().lower()
                rec_sess_lsha = str(eff_receipt_dict.get("session_log_sha256") or "").strip().lower()
                if not is_valid_nonzero_sha256(rec_top_lsha) and not is_valid_nonzero_sha256(rec_sess_lsha):
                    log_verification_errors.append("receipt_missing_top_level_log_sha256")
                else:
                    if is_valid_nonzero_sha256(rec_top_lsha) and rec_top_lsha != disk_log_sha:
                        log_verification_errors.append(
                            f"top_level_log_sha256_mismatch:disk={disk_log_sha},receipt={rec_top_lsha}"
                        )
                    if is_valid_nonzero_sha256(rec_sess_lsha) and rec_sess_lsha != disk_log_sha:
                        log_verification_errors.append(
                            f"top_level_session_log_sha256_mismatch:disk={disk_log_sha},receipt={rec_sess_lsha}"
                        )
                    if require_release_grade_evidence and not is_valid_nonzero_sha256(rec_sess_lsha):
                        log_verification_errors.append("receipt_missing_top_level_session_log_sha256")
                    verified_on_disk_log_count += 1
            else:
                s_entry = suite_ev_lookup.get(raw_lbl) if isinstance(suite_ev_lookup, Mapping) else None
                if not isinstance(s_entry, Mapping):
                    log_verification_errors.append(f"missing_suite_evidence_for_session_log:{raw_lbl}")
                else:
                    rec_s_lsha = str(s_entry.get("log_sha256") or "").strip().lower()
                    rec_s_sess_sha = str(s_entry.get("session_log_sha256") or "").strip().lower()
                    if not is_valid_nonzero_sha256(rec_s_lsha) and not is_valid_nonzero_sha256(rec_s_sess_sha):
                        log_verification_errors.append(f"suite_evidence_missing_log_sha256:{raw_lbl}")
                    else:
                        if is_valid_nonzero_sha256(rec_s_lsha) and rec_s_lsha != disk_log_sha:
                            log_verification_errors.append(
                                f"suite_log_sha256_mismatch_{raw_lbl}:disk={disk_log_sha},receipt={rec_s_lsha}"
                            )
                        if is_valid_nonzero_sha256(rec_s_sess_sha) and rec_s_sess_sha != disk_log_sha:
                            log_verification_errors.append(
                                f"suite_session_log_sha256_mismatch_{raw_lbl}:disk={disk_log_sha},receipt={rec_s_sess_sha}"
                            )
                        if require_release_grade_evidence and not is_valid_nonzero_sha256(rec_s_sess_sha):
                            log_verification_errors.append(f"suite_evidence_missing_session_log_sha256:{raw_lbl}")
                        verified_on_disk_log_count += 1

    if strict_provenance and verified_on_disk_log_count == 0:
        if isinstance(suite_ev_lookup, Mapping):
            for s_lbl, s_entry in suite_ev_lookup.items():
                if not isinstance(s_entry, Mapping):
                    continue
                cand_lp = s_entry.get("session_log_path") or s_entry.get("log_path")
                if isinstance(cand_lp, str) and cand_lp.strip():
                    try:
                        d_sha = measure_session_log_sha256(cand_lp.strip())
                        rec_s_lsha = str(s_entry.get("log_sha256") or "").strip().lower()
                        if is_valid_nonzero_sha256(rec_s_lsha) and rec_s_lsha == d_sha:
                            verified_on_disk_log_count += 1
                        else:
                            log_verification_errors.append(
                                f"strict_provenance_suite_log_sha256_mismatch_{s_lbl}:disk={d_sha},receipt={rec_s_lsha}"
                            )
                    except ValueError as exc:
                        log_verification_errors.append(f"strict_provenance_invalid_suite_log_{s_lbl}:{exc}")
        top_lp = eff_receipt_dict.get("session_log_path") or eff_receipt_dict.get("log_path")
        if verified_on_disk_log_count == 0 and isinstance(top_lp, str) and top_lp.strip():
            try:
                d_sha = measure_session_log_sha256(top_lp.strip())
                rec_top_lsha = str(eff_receipt_dict.get("log_sha256") or "").strip().lower()
                if is_valid_nonzero_sha256(rec_top_lsha) and rec_top_lsha == d_sha:
                    verified_on_disk_log_count += 1
                else:
                    log_verification_errors.append(
                        f"strict_provenance_top_log_sha256_mismatch:disk={d_sha},receipt={rec_top_lsha}"
                    )
            except ValueError as exc:
                log_verification_errors.append(f"strict_provenance_invalid_top_log:{exc}")
        if verified_on_disk_log_count == 0:
            log_verification_errors.append("strict_provenance_requires_verified_on_disk_execution_logs")

    suites_ok, suite_failures, checked_outcomes = _evaluate_receipt_outcomes(
        eff_receipt_dict,
        require_release_grade_evidence=require_release_grade_evidence,
        required_artifacts=req_norm,
        expected_commit_sha=expected_commit_sha,
        strict_provenance=strict_provenance,
        repo_root=repo_root,
        hmac_key=hmac_key,
        unmodified_receipt_for_seal=receipt_dict,
    )
    all_suite_errors = list(log_verification_errors) + list(suite_failures)
    if not suites_ok or log_verification_errors:
        return {
            "ok": False,
            "decision": DECISION_BLOCKED_FAILED_SUITE,
            "full_four_artifact_release_certified": False,
            "required_artifacts": list(req_norm),
            "staged_sha256": disk_digests,
            "receipt_sha256": normalized_receipt_digests,
            "checked_outcomes": checked_outcomes,
            "errors": all_suite_errors,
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
    require_package_swift_ios17: bool = True,
    allow_generated_xcodeproj: bool = False,
) -> Dict[str, Any]:
    """Run all repository-level `P1 #7` / `P1 #9` / `P2 #10e` parity checks across ABI, deployment targets, versions, and `.xcodeproj` hygiene."""
    abi_report = verify_header_and_abi_contracts(repo_root)
    ios_report = verify_ios_deployment_targets(
        repo_root,
        require_package_swift_ios17=require_package_swift_ios17,
    )
    version_report = verify_version_alignment(repo_root)
    hygiene_report = verify_xcode_project_hygiene(
        repo_root,
        allow_generated_xcodeproj=allow_generated_xcodeproj,
    )

    all_ok = bool(
        abi_report["ok"]
        and ios_report["ok"]
        and version_report["ok"]
        and hygiene_report["ok"]
    )
    return {
        "schema_version": SCHEMA_VERSION,
        "generated_utc": utc_now_iso(),
        "repo_root": str(repo_root),
        "ok": all_ok,
        "status": "VERIFIED_REPO_CONTRACTS" if all_ok else "FAIL_CLOSED",
        "abi_and_readme_parity": abi_report,
        "ios_deployment_targets": ios_report,
        "version_alignment": version_report,
        "xcode_project_hygiene": hygiene_report,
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

    evidence_log_sha: Optional[str] = None
    try:
        if len(xml_files) == 1:
            evidence_log_sha, _ = _sha256_regular_file(xml_files[0])
        else:
            jh = hashlib.sha256()
            jh.update(b"SELFWARE_JUNIT_XML_BUNDLE_SHA256_V1\x00")
            for xf_item in xml_files:
                xf_sha, xf_len = _sha256_regular_file(xf_item)
                rel_xf = xf_item.relative_to(p).as_posix() if p.is_dir() else xf_item.name
                jh.update((rel_xf + "\x00" + str(xf_len) + "\x00" + xf_sha + "\n").encode("utf-8"))
            evidence_log_sha = jh.hexdigest()
    except ValueError:
        evidence_log_sha = None

    return {
        "status": status,
        "verified": status == "passed",
        "xml_files_count": len(xml_files),
        "suites_seen": suites_seen,
        "tests_total": tests_total,
        "executed_tests": passed_tests + failed_tests + error_tests,
        "passed_tests": passed_tests,
        "failed_tests": failed_tests,
        "error_tests": error_tests,
        "skipped_tests": skipped_tests,
        "evidence_source": f"junit_xml:{p}",
        "evidence_log_sha256": evidence_log_sha,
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


def derive_stage_evidence_from_validation_report(
    report_json_path: Union[str, os.PathLike[str]],
) -> Tuple[Dict[str, str], Dict[str, Dict[str, Any]], List[str]]:
    """Derive per-stage outcome mapping and measured `suite_evidence` entries from `mobile_validation_report.json`."""
    p = pathlib.Path(report_json_path)
    if p.is_symlink() or not p.is_file():
        return {}, {}, [f"missing_or_symlink_validation_report:{p}"]
    try:
        _sha256_regular_file(p)
    except ValueError as exc:
        return {}, {}, [f"invalid_validation_report_file:{p}:{exc}"]
    try:
        data = json.loads(p.read_text(encoding="utf-8"))
    except Exception as exc:
        return {}, {}, [f"invalid_validation_report_json:{p}:{exc}"]
    if not isinstance(data, Mapping):
        return {}, {}, [f"validation_report_not_a_mapping:{p}"]

    stages = data.get("stages")
    if not isinstance(stages, Sequence) or isinstance(stages, (str, bytes)) or len(stages) == 0:
        return {}, {}, [f"validation_report_missing_or_empty_stages:{p}"]

    report_verified = data.get("overall_status") == "PASS" and data.get("verified") is True
    summary = data.get("summary") if isinstance(data.get("summary"), Mapping) else {}
    sum_passed = _as_strict_int(summary.get("passed", 0))
    if sum_passed is not None and sum_passed <= 0:
        report_verified = False

    embedded_arts = _extract_receipt_artifact_digests(data)
    valid_embedded_arts = {
        k: str(v).strip().lower()
        for k, v in embedded_arts.items()
        if is_valid_nonzero_sha256(v)
    }

    stage_outcomes: Dict[str, str] = {}
    stage_evidence: Dict[str, Dict[str, Any]] = {}
    errors: List[str] = []

    for idx, st in enumerate(stages):
        if not isinstance(st, Mapping):
            errors.append(f"stage_row_not_a_mapping:{idx}")
            continue
        sid = str(st.get("id", "")).strip() or f"stage_{idx}"
        mapped = _map_stage_status_to_receipt_status(st.get("status"))
        if not report_verified and mapped == "passed":
            mapped = "unverified"
        stage_outcomes[sid] = mapped
        if mapped != "passed":
            errors.append(f"stage_{sid}={mapped}")

        st_exec = _as_strict_int(st.get("executed_tests", st.get("tests_executed")))
        st_pass = _as_strict_int(st.get("passed_tests", st.get("tests_passed")))
        st_fail = _as_strict_int(st.get("failed_tests", st.get("tests_failed")))
        if mapped == "passed":
            if (
                st_exec is None
                or st_exec <= 0
                or st_pass is None
                or st_pass <= 0
                or st_pass > st_exec
                or (st_fail is not None and st_fail != 0)
            ):
                mapped = "failed"
                stage_outcomes[sid] = "failed"
                eff_exec = st_exec if (st_exec is not None and st_exec > 0) else 0
                eff_pass = st_pass if (st_pass is not None and st_pass > 0) else 0
                eff_fail = st_fail if (st_fail is not None and st_fail > 0) else 1
                eff_skip = 0
                errors.append(f"stage_{sid}_missing_positive_measured_test_counts")
            else:
                eff_exec = st_exec
                eff_pass = st_pass
                eff_fail = 0
                eff_skip = 0
        elif mapped == "failed":
            eff_exec = st_exec if (st_exec is not None and st_exec > 0) else 0
            eff_pass = st_pass if (st_pass is not None and st_pass >= 0) else 0
            eff_fail = st_fail if (st_fail is not None and st_fail > 0) else 1
            eff_skip = 0
        elif mapped == "skipped":
            eff_exec = 0
            eff_pass = 0
            eff_fail = 0
            eff_skip = 1
        else:
            eff_exec = 0
            eff_pass = 0
            eff_fail = 0
            eff_skip = 0

        st_session_meta: Dict[str, Any] = {}
        raw_st_sid = st.get("session_id") if st.get("session_id") is not None else data.get("session_id")
        if raw_st_sid is not None:
            if not is_valid_identity_token(raw_st_sid):
                mapped = "failed"
                stage_outcomes[sid] = "failed"
                eff_fail = max(1, eff_fail)
                errors.append(f"stage_{sid}_invalid_session_id:{raw_st_sid!r}")
            else:
                st_session_meta["session_id"] = str(raw_st_sid).strip()

        for tk in ("build_id", "simulator_udid", "device_udid", "device_serial"):
            raw_tk = st.get(tk) if st.get(tk) is not None else data.get(tk)
            if raw_tk is not None:
                if not is_valid_identity_token(raw_tk):
                    mapped = "failed"
                    stage_outcomes[sid] = "failed"
                    eff_fail = max(1, eff_fail)
                    errors.append(f"stage_{sid}_invalid_{tk}:{raw_tk!r}")
                else:
                    st_session_meta[tk] = str(raw_tk).strip()

        raw_log_path = st.get("log") or st.get("session_log_path")
        raw_log_sha = st.get("session_log_sha256")
        resolved_log_sha: Optional[str] = None
        if isinstance(raw_log_path, str) and raw_log_path.strip():
            lp_cand = pathlib.Path(raw_log_path.strip())
            if lp_cand.exists() or lp_cand.is_symlink():
                try:
                    resolved_log_sha = measure_session_log_sha256(lp_cand)
                    st_session_meta["session_log_path"] = str(lp_cand)
                except ValueError as exc:
                    mapped = "failed"
                    stage_outcomes[sid] = "failed"
                    eff_fail = max(1, eff_fail)
                    errors.append(f"stage_{sid}_invalid_log_file:{exc}")
        if raw_log_sha is not None:
            if not is_valid_nonzero_sha256(raw_log_sha):
                mapped = "failed"
                stage_outcomes[sid] = "failed"
                eff_fail = max(1, eff_fail)
                errors.append(f"stage_{sid}_invalid_session_log_sha256:{raw_log_sha!r}")
            else:
                clean_lsha = str(raw_log_sha).strip().lower()
                if resolved_log_sha is not None and resolved_log_sha != clean_lsha:
                    mapped = "failed"
                    stage_outcomes[sid] = "failed"
                    eff_fail = max(1, eff_fail)
                    errors.append(f"stage_{sid}_log_sha256_mismatch:{resolved_log_sha}!={clean_lsha}")
                resolved_log_sha = clean_lsha
        if resolved_log_sha is not None:
            st_session_meta["session_log_sha256"] = resolved_log_sha

        report_file_lsha: Optional[str] = resolved_log_sha
        if report_file_lsha is None:
            for top_lk in ("log_sha256", "session_log_sha256"):
                if is_valid_nonzero_sha256(data.get(top_lk)):
                    report_file_lsha = str(data[top_lk]).strip().lower()
                    break
        if report_file_lsha is None:
            try:
                report_file_lsha, _ = _sha256_regular_file(p)
            except ValueError:
                report_file_lsha = None

        stage_evidence[sid] = {
            "status": mapped,
            "verified": mapped == "passed",
            "executed_tests": eff_exec,
            "passed_tests": eff_pass,
            "failed_tests": eff_fail,
            "error_tests": 0,
            "skipped_tests": eff_skip,
            "evidence_source": f"validation_report_json:{p}#{sid}",
            "evidence_log_sha256": report_file_lsha,
            "embedded_artifact_sha256s": dict(valid_embedded_arts),
            "session_metadata": st_session_meta,
        }

    missing_hashes = data.get("missing_artifact_hashes")
    if isinstance(missing_hashes, Sequence) and not isinstance(missing_hashes, (str, bytes)):
        if len(missing_hashes) > 0:
            stage_outcomes["artifact_hash_binding"] = "failed"
            stage_evidence["artifact_hash_binding"] = {
                "status": "failed",
                "verified": False,
                "executed_tests": 1,
                "passed_tests": 0,
                "failed_tests": 1,
                "error_tests": 0,
                "skipped_tests": 0,
                "evidence_source": f"validation_report_json:{p}#artifact_hash_binding",
                "embedded_artifact_sha256s": dict(valid_embedded_arts),
            }
            errors.append(f"missing_artifact_hashes:{list(missing_hashes)}")

    if data.get("overall_status") != "PASS" or data.get("verified") is not True:
        errors.append(
            f"validation_report_not_verified:overall_status={data.get('overall_status')!r},verified={data.get('verified')!r}"
        )

    return stage_outcomes, stage_evidence, errors


def derive_stage_outcomes_from_validation_report(
    report_json_path: Union[str, os.PathLike[str]],
) -> Tuple[Dict[str, str], List[str]]:
    """Derive per-stage outcome mapping directly from `mobile_simulator_validation.sh` `mobile_validation_report.json`."""
    stage_outcomes, _, errors = derive_stage_evidence_from_validation_report(report_json_path)
    return stage_outcomes, errors


def derive_outcome_from_json_path(json_path: Union[str, os.PathLike[str]]) -> Dict[str, Any]:
    """Derive an honest suite outcome (`passed`, `failed`, `dry_run`, `skipped`, `unverified`) strictly from a JSON evidence file."""
    p = pathlib.Path(json_path)
    if p.is_symlink():
        return {
            "status": "failed",
            "verified": False,
            "executed_tests": 0,
            "passed_tests": 0,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"json_evidence:{p}",
            "reasons": [f"symlink_json_evidence_rejected:{p}"],
        }
    if not p.is_file():
        return {
            "status": "failed",
            "verified": False,
            "executed_tests": 0,
            "passed_tests": 0,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"json_evidence:{p}",
            "reasons": [f"missing_json_evidence:{p}"],
        }
    try:
        json_file_sha, _ = _sha256_regular_file(p)
    except ValueError as exc:
        return {
            "status": "failed",
            "verified": False,
            "executed_tests": 0,
            "passed_tests": 0,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"json_evidence:{p}",
            "reasons": [f"invalid_json_evidence_file:{p}:{exc}"],
        }
    try:
        data = json.loads(p.read_text(encoding="utf-8"))
    except Exception as exc:
        return {
            "status": "failed",
            "verified": False,
            "executed_tests": 0,
            "passed_tests": 0,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"json_evidence:{p}",
            "reasons": [f"invalid_json_evidence:{p}:{exc}"],
        }
    if not isinstance(data, Mapping):
        return {
            "status": "failed",
            "verified": False,
            "executed_tests": 0,
            "passed_tests": 0,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"json_evidence:{p}",
            "reasons": [f"json_evidence_not_a_mapping:{p}"],
        }

    # Case 1: Repository contract report (`--check-repo-contracts` output or `check_all_repo_contracts` dict).
    rc_candidate: Optional[Mapping[str, Any]] = None
    if isinstance(data.get("repo_contracts"), Mapping):
        rc_candidate = data["repo_contracts"]
    elif "abi_and_readme_parity" in data and "version_alignment" in data:
        rc_candidate = data
    if rc_candidate is not None:
        req_sub_keys = ["abi_and_readme_parity", "ios_deployment_targets", "version_alignment"]
        if "xcode_project_hygiene" in rc_candidate:
            req_sub_keys.append("xcode_project_hygiene")
        sub_passed = sum(
            1
            for k in req_sub_keys
            if isinstance(rc_candidate.get(k), Mapping) and rc_candidate[k].get("ok") is True
        )
        sub_total = len(req_sub_keys)
        sub_ok = sub_passed == sub_total
        top_ok = (data.get("ok") is not False) and (rc_candidate.get("ok") is True)
        status_ok = rc_candidate.get("status") == "VERIFIED_REPO_CONTRACTS"
        if top_ok and sub_ok and status_ok:
            return {
                "status": "passed",
                "verified": True,
                "executed_tests": sub_total,
                "passed_tests": sub_passed,
                "failed_tests": 0,
                "error_tests": 0,
                "skipped_tests": 0,
                "evidence_source": f"repo_contracts_json:{p}",
                "evidence_log_sha256": json_file_sha,
                "reasons": [],
            }
        return {
            "status": "failed",
            "verified": False,
            "executed_tests": sub_total,
            "passed_tests": sub_passed,
            "failed_tests": max(1, sub_total - sub_passed),
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"repo_contracts_json:{p}",
            "evidence_log_sha256": json_file_sha,
            "reasons": [f"repo_contracts_failed:status={rc_candidate.get('status')!r}"],
        }

    # Case 2: `mobile_simulator_validation.sh` `mobile_validation_report.json` / `summary.json`.
    if isinstance(data.get("stages"), Sequence) and not isinstance(data.get("stages"), (str, bytes)):
        stage_outcomes, stage_evidence, stage_errors = derive_stage_evidence_from_validation_report(p)
        summary = data.get("summary") if isinstance(data.get("summary"), Mapping) else {}
        sum_failed = _as_strict_int(summary.get("failed", 0))
        sum_skipped = _as_strict_int(summary.get("skipped", 0))
        sum_passed = _as_strict_int(summary.get("passed", 0))
        if not stage_outcomes:
            return {
                "status": "failed",
                "verified": False,
                "executed_tests": 0,
                "passed_tests": 0,
                "failed_tests": 1,
                "error_tests": 0,
                "skipped_tests": 0,
                "evidence_source": f"validation_report_json:{p}",
                "reasons": stage_errors or ["empty_stages"],
            }
        embedded_arts_rep = {
            k: str(v).strip().lower()
            for k, v in _extract_receipt_artifact_digests(data).items()
            if is_valid_nonzero_sha256(v)
        }
        rep_session_meta: Dict[str, Any] = {}
        rep_meta_errors: List[str] = []
        for id_k in ("session_id", "build_id", "simulator_udid", "device_udid", "device_serial"):
            if id_k in data and data[id_k] is not None:
                if not is_valid_identity_token(data[id_k]):
                    rep_meta_errors.append(f"validation_report_invalid_{id_k}:{data[id_k]!r}")
                else:
                    rep_session_meta[id_k] = str(data[id_k]).strip()
        raw_rep_lp = data.get("session_log_path") or data.get("log_path")
        rep_disk_lsha: Optional[str] = None
        if isinstance(raw_rep_lp, str) and raw_rep_lp.strip():
            rep_lp_obj = pathlib.Path(raw_rep_lp.strip())
            if rep_lp_obj.exists() or rep_lp_obj.is_symlink():
                try:
                    rep_disk_lsha = measure_session_log_sha256(rep_lp_obj)
                    rep_session_meta["session_log_path"] = str(rep_lp_obj)
                except ValueError as exc:
                    rep_meta_errors.append(f"validation_report_invalid_session_log:{exc}")
        if "session_log_sha256" in data and data["session_log_sha256"] is not None:
            if not is_valid_nonzero_sha256(data["session_log_sha256"]):
                rep_meta_errors.append(
                    f"validation_report_invalid_session_log_sha256:{data['session_log_sha256']!r}"
                )
            else:
                clean_rep_lsha = str(data["session_log_sha256"]).strip().lower()
                if rep_disk_lsha is not None and rep_disk_lsha != clean_rep_lsha:
                    rep_meta_errors.append(
                        f"validation_report_session_log_sha256_mismatch:{rep_disk_lsha}!={clean_rep_lsha}"
                    )
                rep_disk_lsha = clean_rep_lsha
        if rep_disk_lsha is not None:
            rep_session_meta["session_log_sha256"] = rep_disk_lsha
        else:
            stage_lshas = sorted(
                {
                    str((ev.get("session_metadata") or {}).get("session_log_sha256", "")).strip().lower()
                    for ev in stage_evidence.values()
                    if isinstance(ev.get("session_metadata"), Mapping)
                    and is_valid_nonzero_sha256((ev.get("session_metadata") or {}).get("session_log_sha256"))
                }
            )
            if len(stage_lshas) == 1:
                rep_session_meta["session_log_sha256"] = stage_lshas[0]
            elif len(stage_lshas) > 1:
                joined_stage_shas = "\n".join(stage_lshas)
                rep_session_meta["session_log_sha256"] = hashlib.sha256(
                    joined_stage_shas.encode("utf-8")
                ).hexdigest()

        vals = list(stage_outcomes.values())
        cnt_pass = sum(1 for v in vals if v == "passed")
        cnt_fail = sum(1 for v in vals if v == "failed")
        cnt_skip = sum(1 for v in vals if v == "skipped")
        measured_stage_exec = sum(
            _as_strict_int(ev.get("executed_tests")) or 0
            for sid, ev in stage_evidence.items()
            if sid != "artifact_hash_binding"
        )
        measured_stage_pass = sum(
            _as_strict_int(ev.get("passed_tests")) or 0
            for sid, ev in stage_evidence.items()
            if sid != "artifact_hash_binding"
        )
        all_stage_errors = list(stage_errors) + rep_meta_errors
        if (
            any(v == "failed" for v in vals)
            or bool(rep_meta_errors)
            or (sum_failed is None or sum_failed > 0)
            or data.get("overall_status") == "FAIL"
        ):
            return {
                "status": "failed",
                "verified": False,
                "executed_tests": measured_stage_exec,
                "passed_tests": measured_stage_pass,
                "failed_tests": max(1, cnt_fail),
                "error_tests": 0,
                "skipped_tests": cnt_skip,
                "evidence_source": f"validation_report_json:{p}",
                "embedded_artifact_sha256s": embedded_arts_rep,
                "session_metadata": rep_session_meta,
                "stage_outcomes": stage_outcomes,
                "reasons": all_stage_errors or ["validation_report_stage_failed"],
            }
        if (
            any(v == "skipped" for v in vals)
            or (sum_skipped is None or sum_skipped > 0)
            or "SKIP" in str(data.get("overall_status", "")).upper()
        ):
            return {
                "status": "skipped",
                "verified": False,
                "executed_tests": measured_stage_exec,
                "passed_tests": measured_stage_pass,
                "failed_tests": 0,
                "error_tests": 0,
                "skipped_tests": max(1, cnt_skip),
                "evidence_source": f"validation_report_json:{p}",
                "embedded_artifact_sha256s": embedded_arts_rep,
                "session_metadata": rep_session_meta,
                "stage_outcomes": stage_outcomes,
                "reasons": all_stage_errors or ["validation_report_stage_skipped"],
            }
        if measured_stage_exec <= 0 or measured_stage_pass <= 0:
            return {
                "status": "failed",
                "verified": False,
                "executed_tests": measured_stage_exec,
                "passed_tests": measured_stage_pass,
                "failed_tests": 1,
                "error_tests": 0,
                "skipped_tests": cnt_skip,
                "evidence_source": f"validation_report_json:{p}",
                "embedded_artifact_sha256s": embedded_arts_rep,
                "session_metadata": rep_session_meta,
                "stage_outcomes": stage_outcomes,
                "reasons": all_stage_errors or ["validation_report_missing_positive_measured_test_counts"],
            }
        if (
            any(v != "passed" for v in vals)
            or (sum_passed is not None and sum_passed <= 0)
            or cnt_pass <= 0
            or data.get("overall_status") != "PASS"
            or data.get("verified") is not True
        ):
            return {
                "status": "unverified",
                "verified": False,
                "executed_tests": measured_stage_exec,
                "passed_tests": measured_stage_pass,
                "failed_tests": cnt_fail,
                "error_tests": 0,
                "skipped_tests": cnt_skip,
                "evidence_source": f"validation_report_json:{p}",
                "embedded_artifact_sha256s": embedded_arts_rep,
                "session_metadata": rep_session_meta,
                "stage_outcomes": stage_outcomes,
                "reasons": all_stage_errors or ["validation_report_unverified"],
            }
        return {
            "status": "passed",
            "verified": True,
            "executed_tests": measured_stage_exec,
            "passed_tests": measured_stage_pass,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"validation_report_json:{p}",
            "evidence_log_sha256": str(rep_session_meta.get("session_log_sha256") or json_file_sha),
            "embedded_artifact_sha256s": embedded_arts_rep,
            "session_metadata": rep_session_meta,
            "stage_outcomes": stage_outcomes,
            "reasons": [],
        }

    # Case 3: General JSON test / simulator / emulator / receipt evidence.
    reasons: List[str] = []
    if data.get("dry_run") is True or data.get("dryRun") is True:
        return {
            "status": "dry_run",
            "verified": False,
            "executed_tests": 0,
            "passed_tests": 0,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"json_evidence:{p}",
            "reasons": ["dry_run_evidence"],
        }

    raw_status = data.get("status", data.get("outcome"))
    norm_status = str(raw_status).strip().lower() if isinstance(raw_status, str) else ""
    if norm_status == "dry-run":
        norm_status = "dry_run"
    if norm_status == "dry_run":
        return {
            "status": "dry_run",
            "verified": False,
            "executed_tests": 0,
            "passed_tests": 0,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"json_evidence:{p}",
            "reasons": ["status=dry_run"],
        }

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

    for rk, rval in data.items():
        rk_str = str(rk)
        if _BOOL_OUTCOME_KEY_RE.search(rk_str) and (isinstance(rval, bool) or rk_str != "passed"):
            if not (isinstance(rval, bool) and rval is True):
                has_hard_fail = True
                reasons.append(f"{rk_str}={rval!r}")

    if "exit_code" in data:
        ec = _as_strict_int(data["exit_code"])
        if ec is None or ec != 0:
            has_hard_fail = True
            reasons.append(f"exit_code={data['exit_code']!r}")

    measured_failed = 0
    has_explicit_zero_fail = False
    for fail_key in ("failures", "failed", "failed_tests", "errors", "error_tests"):
        if fail_key in data:
            fv = _as_strict_int(data[fail_key])
            if fv is None or fv != 0:
                has_hard_fail = True
                if fv is not None and fv > 0:
                    measured_failed += fv
                reasons.append(f"{fail_key}={data[fail_key]!r}")
            elif fail_key in ("failures", "failed", "failed_tests"):
                has_explicit_zero_fail = True

    measured_skipped = 0
    for skip_key in ("skipped", "skipped_tests", "ignored", "assumption_failures"):
        if skip_key in data:
            sv = _as_strict_int(data[skip_key])
            if sv is None or sv < 0:
                has_hard_fail = True
                reasons.append(f"{skip_key}={data[skip_key]!r}")
            elif sv > 0:
                has_skip = True
                measured_skipped += sv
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
                    return {
                        "status": "dry_run",
                        "verified": False,
                        "executed_tests": 0,
                        "passed_tests": 0,
                        "failed_tests": 0,
                        "error_tests": 0,
                        "skipped_tests": 0,
                        "evidence_source": f"json_evidence:{p}",
                        "reasons": [f"{mode_key}={mv}"],
                    }
                reasons.append(f"{mode_key}={data[mode_key]!r}")

    for assert_key in ("assertions", "assertion_outcomes"):
        if assert_key in data:
            a_ok, a_reasons = _assertions_all_passed(data[assert_key])
            if not a_ok:
                has_hard_fail = True
                reasons.extend(a_reasons)

    device_bind_errors = _verify_device_upstream_manifest_binding(data)
    if device_bind_errors:
        has_hard_fail = True
        reasons.extend(device_bind_errors)

    zero_count_seen = False
    measured_executed: Optional[int] = None
    measured_passed: Optional[int] = None

    for exec_key in ("executed_tests", "executed"):
        if exec_key in data:
            cv = _as_strict_int(data[exec_key])
            if cv is None or cv <= 0:
                zero_count_seen = True
                reasons.append(f"{exec_key}={data[exec_key]!r}")
            else:
                measured_executed = cv

    if "passed_tests" in data:
        pv = _as_strict_int(data["passed_tests"])
        if pv is None or pv <= 0:
            if isinstance(data["passed_tests"], bool):
                has_hard_fail = True
                reasons.append(f"boolean_passed_tests_forbidden={data['passed_tests']!r}")
            else:
                zero_count_seen = True
                reasons.append(f"passed_tests={data['passed_tests']!r}")
        else:
            measured_passed = pv
    elif "passed" in data:
        pv = _as_strict_int(data["passed"])
        if pv is None or pv <= 0:
            if isinstance(data["passed"], bool):
                has_hard_fail = True
                reasons.append(f"boolean_passed_forbidden={data['passed']!r}")
            else:
                zero_count_seen = True
                reasons.append(f"passed={data['passed']!r}")
        else:
            measured_passed = pv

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
                    bundle_sum = sum(int(bv) for bv in mc.values())
                    if measured_executed is None:
                        measured_executed = bundle_sum
                    if measured_passed is None:
                        measured_passed = bundle_sum

    if any(k in data for k in ("suite_evidence", "outcomes", "suites", "sessions")):
        ev_ok, ev_failures, _ = _evaluate_receipt_outcomes(data)
        if ev_ok:
            has_explicit_zero_fail = True
            se_map = data.get("suite_evidence")
            if isinstance(se_map, Mapping):
                se_exec = sum(_as_strict_int(v.get("executed_tests")) or 0 for v in se_map.values() if isinstance(v, Mapping))
                se_pass = sum(_as_strict_int(v.get("passed_tests")) or 0 for v in se_map.values() if isinstance(v, Mapping))
                if measured_executed is None and se_exec > 0:
                    measured_executed = se_exec
                if measured_passed is None and se_pass > 0:
                    measured_passed = se_pass
        else:
            for ef in ev_failures:
                if "skipped" in ef:
                    has_skip = True
                else:
                    has_hard_fail = True
                reasons.append(ef)

    if measured_executed is not None and measured_passed is not None and measured_passed > measured_executed:
        has_hard_fail = True
        reasons.append(f"passed_tests_exceeds_executed_tests:{measured_passed}>{measured_executed}")

    embedded_arts_raw = _extract_receipt_artifact_digests(data)
    conn_arts = data.get("connected_tested_artifacts")
    if isinstance(conn_arts, Mapping):
        for raw_ck, raw_cv in conn_arts.items():
            nck = normalize_artifact_key(str(raw_ck))
            if nck not in embedded_arts_raw:
                embedded_arts_raw[nck] = raw_cv.get("sha256") if isinstance(raw_cv, Mapping) else raw_cv
    valid_embedded_arts = {
        k: str(v).strip().lower()
        for k, v in embedded_arts_raw.items()
        if is_valid_nonzero_sha256(v)
    }

    session_metadata: Dict[str, Any] = {}
    for id_k in ("session_id", "build_id", "simulator_udid", "device_udid", "device_serial"):
        if id_k in data and data[id_k] is not None:
            if not is_valid_identity_token(data[id_k]):
                has_hard_fail = True
                reasons.append(f"invalid_{id_k}={data[id_k]!r}")
            else:
                session_metadata[id_k] = str(data[id_k]).strip()

    raw_lp = data.get("session_log_path") or data.get("log_path")
    disk_lsha: Optional[str] = None
    if isinstance(raw_lp, str) and raw_lp.strip():
        lp_obj = pathlib.Path(raw_lp.strip())
        if lp_obj.exists() or lp_obj.is_symlink():
            try:
                disk_lsha = measure_session_log_sha256(lp_obj)
                session_metadata["session_log_path"] = str(lp_obj)
            except ValueError as exc:
                has_hard_fail = True
                reasons.append(f"invalid_session_log_path:{exc}")

    if "session_log_sha256" in data and data["session_log_sha256"] is not None:
        raw_lsha = data["session_log_sha256"]
        if not is_valid_nonzero_sha256(raw_lsha):
            has_hard_fail = True
            reasons.append(f"invalid_session_log_sha256={raw_lsha!r}")
        else:
            clean_lsha = str(raw_lsha).strip().lower()
            if disk_lsha is not None and disk_lsha != clean_lsha:
                has_hard_fail = True
                reasons.append(f"session_log_sha256_mismatch:disk={disk_lsha},evidence={clean_lsha}")
            disk_lsha = clean_lsha
    elif "session_log" in data and data["session_log"] is not None:
        raw_slog = data["session_log"]
        if not isinstance(raw_slog, str) or not raw_slog.strip():
            has_hard_fail = True
            reasons.append("empty_or_invalid_session_log")
        else:
            disk_lsha = hashlib.sha256(raw_slog.encode("utf-8")).hexdigest()

    if disk_lsha is not None:
        session_metadata["session_log_sha256"] = disk_lsha

    se_lookup = data.get("suite_evidence")
    if isinstance(se_lookup, Mapping):
        for id_k in ("session_id", "build_id", "simulator_udid", "device_udid", "device_serial"):
            if id_k not in session_metadata:
                for sub_ev in se_lookup.values():
                    if isinstance(sub_ev, Mapping) and is_valid_identity_token(sub_ev.get(id_k)):
                        session_metadata[id_k] = str(sub_ev[id_k]).strip()
                        break
        if "session_log_sha256" not in session_metadata:
            sub_lshas = sorted(
                {
                    str(sub_ev.get("session_log_sha256", "")).strip().lower()
                    for sub_ev in se_lookup.values()
                    if isinstance(sub_ev, Mapping) and is_valid_nonzero_sha256(sub_ev.get("session_log_sha256"))
                }
            )
            if len(sub_lshas) == 1:
                session_metadata["session_log_sha256"] = sub_lshas[0]
            elif len(sub_lshas) > 1:
                joined_sub_shas = "\n".join(sub_lshas)
                session_metadata["session_log_sha256"] = hashlib.sha256(
                    joined_sub_shas.encode("utf-8")
                ).hexdigest()

    eff_exec = measured_executed or 0
    eff_pass = measured_passed or 0

    if has_hard_fail:
        return {
            "status": "failed",
            "verified": False,
            "executed_tests": eff_exec,
            "passed_tests": eff_pass,
            "failed_tests": max(1, measured_failed),
            "error_tests": 0,
            "skipped_tests": measured_skipped,
            "evidence_source": f"json_evidence:{p}",
            "embedded_artifact_sha256s": valid_embedded_arts,
            "session_metadata": session_metadata,
            "reasons": reasons,
        }
    if has_skip:
        return {
            "status": "skipped",
            "verified": False,
            "executed_tests": eff_exec,
            "passed_tests": eff_pass,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": max(1, measured_skipped),
            "evidence_source": f"json_evidence:{p}",
            "embedded_artifact_sha256s": valid_embedded_arts,
            "session_metadata": session_metadata,
            "reasons": reasons,
        }
    if zero_count_seen:
        return {
            "status": "failed",
            "verified": False,
            "executed_tests": eff_exec,
            "passed_tests": eff_pass,
            "failed_tests": measured_failed,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"json_evidence:{p}",
            "embedded_artifact_sha256s": valid_embedded_arts,
            "session_metadata": session_metadata,
            "reasons": reasons,
        }
    if reasons:
        return {
            "status": "unverified",
            "verified": False,
            "executed_tests": eff_exec,
            "passed_tests": eff_pass,
            "failed_tests": measured_failed,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"json_evidence:{p}",
            "embedded_artifact_sha256s": valid_embedded_arts,
            "session_metadata": session_metadata,
            "reasons": reasons,
        }
    if eff_exec <= 0 or eff_pass <= 0 or not has_explicit_zero_fail:
        missing_reason = (
            "missing_positive_executed_and_passed_test_counts"
            if (eff_exec <= 0 or eff_pass <= 0)
            else "missing_explicit_zero_failure_count"
        )
        return {
            "status": "unverified",
            "verified": False,
            "executed_tests": eff_exec,
            "passed_tests": eff_pass,
            "failed_tests": measured_failed,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"json_evidence:{p}",
            "embedded_artifact_sha256s": valid_embedded_arts,
            "session_metadata": session_metadata,
            "reasons": [missing_reason],
        }
    if norm_status != "passed" and data.get("verified") is not True:
        return {
            "status": "unverified",
            "verified": False,
            "executed_tests": eff_exec,
            "passed_tests": eff_pass,
            "failed_tests": 0,
            "error_tests": 0,
            "skipped_tests": 0,
            "evidence_source": f"json_evidence:{p}",
            "embedded_artifact_sha256s": valid_embedded_arts,
            "session_metadata": session_metadata,
            "reasons": ["missing_passed_status_or_verified_true"],
        }

    device_binding_fields: Dict[str, Any] = {}
    for db_key in (
        "tested_apk_sha256",
        "tested_test_apk_sha256",
        "installed_device_apk_sha256",
        "installed_device_test_apk_sha256",
        "pre_test_installed_sha256",
        "post_test_installed_sha256",
        "pre_test_installed_test_apk_sha256",
        "post_test_installed_test_apk_sha256",
        "pre_test_device_verification",
        "post_test_device_verification",
        "upstream_manifest_artifacts",
    ):
        if db_key in data and data[db_key] is not None:
            device_binding_fields[db_key] = data[db_key]

    resolved_ev_log_sha: str = json_file_sha
    if is_valid_nonzero_sha256(session_metadata.get("session_log_sha256")):
        resolved_ev_log_sha = str(session_metadata["session_log_sha256"]).strip().lower()
    elif "log_sha256" in data and data["log_sha256"] is not None:
        if not is_valid_nonzero_sha256(data["log_sha256"]):
            return {
                "status": "failed",
                "verified": False,
                "executed_tests": eff_exec,
                "passed_tests": eff_pass,
                "failed_tests": 1,
                "error_tests": 0,
                "skipped_tests": 0,
                "evidence_source": f"json_evidence:{p}",
                "embedded_artifact_sha256s": valid_embedded_arts,
                "session_metadata": session_metadata,
                "reasons": [f"invalid_log_sha256={data['log_sha256']!r}"],
            }
        resolved_ev_log_sha = str(data["log_sha256"]).strip().lower()

    return {
        "status": "passed",
        "verified": True,
        "executed_tests": eff_exec,
        "passed_tests": eff_pass,
        "failed_tests": 0,
        "error_tests": 0,
        "skipped_tests": 0,
        "evidence_source": f"json_evidence:{p}",
        "evidence_log_sha256": resolved_ev_log_sha,
        "embedded_artifact_sha256s": valid_embedded_arts,
        "device_binding_fields": device_binding_fields,
        "session_metadata": session_metadata,
        "reasons": [],
    }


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
    *,
    suite_evidence: Optional[Mapping[str, Mapping[str, Any]]] = None,
    expected_artifact_sha256s: Optional[Mapping[str, str]] = None,
    upstream_manifest_artifacts: Optional[Mapping[str, Any]] = None,
    device_binding_fields: Optional[Mapping[str, Any]] = None,
    session_id: Optional[str] = None,
    build_id: Optional[str] = None,
    simulator_udid: Optional[str] = None,
    device_udid: Optional[str] = None,
    device_serial: Optional[str] = None,
    session_logs: Optional[Mapping[str, Union[str, os.PathLike[str]]]] = None,
    git_commit_sha: Optional[str] = None,
    expected_commit_sha: Optional[str] = None,
    strict_provenance: bool = False,
    repo_root: pathlib.Path = DEFAULT_REPO_ROOT,
    hmac_key: Optional[Union[str, bytes]] = None,
    tested_apk_sha256: Optional[str] = None,
    tested_test_apk_sha256: Optional[str] = None,
    require_release_signing: Optional[bool] = None,
) -> Dict[str, Any]:
    """Compute live on-disk SHA-256 digests, validate expected digests & measured suite evidence, and emit an honest sealed artifact-bound receipt JSON (`Concurrent #8`, `MC-1`)."""
    if not artifact_paths:
        raise ValueError("cannot_emit_receipt_without_artifacts")
    if not outcomes:
        raise ValueError("cannot_emit_receipt_without_outcomes")
    if not isinstance(suite_evidence, Mapping) or len(suite_evidence) == 0:
        raise ValueError("cannot_emit_receipt_without_measured_suite_evidence")

    resolved_commit_sha = resolve_git_commit_sha(
        repo_root,
        explicit_sha=git_commit_sha,
        strict_provenance=strict_provenance,
    )
    if expected_commit_sha is not None and str(expected_commit_sha).strip():
        clean_exp_commit = str(expected_commit_sha).strip().lower()
        if not is_valid_git_commit_sha(clean_exp_commit):
            raise ValueError(f"invalid_expected_commit_sha:{expected_commit_sha!r}")
        if resolved_commit_sha != clean_exp_commit:
            raise ValueError(
                f"git_commit_sha_mismatch:resolved={resolved_commit_sha},expected={clean_exp_commit}"
            )
    elif strict_provenance:
        strict_exp_commit = resolve_git_commit_sha(repo_root, strict_provenance=True)
        if resolved_commit_sha != strict_exp_commit:
            raise ValueError(
                f"strict_provenance_git_commit_sha_mismatch:resolved={resolved_commit_sha},expected={strict_exp_commit}"
            )

    explicit_identity_overrides: Dict[str, str] = {}
    for id_name, id_val in (
        ("session_id", session_id),
        ("build_id", build_id),
        ("simulator_udid", simulator_udid),
        ("device_udid", device_udid),
        ("device_serial", device_serial),
    ):
        if id_val is not None:
            if not is_valid_identity_token(id_val):
                raise ValueError(f"invalid_receipt_{id_name}:{id_val!r}")
            explicit_identity_overrides[id_name] = str(id_val).strip()

    measured_log_shas: Dict[str, str] = {}
    measured_log_paths: Dict[str, str] = {}
    if session_logs:
        outcome_keys_set = {str(k) for k in outcomes}
        for raw_lbl, raw_lp in session_logs.items():
            lbl = str(raw_lbl).strip() or "__top__"
            if lbl != "__top__" and lbl not in outcome_keys_set:
                raise ValueError(f"session_log_suite_label_not_in_outcomes:{lbl}")
            lsha = measure_session_log_sha256(raw_lp)
            measured_log_shas[lbl] = lsha
            measured_log_paths[lbl] = str(pathlib.Path(raw_lp))

    missing_suite_ev = [str(k) for k in outcomes if str(k) not in suite_evidence]
    if missing_suite_ev:
        raise ValueError(
            f"cannot_emit_receipt_with_unmeasured_outcomes:{','.join(sorted(missing_suite_ev))}"
        )

    artifacts_payload: Dict[str, Dict[str, str]] = {}
    measured_sha_map: Dict[str, str] = {}
    enforce_rel_signing = _is_release_signing_required(require_release_signing)
    for raw_k, raw_p in artifact_paths.items():
        norm_k = normalize_artifact_key(raw_k)
        p = pathlib.Path(raw_p)
        sha = compute_artifact_sha256(p)
        entry_payload: Dict[str, str] = {
            "path": str(p),
            "sha256": sha,
        }
        if norm_k in ("apk", "android_test_apk"):
            detected_cert = extract_apk_signing_cert_sha256(p)
            if enforce_rel_signing and detected_cert is None:
                raise ValueError(f"missing_release_apk_signing_certificate:{norm_k}")
            if detected_cert is not None:
                entry_payload["signing_cert_sha256"] = detected_cert
        artifacts_payload[norm_k] = entry_payload
        measured_sha_map[norm_k] = sha

    if expected_artifact_sha256s:
        for raw_ek, raw_esha in expected_artifact_sha256s.items():
            nek = normalize_artifact_key(str(raw_ek))
            if not is_valid_nonzero_sha256(raw_esha):
                raise ValueError(f"invalid_expected_artifact_sha256_for_{nek}:{raw_esha!r}")
            exp_clean = str(raw_esha).strip().lower()
            if nek not in measured_sha_map:
                raise ValueError(f"missing_on_disk_artifact_for_expected_sha256:{nek}")
            if measured_sha_map[nek] != exp_clean:
                raise ValueError(
                    f"expected_artifact_sha256_mismatch_{nek}:disk={measured_sha_map[nek]},expected={exp_clean}"
                )

    if upstream_manifest_artifacts:
        for raw_uk, raw_uv in upstream_manifest_artifacts.items():
            nuk = normalize_artifact_key(str(raw_uk))
            usha = raw_uv.get("sha256") if isinstance(raw_uv, Mapping) else raw_uv
            if not is_valid_nonzero_sha256(usha):
                raise ValueError(f"invalid_upstream_manifest_sha256_for_{nuk}:{usha!r}")
            up_clean = str(usha).strip().lower()
            if nuk in measured_sha_map and measured_sha_map[nuk] != up_clean:
                raise ValueError(
                    f"upstream_manifest_artifact_sha256_mismatch_{nuk}:disk={measured_sha_map[nuk]},upstream={up_clean}"
                )

    normalized_outcomes: Dict[str, str] = {}
    formatted_suite_evidence: Dict[str, Dict[str, Any]] = {}
    total_executed = 0
    total_passed = 0
    total_failed = 0
    total_errors = 0
    total_skipped = 0

    for k, v in outcomes.items():
        s_key = str(k)
        clean_v = str(v).strip().lower()
        clean_v = "dry_run" if clean_v == "dry-run" else clean_v
        raw_ev = suite_evidence[s_key]
        if not isinstance(raw_ev, Mapping):
            raise ValueError(f"suite_evidence_not_a_mapping:{s_key}")

        ev_src = str(raw_ev.get("evidence_source", "")).strip()
        if not ev_src or ev_src.lower().startswith(("manual", "fabricated")):
            raise ValueError(f"missing_or_fabricated_evidence_source_for_{s_key}:{ev_src!r}")

        emb_arts = raw_ev.get("embedded_artifact_sha256s")
        if isinstance(emb_arts, Mapping):
            for emb_k, emb_sha in emb_arts.items():
                n_emb_k = normalize_artifact_key(str(emb_k))
                if n_emb_k in measured_sha_map and is_valid_nonzero_sha256(emb_sha):
                    clean_emb = str(emb_sha).strip().lower()
                    if measured_sha_map[n_emb_k] != clean_emb:
                        raise ValueError(
                            f"embedded_suite_artifact_sha256_mismatch_{s_key}_{n_emb_k}:disk={measured_sha_map[n_emb_k]},evidence={clean_emb}"
                        )

        s_exec = _as_strict_int(raw_ev.get("executed_tests", 0)) or 0
        s_pass = _as_strict_int(raw_ev.get("passed_tests", 0)) or 0
        s_fail = _as_strict_int(raw_ev.get("failed_tests", 0)) or 0
        s_err = _as_strict_int(raw_ev.get("error_tests", 0)) or 0
        s_skip = _as_strict_int(raw_ev.get("skipped_tests", 0)) or 0

        if clean_v == "passed":
            if s_exec <= 0 or s_pass <= 0 or s_pass > s_exec or s_fail != 0 or s_err != 0 or s_skip != 0:
                clean_v = "failed" if (s_fail > 0 or s_err > 0) else ("skipped" if s_skip > 0 else "unverified")

        normalized_outcomes[s_key] = clean_v
        total_executed += max(0, s_exec)
        total_passed += max(0, s_pass)
        total_failed += max(0, s_fail)
        total_errors += max(0, s_err)
        total_skipped += max(0, s_skip)

        formatted_entry: Dict[str, Any] = {
            "status": clean_v,
            "verified": clean_v == "passed",
            "executed_tests": max(0, s_exec),
            "passed_tests": max(0, s_pass),
            "failed_tests": max(0, s_fail),
            "error_tests": max(0, s_err),
            "skipped_tests": max(0, s_skip),
            "artifact_sha256s": dict(measured_sha_map),
            "evidence_source": ev_src,
        }

        raw_meta = (
            raw_ev.get("session_metadata")
            if isinstance(raw_ev.get("session_metadata"), Mapping)
            else {}
        )
        for id_k in ("session_id", "build_id", "simulator_udid", "device_udid", "device_serial"):
            cand_id = explicit_identity_overrides.get(id_k)
            if cand_id is None:
                raw_cand = raw_meta.get(id_k) if raw_meta.get(id_k) is not None else raw_ev.get(id_k)
                if raw_cand is not None:
                    if not is_valid_identity_token(raw_cand):
                        raise ValueError(f"invalid_suite_evidence_{id_k}_for_{s_key}:{raw_cand!r}")
                    cand_id = str(raw_cand).strip()
            if cand_id is not None and not ev_src.startswith("repo_contracts_json:"):
                formatted_entry[id_k] = cand_id

        raw_ev_lsha = raw_meta.get("session_log_sha256") or raw_ev.get("session_log_sha256")
        if raw_ev_lsha is not None and not is_valid_nonzero_sha256(raw_ev_lsha):
            raise ValueError(f"invalid_suite_evidence_session_log_sha256_for_{s_key}:{raw_ev_lsha!r}")
        clean_ev_lsha = str(raw_ev_lsha).strip().lower() if raw_ev_lsha is not None else None

        if s_key in measured_log_shas:
            if clean_ev_lsha is not None and clean_ev_lsha != measured_log_shas[s_key]:
                raise ValueError(
                    f"suite_session_log_sha256_mismatch_{s_key}:disk={measured_log_shas[s_key]},evidence={clean_ev_lsha}"
                )
            formatted_entry["session_log_sha256"] = measured_log_shas[s_key]
            formatted_entry["session_log_path"] = measured_log_paths[s_key]
            formatted_entry["log_sha256"] = measured_log_shas[s_key]
        elif clean_ev_lsha is not None:
            formatted_entry["session_log_sha256"] = clean_ev_lsha
            formatted_entry["log_sha256"] = clean_ev_lsha
            raw_ev_lp = raw_meta.get("session_log_path") or raw_ev.get("session_log_path")
            if isinstance(raw_ev_lp, str) and raw_ev_lp.strip():
                formatted_entry["session_log_path"] = raw_ev_lp.strip()
        elif "__top__" in measured_log_shas and not ev_src.startswith("repo_contracts_json:"):
            formatted_entry["session_log_sha256"] = measured_log_shas["__top__"]
            formatted_entry["session_log_path"] = measured_log_paths["__top__"]
            formatted_entry["log_sha256"] = measured_log_shas["__top__"]

        if "log_sha256" not in formatted_entry:
            for cand_lk in ("log_sha256", "evidence_log_sha256"):
                cand_lv = raw_ev.get(cand_lk)
                if cand_lv is not None:
                    if not is_valid_nonzero_sha256(cand_lv):
                        raise ValueError(f"invalid_suite_evidence_{cand_lk}_for_{s_key}:{cand_lv!r}")
                    formatted_entry["log_sha256"] = str(cand_lv).strip().lower()
                    break

        if clean_v == "passed" and not is_valid_nonzero_sha256(formatted_entry.get("log_sha256")):
            clean_v = "unverified"
            normalized_outcomes[s_key] = "unverified"
            formatted_entry["status"] = "unverified"
            formatted_entry["verified"] = False

        formatted_suite_evidence[s_key] = formatted_entry

    derived_status = _derive_overall_status_from_outcomes(normalized_outcomes)
    if derived_status == "passed" and (
        total_executed <= 0
        or total_passed <= 0
        or total_failed > 0
        or total_errors > 0
        or total_skipped > 0
    ):
        derived_status = "unverified"

    valid_passing_for_emit: Set[str] = {
        s_k
        for s_k, f_ev in formatted_suite_evidence.items()
        if f_ev.get("status") == "passed"
        and f_ev.get("verified") is True
        and is_valid_nonzero_sha256(f_ev.get("log_sha256"))
        and s_k in CANONICAL_ALL_SUITES
    }
    canonical_cov_errors = evaluate_canonical_suite_coverage(
        {"outcomes": normalized_outcomes, "suite_evidence": formatted_suite_evidence},
        valid_passing_for_emit,
        tuple(measured_sha_map.keys()),
    )
    if canonical_cov_errors and derived_status == "passed":
        derived_status = "failed"

    merged_device_bindings: Dict[str, Any] = {}
    for raw_ev in suite_evidence.values():
        if isinstance(raw_ev, Mapping) and isinstance(raw_ev.get("device_binding_fields"), Mapping):
            for db_k, db_v in raw_ev["device_binding_fields"].items():
                if db_v is not None and db_k not in merged_device_bindings:
                    merged_device_bindings[str(db_k)] = db_v
    if isinstance(device_binding_fields, Mapping):
        for db_k, db_v in device_binding_fields.items():
            if db_v is not None:
                merged_device_bindings[str(db_k)] = db_v

    receipt: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "generated_utc": utc_now_iso(),
        "git_commit_sha": resolved_commit_sha,
        "status": derived_status,
        "verified": derived_status == "passed",
        "executed_tests": total_executed,
        "passed_tests": total_passed,
        "failed_tests": total_failed,
        "error_tests": total_errors,
        "skipped_tests": total_skipped,
        "artifacts": artifacts_payload,
        "expected_artifact_sha256s": dict(measured_sha_map),
        "outcomes": normalized_outcomes,
        "suite_evidence": formatted_suite_evidence,
    }
    if canonical_cov_errors:
        receipt["canonical_suite_errors"] = canonical_cov_errors
    for id_k in ("session_id", "build_id", "simulator_udid", "device_udid", "device_serial"):
        if id_k in explicit_identity_overrides:
            receipt[id_k] = explicit_identity_overrides[id_k]
        else:
            suite_ids = [
                str(f_ev[id_k])
                for f_ev in formatted_suite_evidence.values()
                if id_k in f_ev and is_valid_identity_token(f_ev[id_k])
            ]
            if suite_ids:
                receipt[id_k] = suite_ids[0]

    if "__top__" in measured_log_shas:
        receipt["session_log_sha256"] = measured_log_shas["__top__"]
        receipt["session_log_path"] = measured_log_paths["__top__"]
        receipt["log_sha256"] = measured_log_shas["__top__"]
    else:
        suite_sess_log_pairs = sorted(
            (s_k, str(f_ev["session_log_sha256"]))
            for s_k, f_ev in formatted_suite_evidence.items()
            if is_valid_nonzero_sha256(f_ev.get("session_log_sha256"))
        )
        unique_suite_sess_shas = sorted({lsha for _, lsha in suite_sess_log_pairs})
        if len(unique_suite_sess_shas) == 1:
            receipt["session_log_sha256"] = unique_suite_sess_shas[0]
        elif len(unique_suite_sess_shas) > 1:
            combined_lines = "\n".join(f"{s_k}:{lsha}" for s_k, lsha in suite_sess_log_pairs)
            receipt["session_log_sha256"] = hashlib.sha256(
                combined_lines.encode("utf-8")
            ).hexdigest()

        if is_valid_nonzero_sha256(receipt.get("session_log_sha256")):
            receipt["log_sha256"] = receipt["session_log_sha256"]
        else:
            suite_ev_log_pairs = sorted(
                (s_k, str(f_ev["log_sha256"]))
                for s_k, f_ev in formatted_suite_evidence.items()
                if is_valid_nonzero_sha256(f_ev.get("log_sha256"))
            )
            unique_ev_log_shas = sorted({lsha for _, lsha in suite_ev_log_pairs})
            if len(unique_ev_log_shas) == 1:
                receipt["log_sha256"] = unique_ev_log_shas[0]
            elif len(unique_ev_log_shas) > 1:
                combined_ev_lines = "\n".join(f"{s_k}:{lsha}" for s_k, lsha in suite_ev_log_pairs)
                receipt["log_sha256"] = hashlib.sha256(
                    combined_ev_lines.encode("utf-8")
                ).hexdigest()

    if receipt.get("status") == "passed" and not is_valid_nonzero_sha256(receipt.get("log_sha256")):
        receipt["status"] = "unverified"
        receipt["verified"] = False

    for db_k in (
        "tested_apk_sha256",
        "tested_test_apk_sha256",
        "installed_device_apk_sha256",
        "installed_device_test_apk_sha256",
        "pre_test_installed_sha256",
        "post_test_installed_sha256",
        "pre_test_installed_test_apk_sha256",
        "post_test_installed_test_apk_sha256",
        "pre_test_device_verification",
        "post_test_device_verification",
    ):
        if db_k in merged_device_bindings:
            receipt[db_k] = merged_device_bindings[db_k]

    # Non-tautological on-device tested APK SHA-256 binding (`MC-2` / `B-P2-21`):
    # NEVER default `tested_apk_sha256` to host `measured_sha_map["apk"]`.
    resolved_tested_apk_sha: Optional[str] = None
    if tested_apk_sha256 is not None and str(tested_apk_sha256).strip():
        cand_t_apk = str(tested_apk_sha256).strip().lower()
        if not is_valid_nonzero_sha256(cand_t_apk):
            raise ValueError(f"invalid_tested_apk_sha256:{tested_apk_sha256!r}")
        for existing_apk_k in ("tested_apk_sha256", "installed_device_apk_sha256"):
            if existing_apk_k in merged_device_bindings and merged_device_bindings[existing_apk_k] is not None:
                existing_val = str(merged_device_bindings[existing_apk_k]).strip().lower()
                if is_valid_nonzero_sha256(existing_val) and existing_val != cand_t_apk:
                    raise ValueError(
                        f"tested_apk_sha256_device_evidence_mismatch:cli={cand_t_apk},evidence={existing_val}"
                    )
        resolved_tested_apk_sha = cand_t_apk
    else:
        for existing_apk_k in ("tested_apk_sha256", "installed_device_apk_sha256"):
            if existing_apk_k in merged_device_bindings and merged_device_bindings[existing_apk_k] is not None:
                cand_ev_apk = str(merged_device_bindings[existing_apk_k]).strip().lower()
                if not is_valid_nonzero_sha256(cand_ev_apk):
                    raise ValueError(f"invalid_device_evidence_{existing_apk_k}:{cand_ev_apk!r}")
                resolved_tested_apk_sha = cand_ev_apk
                break

    resolved_tested_test_apk_sha: Optional[str] = None
    if tested_test_apk_sha256 is not None and str(tested_test_apk_sha256).strip():
        cand_t_tapk = str(tested_test_apk_sha256).strip().lower()
        if not is_valid_nonzero_sha256(cand_t_tapk):
            raise ValueError(f"invalid_tested_test_apk_sha256:{tested_test_apk_sha256!r}")
        for existing_tapk_k in ("tested_test_apk_sha256", "installed_device_test_apk_sha256"):
            if existing_tapk_k in merged_device_bindings and merged_device_bindings[existing_tapk_k] is not None:
                existing_tval = str(merged_device_bindings[existing_tapk_k]).strip().lower()
                if is_valid_nonzero_sha256(existing_tval) and existing_tval != cand_t_tapk:
                    raise ValueError(
                        f"tested_test_apk_sha256_device_evidence_mismatch:cli={cand_t_tapk},evidence={existing_tval}"
                    )
        resolved_tested_test_apk_sha = cand_t_tapk
    else:
        for existing_tapk_k in ("tested_test_apk_sha256", "installed_device_test_apk_sha256"):
            if existing_tapk_k in merged_device_bindings and merged_device_bindings[existing_tapk_k] is not None:
                cand_ev_tapk = str(merged_device_bindings[existing_tapk_k]).strip().lower()
                if not is_valid_nonzero_sha256(cand_ev_tapk):
                    raise ValueError(f"invalid_device_evidence_{existing_tapk_k}:{cand_ev_tapk!r}")
                resolved_tested_test_apk_sha = cand_ev_tapk
                break

    connected_suite_names_emit = set(CANONICAL_ANDROID_CONNECTED_SUITES) | {"android_instrumentation"}
    has_connected_suite_emit = bool(upstream_manifest_artifacts is not None) or any(
        s_name in connected_suite_names_emit for s_name in normalized_outcomes
    )
    if strict_provenance and "apk" in measured_sha_map and has_connected_suite_emit:
        if resolved_tested_apk_sha is None:
            raise ValueError("strict_provenance_missing_tested_apk_sha256")
        if (
            upstream_manifest_artifacts is not None
            and "android_test_apk" in measured_sha_map
            and resolved_tested_test_apk_sha is None
        ):
            raise ValueError("strict_provenance_missing_tested_test_apk_sha256")

    if resolved_tested_apk_sha is not None:
        if "apk" in measured_sha_map and resolved_tested_apk_sha != measured_sha_map["apk"]:
            raise ValueError(
                f"tested_apk_sha256_mismatch:staged={measured_sha_map['apk']},tested={resolved_tested_apk_sha}"
            )
        receipt["tested_apk_sha256"] = resolved_tested_apk_sha
        for s_k, f_ev in formatted_suite_evidence.items():
            if s_k in connected_suite_names_emit:
                f_ev["tested_apk_sha256"] = resolved_tested_apk_sha

    if resolved_tested_test_apk_sha is not None:
        if (
            "android_test_apk" in measured_sha_map
            and resolved_tested_test_apk_sha != measured_sha_map["android_test_apk"]
        ):
            raise ValueError(
                f"tested_test_apk_sha256_mismatch:staged={measured_sha_map['android_test_apk']},tested={resolved_tested_test_apk_sha}"
            )
        receipt["tested_test_apk_sha256"] = resolved_tested_test_apk_sha
        for s_k, f_ev in formatted_suite_evidence.items():
            if s_k in connected_suite_names_emit:
                f_ev["tested_test_apk_sha256"] = resolved_tested_test_apk_sha

    if upstream_manifest_artifacts is not None:
        receipt["upstream_manifest_artifacts"] = dict(upstream_manifest_artifacts)
        dev_bind_errs = _verify_device_upstream_manifest_binding(receipt)
        if dev_bind_errs:
            raise ValueError(
                f"upstream_manifest_device_binding_failed:{','.join(dev_bind_errs)}"
            )
    seal_receipt_dict(receipt, hmac_key=hmac_key)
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
        help="Verify C99/Rust/JNI/README export parity, iOS 17.0+ targets, v0.9.22 version alignment, and .xcodeproj hygiene.",
    )
    ap.add_argument(
        "--require-package-swift-ios17",
        action="store_true",
        default=True,
        help="Fail closed if mobile/ios/SelfwareSubstrate/Package.swift is not .iOS(.v17) (enabled by default).",
    )
    ap.add_argument(
        "--allow-legacy-package-swift-ios16",
        dest="require_package_swift_ios17",
        action="store_false",
        help="Explicitly allow legacy .iOS(.v16) in Package.swift during synthetic tests.",
    )
    ap.add_argument(
        "--require-release-grade-evidence",
        action="store_true",
        help="Require non-empty session_id, target/build identity (build_id/UDID/serial), and verified 64-hex session_log_sha256.",
    )
    ap.add_argument(
        "--session-id",
        default=None,
        help="Execution session identifier bound to emitted receipt / am instrument evidence.",
    )
    ap.add_argument(
        "--build-id",
        default=None,
        help="CI or BrowserStack build identifier bound to emitted receipt.",
    )
    ap.add_argument(
        "--simulator-udid",
        default=None,
        help="iOS Simulator UDID bound to emitted receipt.",
    )
    ap.add_argument(
        "--device-udid",
        default=None,
        help="Physical iOS device UDID bound to emitted receipt.",
    )
    ap.add_argument(
        "--device-serial",
        default=None,
        help="Android emulator or USB device serial bound to emitted receipt.",
    )
    ap.add_argument(
        "--session-log",
        action="append",
        default=[],
        help="Execution log file PATH or SUITE_LABEL=PATH whose non-empty 64-hex SHA-256 is recorded/verified (repeatable).",
    )
    ap.add_argument(
        "--git-commit-sha",
        default=None,
        help="Explicit 40-hex Git commit SHA to record in emitted receipts (defaults to GITHUB_SHA or `git rev-parse HEAD`).",
    )
    ap.add_argument(
        "--expected-commit-sha",
        default=None,
        help="Expected 40-hex Git commit SHA that emitted/verified receipt `git_commit_sha` MUST equal fail-closed.",
    )
    ap.add_argument(
        "--strict-provenance",
        action="store_true",
        help="Enforce strict CI/release provenance: 40-hex commit match against --expected-commit-sha / GITHUB_SHA / HEAD and verified live on-disk execution logs.",
    )
    ap.add_argument(
        "--allow-generated-xcodeproj",
        action="store_true",
        help="Allow temporary on-disk SelfwareSubstrate.xcodeproj while XcodeGen is actively running (still forbids git-tracked .xcodeproj).",
    )
    ap.add_argument(
        "--emit-receipt",
        default="",
        help="Write an artifact-bound JSON receipt hashing all --artifact KEY=PATH inputs from measured test evidence.",
    )
    ap.add_argument(
        "--verify-receipt",
        default="",
        help="Verify an existing JSON receipt fail-closed against live --artifact KEY=PATH and --expected-artifact-sha256 inputs.",
    )
    ap.add_argument(
        "--artifact",
        action="append",
        default=[],
        help=(
            "Artifact binding KEY=PATH (repeatable; keys: apk, android_test_apk, ipa, xcframework; "
            "when using dedicated --apk / --test-apk flags, --apk requires --test-apk fail-closed)."
        ),
    )
    ap.add_argument(
        "--apk",
        default="",
        help=(
            "Staged Android application APK path (requires --test-apk: fail-closed --apk + --test-apk "
            "artifact-pair contract; never accepted without --test-apk)."
        ),
    )
    ap.add_argument(
        "--test-apk",
        default="",
        help=(
            "Staged Android instrumentation androidTest APK path (required whenever --apk is passed: "
            "fail-closed --apk + --test-apk artifact-pair contract)."
        ),
    )
    ap.add_argument(
        "--tested-apk-sha256",
        default="",
        help=(
            "Independently measured on-device 64-hex SHA-256 of the installed APK actually tested "
            "(required in --strict-provenance mode for connected Android receipts; never defaulted to staged APK SHA-256)."
        ),
    )
    ap.add_argument(
        "--tested-test-apk-sha256",
        default="",
        help=(
            "Independently measured on-device 64-hex SHA-256 of the installed androidTest APK actually executed "
            "(never defaulted to staged androidTest APK SHA-256)."
        ),
    )
    ap.add_argument(
        "--require-release-signing",
        action="store_true",
        default=None,
        help=(
            "Require a non-empty APK v2/v3 or META-INF signing certificate on apk and android_test_apk "
            "(also enabled when SELFWARE_REQUIRE_RELEASE_SIGNING=1 on tag/release workflows)."
        ),
    )
    ap.add_argument(
        "--expected-artifact-sha256",
        "--artifact-sha256",
        dest="expected_artifact_sha256",
        action="append",
        default=[],
        help="Expected 64-hex SHA-256 digest KEY=SHA256 verified against built artifact on disk and receipt (repeatable).",
    )
    ap.add_argument(
        "--outcome",
        action="append",
        default=[],
        help="REMOVED (P2 #10d): manual outcome fabrication is forbidden and always fails closed.",
    )
    ap.add_argument(
        "--derive-outcomes-from-json",
        "--suite-evidence",
        dest="derive_outcomes_from_json",
        action="append",
        default=[],
        help="Derive suite outcome LABEL=JSON_PATH from measured JSON evidence (repeatable; fails closed on 0 tests/skip/fail).",
    )
    ap.add_argument(
        "--derive-outcomes-from-junit",
        "--junit-xml",
        dest="derive_outcomes_from_junit",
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


def _parse_session_log_specs(specs: Sequence[str]) -> Dict[str, str]:
    parsed: Dict[str, str] = {}
    for raw_item in specs:
        item = str(raw_item).strip()
        if not item:
            raise ValueError("--session-log expects PATH or SUITE_LABEL=PATH, got empty string")
        if "=" in item:
            lbl_raw, lp_raw = item.split("=", 1)
            lbl = lbl_raw.strip()
            lp = lp_raw.strip()
            if not lbl or not lp:
                raise ValueError(f"--session-log contains empty label or path in {raw_item!r}")
            parsed[lbl] = lp
        else:
            if "__top__" in parsed:
                raise ValueError(
                    "duplicate unlabeled --session-log; pass SUITE_LABEL=PATH when attaching multiple logs"
                )
            parsed["__top__"] = item
    return parsed


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = build_arg_parser().parse_args(argv)
    if args.outcome:
        print(
            json.dumps(
                {
                    "ok": False,
                    "error": "manual_outcome_fabrication_forbidden:--outcome_removed_use_measured_junit_or_suite_evidence",
                },
                indent=2,
            )
        )
        return 1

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
            allow_generated_xcodeproj=bool(args.allow_generated_xcodeproj),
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
        if bool(str(args.apk).strip()) != bool(str(args.test_apk).strip()):
            raise ValueError(
                "apk_and_test_apk_must_be_supplied_as_a_pair:--apk_requires_--test-apk"
            )
        artifact_map = _parse_kv_pairs(args.artifact, "--artifact") if args.artifact else {}
        if str(args.apk).strip() and str(args.test_apk).strip():
            artifact_map["apk"] = str(args.apk).strip()
            artifact_map["android_test_apk"] = str(args.test_apk).strip()
        expected_sha_map = (
            _parse_kv_pairs(args.expected_artifact_sha256, "--expected-artifact-sha256")
            if args.expected_artifact_sha256
            else {}
        )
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
        session_log_map = (
            _parse_session_log_specs(args.session_log)
            if args.session_log
            else {}
        )
    except ValueError as exc:
        print(json.dumps({"ok": False, "error": str(exc)}, indent=2))
        return 1

    upstream_manifest_arts_cli: Optional[Dict[str, Any]] = None
    if args.upstream_apk_manifest:
        mp_cli = pathlib.Path(args.upstream_apk_manifest)
        if mp_cli.is_symlink() or not mp_cli.is_file():
            output["upstream_manifest_error"] = f"missing_or_symlink_upstream_manifest:{mp_cli}"
            overall_ok = False
        else:
            try:
                mobj_cli = json.loads(mp_cli.read_text(encoding="utf-8"))
                if isinstance(mobj_cli, Mapping) and isinstance(mobj_cli.get("artifacts"), Mapping) and mobj_cli["artifacts"]:
                    upstream_manifest_arts_cli = dict(mobj_cli["artifacts"])
                else:
                    output["upstream_manifest_error"] = f"invalid_upstream_manifest_artifacts:{mp_cli}"
                    overall_ok = False
            except Exception as exc:
                output["upstream_manifest_error"] = f"invalid_upstream_manifest_json:{mp_cli}:{exc}"
                overall_ok = False

    if expected_sha_map and not (args.emit_receipt or args.verify_receipt):
        for raw_ek, raw_esha in expected_sha_map.items():
            nek = normalize_artifact_key(raw_ek)
            if not is_valid_nonzero_sha256(raw_esha):
                output["expected_sha256_error"] = f"invalid_expected_artifact_sha256:{nek}"
                overall_ok = False
            elif nek in {normalize_artifact_key(k) for k in artifact_map}:
                for ak, ap_str in artifact_map.items():
                    if normalize_artifact_key(ak) == nek:
                        try:
                            d_sha = compute_artifact_sha256(ap_str)
                            if d_sha != raw_esha.strip().lower():
                                output["expected_sha256_error"] = f"expected_sha256_mismatch_{nek}:{d_sha}!={raw_esha.strip().lower()}"
                                overall_ok = False
                        except ValueError as exc:
                            output["expected_sha256_error"] = f"invalid_artifact_{nek}:{exc}"
                            overall_ok = False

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
            inst_log_sha: Optional[str] = None
            try:
                inst_log_sha = measure_session_log_sha256(inst_path)
            except ValueError as exc:
                binding_errors.append(f"invalid_am_instrument_session_log:{exc}")

            inst_session_id: Optional[str] = None
            if args.session_id is not None:
                if not is_valid_identity_token(args.session_id):
                    binding_errors.append(f"invalid_cli_session_id:{args.session_id!r}")
                else:
                    inst_session_id = str(args.session_id).strip()
            else:
                gha_run_env = os.environ.get("GITHUB_RUN_ID", "").strip()
                if is_valid_identity_token(gha_run_env):
                    inst_session_id = f"gha-{gha_run_env}-am-instrument"
                elif inst_log_sha:
                    inst_session_id = f"am-instrument-{inst_log_sha[:16]}"

            inst_build_id: Optional[str] = None
            if args.build_id is not None:
                if not is_valid_identity_token(args.build_id):
                    binding_errors.append(f"invalid_cli_build_id:{args.build_id!r}")
                else:
                    inst_build_id = str(args.build_id).strip()
            else:
                gha_run_env = os.environ.get("GITHUB_RUN_ID", "").strip()
                if is_valid_identity_token(gha_run_env):
                    inst_build_id = gha_run_env

            upstream_manifest_arts: Dict[str, Any] = dict(upstream_manifest_arts_cli or {})
            if args.upstream_apk_manifest and not upstream_manifest_arts:
                binding_errors.append(f"invalid_or_missing_upstream_manifest:{args.upstream_apk_manifest}")
            pre_dev: Dict[str, Any] = {}
            post_dev: Dict[str, Any] = {}

            if args.upstream_apk_manifest:
                if not args.pre_test_device_sha256:
                    binding_errors.append("missing_pre_test_device_sha256_for_upstream_manifest")
                if not args.post_test_device_sha256:
                    binding_errors.append("missing_post_test_device_sha256_for_upstream_manifest")

            if args.pre_test_device_sha256:
                prep = pathlib.Path(args.pre_test_device_sha256)
                if prep.is_symlink() or not prep.is_file():
                    binding_errors.append(f"missing_or_symlink_pre_test_device_sha256:{prep}")
                else:
                    loaded_pre = json.loads(prep.read_text(encoding="utf-8"))
                    if isinstance(loaded_pre, Mapping):
                        pre_dev = dict(loaded_pre)
                    else:
                        binding_errors.append(f"invalid_pre_test_device_sha256_json:{prep}")

            if args.post_test_device_sha256:
                postp = pathlib.Path(args.post_test_device_sha256)
                if postp.is_symlink() or not postp.is_file():
                    binding_errors.append(f"missing_or_symlink_post_test_device_sha256:{postp}")
                else:
                    loaded_post = json.loads(postp.read_text(encoding="utf-8"))
                    if isinstance(loaded_post, Mapping):
                        post_dev = dict(loaded_post)
                    else:
                        binding_errors.append(f"invalid_post_test_device_sha256_json:{postp}")

            pre_apk_sha = str(pre_dev.get("installed_device_apk_sha256") or "").strip().lower()
            post_apk_sha = str(post_dev.get("installed_device_apk_sha256") or "").strip().lower()
            pre_test_apk_sha = str(pre_dev.get("installed_device_test_apk_sha256") or "").strip().lower()
            post_test_apk_sha = str(post_dev.get("installed_device_test_apk_sha256") or "").strip().lower()

            installed_apk_sha = post_apk_sha or pre_apk_sha
            installed_test_sha = post_test_apk_sha or pre_test_apk_sha

            tested_apk_sha_inst: Optional[str] = None
            if str(args.tested_apk_sha256).strip():
                cand_cli_t_apk = str(args.tested_apk_sha256).strip().lower()
                if not is_valid_nonzero_sha256(cand_cli_t_apk):
                    binding_errors.append(f"invalid_cli_tested_apk_sha256:{args.tested_apk_sha256!r}")
                else:
                    tested_apk_sha_inst = cand_cli_t_apk
                    if installed_apk_sha and cand_cli_t_apk != installed_apk_sha:
                        binding_errors.append(
                            f"tested_apk_sha256_post_device_mismatch:{cand_cli_t_apk}!={installed_apk_sha}"
                        )
            elif installed_apk_sha:
                tested_apk_sha_inst = installed_apk_sha

            tested_test_apk_sha_inst: Optional[str] = None
            if str(args.tested_test_apk_sha256).strip():
                cand_cli_t_tapk = str(args.tested_test_apk_sha256).strip().lower()
                if not is_valid_nonzero_sha256(cand_cli_t_tapk):
                    binding_errors.append(
                        f"invalid_cli_tested_test_apk_sha256:{args.tested_test_apk_sha256!r}"
                    )
                else:
                    tested_test_apk_sha_inst = cand_cli_t_tapk
                    if installed_test_sha and cand_cli_t_tapk != installed_test_sha:
                        binding_errors.append(
                            f"tested_test_apk_sha256_post_device_mismatch:{cand_cli_t_tapk}!={installed_test_sha}"
                        )
            elif installed_test_sha:
                tested_test_apk_sha_inst = installed_test_sha

            if args.pre_test_device_sha256 or args.post_test_device_sha256 or upstream_manifest_arts:
                for label_d, d_obj in (("pre_test", pre_dev), ("post_test", post_dev)):
                    if not d_obj:
                        if upstream_manifest_arts:
                            binding_errors.append(f"{label_d}_missing_device_verification_snapshot")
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
                    if pre_apk_sha != post_apk_sha:
                        binding_errors.append("mid_run_device_apk_sha256_drift")
                    if pre_test_apk_sha != post_test_apk_sha:
                        binding_errors.append("mid_run_device_test_apk_sha256_drift")

            enforce_rel_sig_inst = _is_release_signing_required(args.require_release_signing)
            connected_tested_arts: Dict[str, Dict[str, str]] = {}
            for art_k, art_p_str in artifact_map.items():
                nk = normalize_artifact_key(art_k)
                try:
                    c_sha = compute_artifact_sha256(art_p_str)
                    art_entry: Dict[str, str] = {"path": art_p_str, "sha256": c_sha}
                    if nk in ("apk", "android_test_apk"):
                        cert_sha = extract_apk_signing_cert_sha256(art_p_str)
                        if enforce_rel_sig_inst and cert_sha is None:
                            binding_errors.append(f"missing_release_apk_signing_certificate:{nk}")
                        elif cert_sha is not None:
                            art_entry["signing_cert_sha256"] = cert_sha
                    connected_tested_arts[nk] = art_entry
                    if upstream_manifest_arts and nk in upstream_manifest_arts:
                        exp_u = str((upstream_manifest_arts[nk] or {}).get("sha256", "")).strip().lower()
                        if exp_u and c_sha != exp_u:
                            binding_errors.append(f"host_staged_{nk}_sha256_mismatch:{c_sha}!={exp_u}")
                    if expected_sha_map:
                        for raw_ek, raw_ev in expected_sha_map.items():
                            if normalize_artifact_key(raw_ek) == nk:
                                if not is_valid_nonzero_sha256(raw_ev) or c_sha != raw_ev.strip().lower():
                                    binding_errors.append(f"expected_sha256_mismatch_{nk}:{c_sha}!={raw_ev!r}")
                except ValueError as exc:
                    binding_errors.append(f"invalid_artifact_{nk}:{exc}")

            if args.strict_provenance and ("apk" in connected_tested_arts or upstream_manifest_arts):
                if not is_valid_nonzero_sha256(tested_apk_sha_inst):
                    binding_errors.append("strict_provenance_missing_tested_apk_sha256")
                if (
                    ("android_test_apk" in connected_tested_arts or "android_test_apk" in upstream_manifest_arts)
                    and not is_valid_nonzero_sha256(tested_test_apk_sha_inst)
                ):
                    binding_errors.append("strict_provenance_missing_tested_test_apk_sha256")

            if tested_apk_sha_inst and "apk" in connected_tested_arts:
                staged_a_sha = connected_tested_arts["apk"]["sha256"]
                if tested_apk_sha_inst != staged_a_sha:
                    binding_errors.append(
                        f"tested_apk_sha256_mismatch:staged={staged_a_sha},tested={tested_apk_sha_inst}"
                    )
            if tested_test_apk_sha_inst and "android_test_apk" in connected_tested_arts:
                staged_t_sha = connected_tested_arts["android_test_apk"]["sha256"]
                if tested_test_apk_sha_inst != staged_t_sha:
                    binding_errors.append(
                        f"tested_test_apk_sha256_mismatch:staged={staged_t_sha},tested={tested_test_apk_sha_inst}"
                    )

            inst_device_serial: Optional[str] = None
            if args.device_serial is not None:
                if not is_valid_identity_token(args.device_serial):
                    binding_errors.append(f"invalid_cli_device_serial:{args.device_serial!r}")
                else:
                    inst_device_serial = str(args.device_serial).strip()
            else:
                for dev_snap in (post_dev, pre_dev):
                    cand_ser = dev_snap.get("device_serial")
                    if is_valid_identity_token(cand_ser):
                        inst_device_serial = str(cand_ser).strip()
                        break

            ev_ok = bool(parsed_inst["ok"] and len(binding_errors) == 0 and inst_log_sha is not None)
            ev_status = "passed" if ev_ok else (parsed_inst["status"] if parsed_inst["status"] != "passed" else "failed")
            inst_git_sha: Optional[str] = None
            try:
                inst_git_sha = resolve_git_commit_sha(
                    resolved_repo_root,
                    explicit_sha=args.git_commit_sha or args.expected_commit_sha,
                    strict_provenance=bool(args.strict_provenance),
                )
            except ValueError as exc:
                if args.strict_provenance or args.expected_commit_sha or args.git_commit_sha:
                    binding_errors.append(f"invalid_git_commit_sha:{exc}")
                    ev_ok = False
                    ev_status = "failed"
            evidence_payload: Dict[str, Any] = {
                "schema_version": SCHEMA_VERSION,
                "generated_utc": utc_now_iso(),
                "git_commit_sha": inst_git_sha,
                "status": ev_status,
                "verified": ev_ok,
                "session_id": inst_session_id,
                "build_id": inst_build_id,
                "device_serial": inst_device_serial,
                "session_log_path": str(inst_path),
                "session_log_sha256": inst_log_sha,
                "log_sha256": inst_log_sha,
                "executed_tests": parsed_inst["executed_tests"],
                "passed_tests": parsed_inst["passed_tests"],
                "failed_tests": parsed_inst["failures"],
                "failures": parsed_inst["failures"],
                "errors": parsed_inst["errors"],
                "skipped_tests": parsed_inst["skipped_tests"],
                "tested_apk_sha256": tested_apk_sha_inst,
                "tested_test_apk_sha256": tested_test_apk_sha_inst,
                "installed_device_apk_sha256": (installed_apk_sha or tested_apk_sha_inst) or None,
                "installed_device_test_apk_sha256": (installed_test_sha or tested_test_apk_sha_inst) or None,
                "pre_test_installed_sha256": pre_apk_sha or None,
                "post_test_installed_sha256": post_apk_sha or None,
                "pre_test_installed_test_apk_sha256": pre_test_apk_sha or None,
                "post_test_installed_test_apk_sha256": post_test_apk_sha or None,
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
                "session_id": inst_session_id,
                "build_id": inst_build_id,
                "device_serial": inst_device_serial,
                "session_log_path": str(inst_path),
                "session_log_sha256": inst_log_sha,
                "executed_tests": parsed_inst["executed_tests"],
                "passed_tests": parsed_inst["passed_tests"],
                "failed_tests": parsed_inst["failures"],
                "failures": parsed_inst["failures"],
                "errors": parsed_inst["errors"],
                "skipped_tests": parsed_inst["skipped_tests"],
                "tested_apk_sha256": tested_apk_sha_inst,
                "tested_test_apk_sha256": tested_test_apk_sha_inst,
                "installed_device_apk_sha256": (installed_apk_sha or tested_apk_sha_inst) or None,
                "installed_device_test_apk_sha256": (installed_test_sha or tested_test_apk_sha_inst) or None,
                "pre_test_installed_sha256": pre_apk_sha or None,
                "post_test_installed_sha256": post_apk_sha or None,
                "failure_reasons": evidence_payload["failure_reasons"],
            }
            if not ev_ok:
                overall_ok = False

    outcome_map: Dict[str, str] = {}
    suite_evidence_map: Dict[str, Dict[str, Any]] = {}
    derived_details: Dict[str, Any] = {}
    if derive_json_map:
        for label, json_p_str in derive_json_map.items():
            d_res = derive_outcome_from_json_path(json_p_str)
            derived_details[label] = d_res
            outcome_map[label] = d_res["status"]
            suite_evidence_map[label] = {
                "status": d_res["status"],
                "verified": bool(d_res.get("verified")),
                "executed_tests": _as_strict_int(d_res.get("executed_tests", 0)) or 0,
                "passed_tests": _as_strict_int(d_res.get("passed_tests", 0)) or 0,
                "failed_tests": _as_strict_int(d_res.get("failed_tests", 0)) or 0,
                "error_tests": _as_strict_int(d_res.get("error_tests", 0)) or 0,
                "skipped_tests": _as_strict_int(d_res.get("skipped_tests", 0)) or 0,
                "evidence_source": str(d_res.get("evidence_source") or f"json_evidence:{json_p_str}"),
                "evidence_log_sha256": d_res.get("evidence_log_sha256"),
                "embedded_artifact_sha256s": dict(d_res.get("embedded_artifact_sha256s") or {}),
                "device_binding_fields": dict(d_res.get("device_binding_fields") or {}),
                "session_metadata": dict(d_res.get("session_metadata") or {}),
            }
            if d_res["status"] != "passed":
                overall_ok = False

    if derive_junit_map:
        for label, xml_p_str in derive_junit_map.items():
            d_res = derive_outcome_from_junit_path(xml_p_str)
            derived_details[label] = d_res
            outcome_map[label] = d_res["status"]
            j_pass = _as_strict_int(d_res.get("passed_tests", 0)) or 0
            j_fail = _as_strict_int(d_res.get("failed_tests", 0)) or 0
            j_err = _as_strict_int(d_res.get("error_tests", 0)) or 0
            j_skip = _as_strict_int(d_res.get("skipped_tests", 0)) or 0
            j_exec = _as_strict_int(d_res.get("executed_tests"))
            if j_exec is None:
                j_exec = j_pass + j_fail + j_err
            suite_evidence_map[label] = {
                "status": d_res["status"],
                "verified": bool(d_res.get("verified")),
                "executed_tests": j_exec,
                "passed_tests": j_pass,
                "failed_tests": j_fail,
                "error_tests": j_err,
                "skipped_tests": j_skip,
                "evidence_source": str(d_res.get("evidence_source") or f"junit_xml:{xml_p_str}"),
                "evidence_log_sha256": d_res.get("evidence_log_sha256"),
                "embedded_artifact_sha256s": {},
            }
            if d_res["status"] != "passed":
                overall_ok = False

    if args.derive_stage_outcomes_from_report:
        st_outcomes, st_evidence, st_errors = derive_stage_evidence_from_validation_report(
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
            if st_id in st_evidence:
                suite_evidence_map[st_id] = st_evidence[st_id]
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
                suite_evidence=suite_evidence_map,
                expected_artifact_sha256s=expected_sha_map or None,
                upstream_manifest_artifacts=upstream_manifest_arts_cli,
                session_id=args.session_id,
                build_id=args.build_id,
                simulator_udid=args.simulator_udid,
                device_udid=args.device_udid,
                device_serial=args.device_serial,
                session_logs=session_log_map or None,
                git_commit_sha=args.git_commit_sha,
                expected_commit_sha=args.expected_commit_sha,
                strict_provenance=bool(args.strict_provenance),
                repo_root=resolved_repo_root,
                tested_apk_sha256=str(args.tested_apk_sha256).strip() or None,
                tested_test_apk_sha256=str(args.tested_test_apk_sha256).strip() or None,
                require_release_signing=args.require_release_signing,
            )
            output["emitted_receipt"] = emitted
            if emitted.get("status") != "passed" or emitted.get("verified") is not True:
                overall_ok = False
            if args.require_release_grade_evidence or args.strict_provenance or args.expected_commit_sha:
                rg_ok, rg_errs, _ = _evaluate_receipt_outcomes(
                    emitted,
                    require_release_grade_evidence=bool(args.require_release_grade_evidence),
                    expected_commit_sha=args.expected_commit_sha,
                    strict_provenance=bool(args.strict_provenance),
                    repo_root=resolved_repo_root,
                )
                if not rg_ok:
                    output["release_grade_errors"] = rg_errs
                    overall_ok = False
        except ValueError as exc:
            output["emit_error"] = str(exc)
            overall_ok = False

    if args.verify_receipt:
        rec_path = pathlib.Path(args.verify_receipt)
        if not rec_path.is_file():
            output["receipt_verification"] = {
                "ok": False,
                "decision": DECISION_BLOCKED_MISSING_DIGEST,
                "full_four_artifact_release_certified": False,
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
                expected_artifact_sha256s=expected_sha_map or None,
                upstream_manifest_artifacts=upstream_manifest_arts_cli,
                require_release_grade_evidence=bool(args.require_release_grade_evidence),
                session_log_paths=session_log_map or None,
                expected_commit_sha=args.expected_commit_sha,
                strict_provenance=bool(args.strict_provenance),
                repo_root=resolved_repo_root,
                tested_apk_sha256=str(args.tested_apk_sha256).strip() or None,
                tested_test_apk_sha256=str(args.tested_test_apk_sha256).strip() or None,
                require_release_signing=args.require_release_signing,
            )
            output["receipt_verification"] = ver_res
            if not ver_res["ok"]:
                overall_ok = False

    output["ok"] = overall_ok
    print(json.dumps(output, indent=2, sort_keys=True))
    return 0 if overall_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
